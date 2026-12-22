// The housekeeping brain: the parts of housekeeping.js that ask a brain (summing up a chat's older part, sorting
// messages into Topics, the paragraph left when a chat is tidied away), the rounds that show in Tasks (hk-runs.js),
// "Tidy up now" (POST /api/hk/run, housekeeping.js tick with force) and "Sum up and carry on" (POST /api/chat/compact,
// brain-chats.js compactChat).
//
// Node behaviour kept:
// - Each question goes to the Housekeeping job's brain (the main brain without one, or with One brain on) as two
//   messages, "You are a careful note-taker..." and the prompt, with no tools, streamed from the engine as it is. The
//   brain is never loaded for it: with nothing running the question fails ("fetch failed"). The reply limit is the
//   chat memory the engine holds that brain with. The answer is the text from its first "{" to its last "}" read as
//   JSON, or {} when that isn't JSON.
// - A new chat message stops a question at once (enqueue's housekeeper.pause()); the round goes on with the next
//   chat when it was started by hand.
// - Facts go to the memory file without repeats (memKey), dated, tagged with their topic, appended, the change logged
//   by "housekeeping".
// - "Tidy up now" answers at once ({ started: true }, or { busy: true } while a round runs) and does the work behind
//   it: every chat summed up and sorted, a scan, the automatic tidies, the "tidy" event when something waits for an
//   answer, then "tidy-done" with what was done.
// - Each round that asks a brain is a row in Tasks (housekeeping-runs.json: a week, at most 30), apart from the jobs.
//
// Deliberate difference: the owner's rule is thinking on plan and review steps only, so these questions go with
// thinking off (`enable_thinking: false` and the sampling that goes with it). Node leaves thinking to the brain.
//
// Not ported (answered 501 by name): topic matching by meaning (an embedding model on the computer), Expiring
// memories, the weekly digest, Relevant memories only, Memory sources, the document index, Lock my chats and memory.
// The idle round runs every five minutes while the desk runs (tick): only with housekeeping on and Bob idle (no job
// running or waiting, ten quiet minutes), asking a brain only while the housekeeping brain is loaded, stopping once
// the user is back; it waits while any of the parts above is switched on.

use crate::agent::live::Beside;
use crate::agent::request::{self, Ask, Think};
use crate::agent::stream::{self, Fail};
use crate::chat_writes::{add_span, clip, drop_empty_spans, load_topics, msg_ids, save_topics, unique};
use crate::chats::{self, said, LOCKED};
use crate::housekeeping::{self as hk, norm_name};
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// The system message of every question (housekeeping.js ask).
pub const NOTE_TAKER: &str = "You are a careful note-taker. Answer with JSON only, no other text.";
const HK_TEXT: &str = "Housekeeping: summing up older chats and sorting Topics while you were away";
const HK_STOPPED: &str = "Stopped: you came back, so I let go of the brain. I pick it up next time I'm idle.";
const KEEP_MS: f64 = 7.0 * 864e5;
const KEEP_MAX: usize = 30;
/// brain-words.js COMPACT_KEEP: messages kept word for word after "Sum up and carry on".
const COMPACT_KEEP: usize = 6;

/// housekeeping.js hkModel: the Housekeeping job's own brain, else the main brain (One brain on: the main brain).
pub fn hk_model(cfg: &Value) -> String {
    let m = cfg.get("models").cloned().unwrap_or(Value::Null);
    let own = if cfg.get("oneBrain") == Some(&Value::Bool(true)) { String::new() } else { m.get("housekeeping").and_then(Value::as_str).unwrap_or("").to_string() };
    if own.is_empty() {
        m.get("bob").and_then(Value::as_str).unwrap_or("").to_string()
    } else {
        own
    }
}

/// The clock: the desk's (a test's frozen one in a test), else the computer's.
fn clock(b: &Brain) -> f64 {
    b.agent.get().map(|d| d.now() as f64).unwrap_or_else(js::now_ms)
}

/// `s.slice(-n)` in UTF-16 units.
fn tail16(s: &str, n: usize) -> String {
    let total = js::len16(s);
    if total <= n {
        return s.to_string();
    }
    let mut skip = total - n;
    let mut out = String::new();
    for c in s.chars() {
        if skip > 0 {
            skip = skip.saturating_sub(c.len_utf16());
            continue;
        }
        out.push(c);
    }
    out
}

/// util.js parseJson: the first "{" to the last "}" as JSON, or None.
pub fn parse_json(text: &str) -> Option<Value> {
    let (a, z) = (text.find('{')?, text.rfind('}')?);
    if z <= a {
        return None;
    }
    serde_json::from_str::<Value>(&text[a..=z]).ok().filter(|v| !v.is_null())
}

fn user_name(cfg: &Value, or: &str) -> String {
    cfg.get("userName").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| or.to_string())
}

fn speaker(cfg: &Value, m: &Value) -> String {
    if m.get("role").and_then(Value::as_str) == Some("user") {
        user_name(cfg, "User")
    } else {
        "Bob".into()
    }
}

// ---- Asking -----------------------------------------------------------------------------------------------------

/// housekeeping.js ask: one question to the housekeeping brain, its answer as JSON ({} when it isn't).
pub fn ask(b: &Brain, cfg: &Value, prompt: &str) -> Result<Value, String> {
    let model = hk_model(cfg);
    if model.is_empty() {
        return Err("no brain picked yet".into());
    }
    if b.keeper.list_round.load(Ordering::SeqCst) {
        start_run(b, &model);
    }
    let link = b.desk().link();
    b.keeper.stop.store(false, Ordering::SeqCst);
    // Nothing loaded: Node's request finds no server.
    let Some((loaded, ctx)) = link.current() else { return Err("fetch failed".into()) };
    // Skills (Lightsmith's own, off by default): housekeeping's skill after the note-taker line.
    let skill = crate::skills::job_note(cfg, &b.home, "housekeeping");
    let sys = if skill.is_empty() { NOTE_TAKER.to_string() } else { format!("{NOTE_TAKER}\n\n{skill}") };
    let messages = vec![json!({ "role": "system", "content": sys }), json!({ "role": "user", "content": prompt })];
    let loaded_ctx = if loaded == model { ctx } else { None };
    let body = request::body(&Ask { model: &model, messages: &messages, tools: &[], loaded_ctx, think: Think::Off, coding: false, one_slot: request::one_slot(cfg), lc: cfg.get("llamacpp"), presets: cfg.get("qwenPresets") }).map_err(|e| format!("{e:?}"))?;
    let r = stream::chat(link.port(), &body.to_string(), &link.wait(), &b.keeper.stop, &mut |_| {});
    match r {
        Ok(s) => Ok(parse_json(&s.content).unwrap_or_else(|| json!({}))),
        Err(Fail::Stopped) => Err("This operation was aborted".into()),
        Err(Fail::Lost(_)) => Err("fetch failed".into()),
        Err(Fail::Server(e)) => Err(e),
    }
}

/// housekeeping.js addFacts: facts Bob should keep go to the memory file, tagged with their topic, without repeats.
/// How many went in.
pub fn add_facts(b: &Brain, cfg: &Value, facts: Option<&Value>, topic: &str) -> usize {
    let list: Vec<String> = js::concat_list(facts)
        .iter()
        .map(|f| js::trim(&js::squash_space(&js::string(Some(f)))).to_string())
        .filter(|f| js::len16(f) > 3 && js::len16(f) < 300)
        .take(8)
        .collect();
    if list.is_empty() {
        return 0;
    }
    let file = std::path::PathBuf::from(cfg.get("memoryFile").and_then(Value::as_str).unwrap_or(""));
    let text = chats::read_vault_text(&file).ok().flatten().unwrap_or_default();
    let mut have: Vec<String> = text.split('\n').map(hk::mem_key).filter(|k| !k.is_empty()).collect();
    let at = clock(b);
    let day = js::iso_time(at)[..10].to_string();
    let tag = if topic.is_empty() { String::new() } else { format!(" [topic: {}]", topic.replace(['[', ']'], "")) };
    let mut add = String::new();
    let mut n = 0;
    for f in list {
        let k = hk::mem_key(&f);
        if have.contains(&k) {
            continue;
        }
        have.push(k);
        add.push_str(&format!("- {f} ({day}){tag}\n"));
        n += 1;
    }
    if n > 0 {
        // vault.js appendText: the end of the file, the change logged.
        let old = std::fs::read(&file).map(|b| String::from_utf8_lossy(&b).into_owned()).ok();
        let lead = if !text.is_empty() && !text.ends_with('\n') { "\n" } else { "" };
        let piece = format!("{lead}{add}");
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(&file).and_then(|mut h| std::io::Write::write_all(&mut h, piece.as_bytes()));
        let before = old.unwrap_or_default();
        hk::log_memory_change(cfg, &before, &format!("{before}{piece}"), "housekeeping", at);
    }
    n
}

/// housekeeping.js summarizeOlder: the older part of a chat rolled into its summary. Whether it was.
pub fn summarize_older(b: &Brain, cfg: &Value, id: &str) -> Result<bool, String> {
    let older = chats::read_older(b, id).map_err(|_| LOCKED.to_string())?;
    let prev = chats::read_summary(b, id).map_err(|_| LOCKED.to_string())?;
    let upto = js::number(prev.get("upto")).floor();
    let from = if upto.is_nan() { 0 } else if upto < 0.0 { (older.len() as f64 + upto).max(0.0) as usize } else { (upto as usize).min(older.len()) };
    let fresh = &older[from..];
    if fresh.is_empty() {
        return Ok(false);
    }
    let text: Vec<String> = fresh.iter().map(|m| format!("{}: {}", speaker(cfg, m), js::slice(&said(m), 1500))).collect();
    let text = tail16(&text.join("\n"), 24000);
    let who = user_name(cfg, "the user");
    let so_far = prev.get("summary").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "(none)".into());
    let prompt = format!("Here is the summary so far of the early part of a chat between {who} and Bob (their AI helper), then more of that early part.\nUpdate the summary. Keep decisions, facts, plans and open to-dos; drop small talk.\nAlso list lasting facts about {who} worth remembering for months (preferences, projects, plans). Never secrets or passwords.\nAnswer as {{\"summary\": \"under 200 words\", \"facts\": [\"...\"]}}.\n\nSUMMARY SO FAR:\n{so_far}\n\nMORE OF THE CHAT:\n{text}");
    let r = ask(b, cfg, &prompt)?;
    if !js::truthy(r.get("summary")) {
        return Ok(false);
    }
    let file = chats::session_dir(b).join(format!("{}.summary.json", chats::safe_id(id)));
    let s = json!({ "summary": js::slice(&js::string(r.get("summary")), 2500), "upto": older.len(), "updated": js::num(clock(b).floor()) });
    let _ = crate::saving::save_json(&file, &s, 0);
    let n = add_facts(b, cfg, r.get("facts"), "");
    let facts = if n > 0 { format!("; {n} fact{} to memory", if n == 1 { "" } else { "s" }) } else { String::new() };
    crate::logbook::log(cfg, "housekeeping", &format!("summed up the early part of chat {id}{facts}"));
    Ok(true)
}

/// topics.js absorb: the brain's grouping of new messages merged into Topics. The topics touched.
fn absorb(b: &Brain, session: &str, groups: &[Map<String, Value>], at: &Map<String, Value>, now: f64) -> Vec<Value> {
    let (mut topics, cursors) = load_topics(b);
    let mut touched = Vec::new();
    let sess = json!(session);
    for g in groups {
        let name = clip(g.get("name"), 80);
        let ids: Vec<Value> = js::concat_list(g.get("msgIds")).iter().map(|x| json!(js::string(Some(x)))).filter(|x| at.contains_key(x.as_str().unwrap_or(""))).collect();
        if name.is_empty() || ids.is_empty() {
            continue;
        }
        let nn = norm_name(&name);
        let by_id = g.get("existing").filter(|e| js::truthy(Some(e))).and_then(|e| topics.iter().position(|x| x.get("id") == Some(e)));
        let by_name = || {
            topics.iter().position(|x| {
                norm_name(&js::string_or_empty(x.get("name"))) == nn || x.get("aliases").and_then(Value::as_array).is_some_and(|a| a.iter().any(|a| norm_name(&js::string_or_empty(Some(a))) == nn))
            })
        };
        let i = match by_id.or_else(by_name) {
            Some(i) => i,
            None => {
                let id: String = crate::agent::live::new_msg_id();
                topics.push(json!({ "id": id, "name": name, "project": clip(g.get("project"), 60), "summary": "", "note": "", "open": [], "spans": [], "pics": [], "pinned": false, "edited": false, "created": js::num(now.floor()) }));
                topics.len() - 1
            }
        };
        // Messages move to the topic they were last grouped under.
        for (k, o) in topics.iter_mut().enumerate() {
            if k == i {
                continue;
            }
            for s in o.get_mut("spans").and_then(Value::as_array_mut).into_iter().flatten() {
                if s.get("session") == Some(&sess) {
                    let left: Vec<Value> = msg_ids(s).into_iter().filter(|m| !ids.contains(m)).collect();
                    s["msgIds"] = Value::Array(left);
                }
            }
        }
        let t = &mut topics[i];
        add_span(t, &sess, &ids);
        if js::truthy(g.get("project")) && !js::truthy(t.get("project")) {
            t["project"] = json!(clip(g.get("project"), 60));
        }
        let line = clip(g.get("summary"), 160);
        let note = js::slice(js::trim(&js::string(Some(js::or(g.get("note"), &json!(""))))), 1500);
        if js::truthy(t.get("edited")) {
            if !note.is_empty() || !line.is_empty() {
                t["suggested"] = json!({ "note": note, "summary": line });
            }
        } else {
            if !line.is_empty() {
                t["summary"] = json!(line);
            }
            if !note.is_empty() {
                t["note"] = json!(note);
            }
        }
        if let Some(open) = g.get("open").and_then(Value::as_array) {
            let list: Vec<Value> = open.iter().map(|o| clip(Some(o), 200)).filter(|o| !o.is_empty()).map(Value::String).collect();
            t["open"] = Value::Array(unique(list).into_iter().take(10).collect());
        }
        let mut pics = js::concat_list(t.get("pics"));
        pics.extend(js::concat_list(g.get("pics")));
        t["pics"] = Value::Array(unique(pics).into_iter().take(40).collect());
        let last = ids.iter().map(|x| js::number(at.get(x.as_str().unwrap_or("")))).fold(js::number(Some(js::or(t.get("lastSeen"), &json!(0)))), f64::max);
        t["lastSeen"] = js::num(last);
        t["vec"] = Value::Null;
        touched.push(t["id"].clone());
    }
    for t in topics.iter_mut() {
        drop_empty_spans(t);
    }
    // A topic left with no messages and no note of its own is noise.
    topics.retain(|t| js::truthy(t.get("pinned")) || js::truthy(t.get("edited")) || js::truthy(t.get("note")) || t.get("spans").and_then(Value::as_array).is_some_and(|s| !s.is_empty()));
    save_topics(b, &topics, &cursors);
    touched
}

/// housekeeping.js refreshTopics: a chat's new messages sorted into topics. Whether there were any.
pub fn refresh_topics(b: &Brain, cfg: &Value, id: &str) -> Result<bool, String> {
    let whole = chats::whole_chat(b, id).map_err(|_| LOCKED.to_string())?;
    let all: Vec<&Value> = chats::spoken(&whole).into_iter().filter(|m| js::truthy(m.get("id")) && !js::truthy(m.get("forgotten"))).collect();
    let (topics, cursors) = load_topics(b);
    let since = cursors.get(id).filter(|v| js::truthy(Some(v))).map(|v| js::number(Some(v))).unwrap_or(0.0);
    let at_of = |m: &Value| m.get("at").filter(|v| js::truthy(Some(v))).map(|v| js::number(Some(v))).unwrap_or(0.0);
    let fresh: Vec<&Value> = all.into_iter().filter(|m| at_of(m) > since).take(40).collect();
    if fresh.is_empty() {
        return Ok(false);
    }
    let known: Vec<String> = topics
        .iter()
        .take(80)
        .map(|t| {
            let project = t.get("project").filter(|p| js::truthy(Some(p))).map(|p| format!("{} > ", js::string(Some(p)))).unwrap_or_default();
            let note = t.get("note").filter(|n| js::truthy(Some(n))).map(|n| format!(" (note: {})", js::slice(&js::string(Some(n)), 160))).unwrap_or_default();
            format!("{}: {project}{}{note}", js::string(t.get("id")), js::string(t.get("name")))
        })
        .collect();
    let known = known.join("\n");
    let lines: Vec<String> = fresh
        .iter()
        .map(|m| {
            let media = m.get("media").and_then(Value::as_array).filter(|a| !a.is_empty()).map(|a| format!(" (made: {})", a.iter().map(|x| js::string_or_empty(x.get("name").filter(|n| !n.is_null()))).collect::<Vec<_>>().join(", "))).unwrap_or_default();
            format!("[{}] {}: {}{media}", js::string(m.get("id")), speaker(cfg, m), js::slice(&said(m), 700))
        })
        .collect();
    let who = user_name(cfg, "the user");
    let prompt = format!("Sort these chat messages into topics, the way a good secretary files notes.\nUse an existing topic when one fits (give its id). A topic is specific (\"Art style\", \"Updates\") and sits in a project (\"Starfall\", \"Bob\", \"Home\"). Small talk goes nowhere.\nFor each topic give a one-line summary, a short note on where things landed (decisions, key facts), open questions, and lasting facts about {who} worth remembering (never secrets).\nAnswer as {{\"topics\":[{{\"existing\":\"id or empty\",\"name\":\"\",\"project\":\"\",\"summary\":\"\",\"note\":\"\",\"open\":[\"\"],\"facts\":[\"\"],\"msgIds\":[\"...\"]}}]}}\n\nEXISTING TOPICS:\n{}\n\nMESSAGES:\n{}", if known.is_empty() { "(none yet)" } else { &known }, lines.join("\n"));
    let r = ask(b, cfg, &prompt)?;
    let now = clock(b);
    let mut at = Map::new();
    let mut media: Map<String, Value> = Map::new();
    for m in &fresh {
        let k = js::string(m.get("id"));
        at.insert(k.clone(), m.get("at").filter(|v| js::truthy(Some(v))).cloned().unwrap_or_else(|| js::num(now.floor())));
        media.insert(k, Value::Array(m.get("media").and_then(Value::as_array).into_iter().flatten().map(|x| x.get("url").cloned().unwrap_or(Value::Null)).collect()));
    }
    let groups: Vec<Map<String, Value>> = r
        .get("topics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|g| {
            let mut g = g.as_object().cloned().unwrap_or_default();
            let pics: Vec<Value> = js::concat_list(g.get("msgIds")).iter().flat_map(|x| js::concat_list(media.get(&js::string(Some(x))))).collect();
            g.insert("pics".into(), Value::Array(pics));
            g
        })
        .collect();
    let touched = absorb(b, id, &groups, &at, now);
    for g in &groups {
        let topic = g.get("name").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
        add_facts(b, cfg, g.get("facts"), &topic);
    }
    // setCursor: the newest message's time.
    let newest = fresh.iter().map(|m| at_of(m)).fold(f64::NEG_INFINITY, f64::max);
    let (topics, mut cursors) = load_topics(b);
    cursors.insert(id.to_string(), js::num(newest));
    save_topics(b, &topics, &cursors);
    if !touched.is_empty() {
        crate::logbook::log(cfg, "housekeeping", &format!("filed chat {id} under {} topic{}", touched.len(), if touched.len() == 1 { "" } else { "s" }));
    }
    Ok(true)
}

/// housekeeping.js leaveSummary's brain part: the chat's topics sorted, then one paragraph about it, its facts kept.
/// None when no brain answers (Node catches every error here).
pub fn summary_before_tidy(b: &Brain, cfg: &Value, id: &str, all: &[Value]) -> Option<String> {
    let run = || -> Result<String, String> {
        refresh_topics(b, cfg, id)?;
        let text: Vec<String> = all.iter().map(|m| format!("{}: {}", speaker(cfg, m), js::slice(&said(m), 800))).collect();
        let text = tail16(&text.join("\n"), 20000);
        let prev = chats::read_summary(b, id).ok().and_then(|s| s.get("summary").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)))).unwrap_or_default();
        let earlier = if prev.is_empty() { String::new() } else { format!("EARLIER PART, SUMMED UP:\n{prev}\n\n") };
        let who = user_name(cfg, "the user");
        let r = ask(b, cfg, &format!("Write one paragraph (under 120 words) saying what this chat was about and where it landed, plus lasting facts about {who} worth remembering (never secrets).\nAnswer as {{\"summary\":\"\",\"facts\":[\"\"]}}.\n\n{earlier}CHAT:\n{text}"))?;
        let summary = js::slice(&js::string(Some(js::or(r.get("summary"), &json!("")))), 1500);
        add_facts(b, cfg, r.get("facts"), "");
        Ok(summary)
    };
    run().ok()
}

// ---- The rounds in Tasks (hk-runs.js) ---------------------------------------------------------------------------

fn runs_file(b: &Brain) -> std::path::PathBuf {
    b.home.data_dir.join("housekeeping-runs.json")
}

/// HkRuns load: a round cut off when Bob was closed is over.
fn load_runs(b: &Brain) -> Vec<Value> {
    let list = chats::read_json_bom(&runs_file(b)).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let mut list: Vec<Value> = list.into_iter().filter(|r| r.is_object() && js::truthy(r.get("id")) && js::truthy(r.get("state"))).collect();
    for r in list.iter_mut() {
        if r["state"] == "working" {
            r["state"] = json!("cancelled");
            r["error"] = json!("Bob was closed partway through. I pick it up next time I'm idle.");
            r["doneAt"] = r.get("startedAt").filter(|v| js::truthy(Some(v))).or(r.get("at")).cloned().unwrap_or(Value::Null);
        }
    }
    list
}

/// Works on the rounds (read once, then held), saves them, then tells the windows (the queue event) once the list is
/// let go, so the desk can read it.
fn with_runs<R>(b: &Brain, f: impl FnOnce(&mut Vec<Value>) -> (R, bool)) -> R {
    let (r, saved) = {
        let mut held = b.keeper.runs.lock().unwrap();
        let list = held.get_or_insert_with(|| load_runs(b));
        let (r, save) = f(list);
        if save {
            let old = clock(b) - KEEP_MS;
            list.retain(|r| r["state"] == "working" || js::number(Some(js::or(r.get("doneAt"), r.get("at").unwrap_or(&Value::Null)))) >= old);
            let cut = list.len().saturating_sub(KEEP_MAX);
            list.drain(..cut);
            let f = runs_file(b);
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&f, crate::saving::compact(&Value::Array(list.clone())));
        }
        (r, save)
    };
    if saved {
        if let Some(d) = b.agent.get() {
            d.broadcast(json!({ "type": "queue", "jobs": d.queue_view() }));
        }
    }
    r
}

fn start_run(b: &Brain, model: &str) {
    with_runs(b, |list| {
        if list.iter().any(|r| r["state"] == "working") {
            return ((), false);
        }
        let at = js::num(clock(b).floor());
        list.push(json!({ "id": format!("hk-{}", crate::agent::live::new_uuid()), "kind": "housekeeping", "sessionId": "", "text": HK_TEXT, "state": "working", "at": at, "startedAt": at, "model": model }));
        ((), true)
    })
}

/// What one round did.
#[derive(Default)]
struct Did {
    summaries: u64,
    topics: u64,
    auto: u64,
    ask: u64,
    error: Option<String>,
}

fn plural(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// HkRuns finish on the list: the running round ends as done, failed or stopped.
fn finish_in(b: &Brain, list: &mut [Value], did: &Did, stopped: bool) -> bool {
    let Some(r) = list.iter_mut().find(|r| r["state"] == "working") else { return false };
    let mut bits = Vec::new();
    if did.summaries > 0 {
        bits.push(format!("{} summed up", plural(did.summaries, "chat")));
    }
    if did.topics > 0 {
        bits.push(format!("Topics sorted in {}", plural(did.topics, "chat")));
    }
    r["doneAt"] = js::num(clock(b).floor());
    if stopped {
        r["state"] = json!("cancelled");
        r["error"] = json!(if bits.is_empty() { HK_STOPPED.to_string() } else { format!("{HK_STOPPED} Done before that: {}.", bits.join(", ")) });
    } else if let Some(e) = did.error.as_ref().filter(|_| bits.is_empty()) {
        r["state"] = json!("failed");
        r["error"] = json!(format!("The brain said no: {}", js::slice(e, 160)));
    } else {
        r["state"] = json!("done");
        r["done"] = json!(if bits.is_empty() { "Nothing needed changing".to_string() } else { bits.join(", ") });
    }
    true
}

fn finish_run(b: &Brain, did: &Did, stopped: bool) {
    with_runs(b, |list| {
        let hit = finish_in(b, list, did, stopped);
        ((), hit)
    })
}

/// HkRuns view: the rounds in the shape of the desk's job rows.
fn view_of(r: &Value) -> Value {
    let mut v = Map::new();
    v.insert("id".into(), r["id"].clone());
    v.insert("sessionId".into(), json!(""));
    v.insert("kind".into(), json!("housekeeping"));
    v.insert("text".into(), if js::truthy(r.get("done")) { json!(format!("Housekeeping: {}", js::string(r.get("done")))) } else { r.get("text").cloned().unwrap_or(Value::Null) });
    v.insert("state".into(), r["state"].clone());
    v.insert("status".into(), match r["state"].as_str() {
        Some("working") => json!("in progress"),
        Some("done") => json!("completed"),
        _ => r["state"].clone(),
    });
    for k in ["at", "startedAt", "doneAt", "error"] {
        if let Some(x) = r.get(k) {
            v.insert(k.into(), x.clone());
        }
    }
    v.insert("pics".into(), json!(0));
    v.insert("delegatedTo".into(), Value::Null);
    v.insert("steps".into(), json!([]));
    v.insert("effort".into(), json!("low"));
    v.insert("housekeeping".into(), json!(true));
    v.insert("model".into(), json!(r.get("model").filter(|m| js::truthy(Some(m))).map(|m| js::string(Some(m))).unwrap_or_default()));
    Value::Object(v)
}

/// The housekeeping rounds beside the desk's jobs.
struct Rounds(Brain);

impl Beside for Rounds {
    fn view(&self) -> Vec<Value> {
        let b = &self.0;
        let mut held = b.keeper.runs.lock().unwrap();
        held.get_or_insert_with(|| load_runs(b)).iter().map(view_of).collect()
    }
    fn cancel(&self, id: &str) -> bool {
        let b = &self.0;
        with_runs(b, |list| {
            if !list.iter().any(|r| r["id"] == id && r["state"] == "working") {
                return (false, false);
            }
            b.keeper.stop.store(true, Ordering::SeqCst);
            finish_in(b, list, &Did::default(), true);
            (true, true)
        })
    }
    fn remove(&self, id: &str) -> bool {
        let b = &self.0;
        with_runs(b, |list| {
            let Some(i) = list.iter().position(|r| r["id"] == id) else { return (false, false) };
            if list[i]["state"] == "working" {
                b.keeper.stop.store(true, Ordering::SeqCst);
                finish_in(b, list, &Did::default(), true);
            }
            list.retain(|r| r["id"] != id);
            (true, true)
        })
    }
    fn clear_finished(&self) {
        with_runs(&self.0, |list| {
            list.retain(|r| r["state"] == "working" || r["state"] == "failed");
            ((), true)
        })
    }
    fn pause(&self) {
        self.0.keeper.stop.store(true, Ordering::SeqCst);
    }
}

/// The housekeeping rounds, to sit beside the desk's jobs (Tasks, Stop, Remove, Clear completed, a new message).
pub fn rounds(b: &Brain) -> Arc<dyn Beside> {
    Arc::new(Rounds(b.twin()))
}

/// Puts the rounds beside a desk set from outside (Brain::desk does it for the desk it makes).
pub fn attach(b: &Brain) {
    if let Some(d) = b.agent.get() {
        d.set_beside(rounds(b));
    }
}

// ---- Tidy up now and Sum up and carry on --------------------------------------------------------------------------

/// What housekeeping here can't do yet, by name.
fn unported(b: &Brain, cfg: &Value) -> Option<String> {
    let on = |k: &str| cfg.get(k) == Some(&Value::Bool(true));
    let lock = cfg.pointer("/lock/encrypt") == Some(&Value::Bool(true)) && cfg.pointer("/lock/enabled") == Some(&Value::Bool(true));
    let why = if lock {
        "housekeeping with Lock my chats and memory on"
    } else if on("weeklyDigest") {
        "housekeeping with the weekly digest on"
    } else if on("memoryRecall") {
        "housekeeping with Relevant memories only on"
    } else if on("memorySources") {
        "housekeeping with Memory sources on"
    } else if on("docTools") && on("docMeaning") {
        "housekeeping with the document index on"
    } else {
        let model = js::at(cfg, &["housekeeping", "embedModel"]).filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "nomic-embed-text".into());
        let found = cfg.as_object().and_then(|m| crate::config::catalog_file_for(m, &model)).is_some_and(|f| js::truthy(f.get("gguf")));
        if !found {
            return None;
        }
        "filing Topics by meaning with an embedding model"
    };
    let _ = b;
    Some(why.to_string())
}

/// housekeeping.js IDLE_MS: quiet this long before any housekeeping.
pub const IDLE_MS: i64 = 10 * 60_000;
/// SCAN_EVERY: look for old things at most this often.
const SCAN_EVERY: f64 = 6.0 * 3600e3;
/// ASK_EVERY: mention them in the chat at most once a day.
const ASK_EVERY: f64 = 24.0 * 3600e3;
/// The housekeeper's timer (setInterval in its constructor).
pub const TICK_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// housekeeping.js idle: no job running or waiting, and ten quiet minutes since the last message, turn or click.
fn idle(b: &Brain) -> bool {
    b.agent.get().is_some_and(|d| d.quiet_for(IDLE_MS))
}

/// housekeeping.js brainLoaded: the housekeeping brain is the one the engine holds now.
fn brain_loaded(b: &Brain, cfg: &Value) -> bool {
    let model = hk_model(cfg);
    !model.is_empty() && b.agent.get().and_then(|d| d.link().current()).is_some_and(|(m, _)| m == model)
}

/// housekeeping.js tick: the round. `force` is "Tidy up now" (it runs whether Bob is idle or not, and asks the brain
/// even when it isn't loaded); otherwise it is the five-minute timer's, which does nothing unless housekeeping is on
/// and Bob is idle, asks a brain only while the housekeeping brain is loaded (or Wake the brain for it is on), stops
/// at the next chat once the user is back, scans at most every six hours and says what waits at most once a day.
/// What it did.
pub fn tick(b: &Brain, force: bool) -> Value {
    let cfg = b.cfg();
    // Expiring memories: run-out lines leave the memory file while the computer is idle (or on Tidy up now).
    if crate::agent::recall::expiry_on(&cfg) && (force || idle(b)) && !b.keeper.working.load(Ordering::SeqCst) {
        let now = js::now_ms() as i64;
        let zone = cfg.get("timeZone").and_then(Value::as_str).unwrap_or("").to_string();
        let off = crate::days::zone_offset(&b.machine, &zone, now).unwrap_or_else(|| (b.machine.local_offset)(now));
        crate::housekeeping::drop_expired_memories(b, &cfg, &crate::agent::run_tools::ymd(now + off * 60_000));
    }
    if !force {
        // The parts Lightsmith doesn't run yet (the lock, expiring memories, the digest, vectors, the document index):
        // the timer's round waits for them rather than doing half of what Node does.
        if unported(b, &cfg).is_some() {
            return json!({ "skipped": true, "unported": true });
        }
        if js::truthy(cfg.get("profileNow")) {
            return json!({ "skipped": true, "profile": true });
        }
        let hks = hk::hk_settings(&cfg);
        if !js::truthy(hks.get("enabled")) || !idle(b) {
            return json!({ "skipped": true });
        }
        if b.keeper.working.swap(true, Ordering::SeqCst) {
            return json!({ "busy": true });
        }
    }
    let did = round(b, &cfg, force);
    if !force {
        b.keeper.working.store(false, Ordering::SeqCst);
    }
    did
}

/// The round itself (tick after its checks). What it did, for "tidy-done".
fn round(b: &Brain, cfg: &Value, force: bool) -> Value {
    let mut did = Did::default();
    let hks = hk::hk_settings(cfg);
    let think = force || hks.get("wakeBrain") == Some(&Value::Bool(true)) || brain_loaded(b, cfg);
    if think {
        b.keeper.list_round.store(true, Ordering::SeqCst);
        let mut stopped = false;
        for id in chats::chat_ids(b) {
            if !force && !idle(b) {
                stopped = true;
                break;
            }
            let r = summarize_older(b, cfg, &id).and_then(|s| {
                if s {
                    did.summaries += 1;
                }
                refresh_topics(b, cfg, &id)
            });
            match r {
                Ok(true) => did.topics += 1,
                Ok(false) => {}
                // The user is back, or the brain said no.
                Err(_) if !force && !idle(b) => {
                    stopped = true;
                    break;
                }
                Err(e) => did.error = Some(e),
            }
        }
        b.keeper.list_round.store(false, Ordering::SeqCst);
        finish_run(b, &did, stopped);
    }
    let now = clock(b);
    let mut scanned = Ok(());
    if force || now - js::number(hk::state(b).get("lastScan")) > SCAN_EVERY {
        scanned = hk::scan(b, now).and_then(|items| {
            let enabled = js::truthy(hks.get("enabled"));
            let auto: Vec<Value> = items
                .iter()
                .filter(|i| enabled && i["kind"] != "folders" && hks.pointer(&format!("/{}/mode", js::string(i.get("kind")))) == Some(&json!("auto")))
                .map(|i| json!({ "key": i["key"], "action": i["def"] }))
                .collect();
            if !auto.is_empty() {
                did.auto = hk::tidy(b, &auto, true)?.iter().filter(|r| js::truthy(r.get("done")) && r["done"] != "kept").count() as u64;
            }
            let held = b.keeper.items.lock().unwrap().clone();
            did.ask = held.len() as u64;
            let s2 = hk::state(b);
            let last_ask = js::number(s2.get("lastAsk"));
            if did.ask > 0 && (force || clock(b) - last_ask > ASK_EVERY) {
                let bytes: f64 = held.iter().map(|i| js::number(Some(js::or(i.get("bytes"), &json!(0))))).sum();
                crate::chat_writes::broadcast(b, json!({ "type": "tidy", "count": did.ask, "bytes": js::num(bytes) }));
                let mut s2 = s2;
                s2["lastAsk"] = js::num(clock(b).floor());
                hk::save_state(b, &s2);
            }
            Ok(())
        });
    }
    let mut out = json!({ "summaries": did.summaries, "topics": did.topics, "auto": did.auto, "ask": did.ask });
    if let Err(e) = scanned {
        return json!({ "error": e });
    }
    let mut s = hk::state(b);
    s["lastRun"] = js::num(clock(b).floor());
    hk::save_state(b, &s);
    if let Some(e) = did.error {
        out["error"] = json!(e);
    }
    out
}

/// The housekeeper's five-minute timer, while the desk runs (Brain::desk starts it).
pub fn start_timer(b: &Brain) {
    let me = b.twin();
    let _ = std::thread::Builder::new().name("housekeeping".into()).spawn(move || loop {
        std::thread::sleep(TICK_EVERY);
        let _ = tick(&me, false);
    });
}

/// POST /api/hk/run ("Tidy up now"): { started: true } and the round behind it, or { busy: true } while one runs.
pub fn post_run(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Tidying and topics can only be changed on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    if let Some(why) = unported(b, &cfg) {
        return Reply::err(501, &format!("not ported yet: {why}"));
    }
    if b.keeper.working.swap(true, Ordering::SeqCst) {
        return Reply::ok(json!({ "busy": true }));
    }
    let _ = b.desk();
    let me = b.twin();
    std::thread::spawn(move || {
        let did = tick(&me, true);
        me.keeper.working.store(false, Ordering::SeqCst);
        let mut ev = json!({ "type": "tidy-done" });
        for (k, v) in did.as_object().cloned().unwrap_or_default() {
            ev[k] = v;
        }
        crate::chat_writes::broadcast(&me, ev);
    });
    Reply::ok(json!({ "started": true }))
}

/// POST /api/chat/compact { sessionId } ("Sum up and carry on"): all but the last few messages move to the chat's
/// older part, which is summed up now. { moved, kept, summed }, or 409 while a job of this chat runs or waits.
pub fn post_compact(b: &Brain, c: &Call) -> Reply {
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = body.get("sessionId").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "main".into());
    let cfg = b.cfg();
    if chats::is_guest_id(&id) {
        return Reply::err(501, "not ported yet: Sum up and carry on in a guest chat");
    }
    if let Some(why) = unported(b, &cfg).filter(|w| w.contains("Lock my chats")) {
        return Reply::err(501, &format!("not ported yet: {why}"));
    }
    if crate::chat_writes::chat_busy(b, &id, true) {
        return Reply::err(409, "Bob is still on this chat. Wait until he has finished.");
    }
    let file = crate::chat_writes::session_file(b, &id);
    let mut msgs: Vec<Value> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
    let now = clock(b) as i64;
    crate::agent::chats::stamp(&mut msgs, now, crate::agent::live::new_msg_id);
    let mut cut = msgs.len().saturating_sub(COMPACT_KEEP);
    // Start on your message, never mid tool-call.
    while cut > 0 && msgs.get(cut).and_then(|m| m.get("role")).and_then(Value::as_str) != Some("user") {
        cut -= 1;
    }
    if cut == 0 {
        return Reply::ok(json!({ "moved": 0, "kept": msgs.len() }));
    }
    let dropped: Vec<Value> = msgs.drain(..cut).collect();
    for m in msgs.iter_mut() {
        if let Some(o) = m.as_object_mut() {
            o.shift_remove("fill");
        }
    }
    let sessions = chats::session_dir(b);
    crate::agent::chats::keep_older(&crate::agent::chats::older_file(&sessions, &id), &dropped);
    let keep = crate::agent::chats::history_keep(crate::status::model_for(&cfg, "bob").2.unwrap_or(0));
    crate::agent::chats::save_session(&file, &sessions, &id, &mut msgs, keep, now, crate::agent::live::new_msg_id);
    let summed = summarize_older(b, &cfg, &id).unwrap_or(false);
    Reply::ok(json!({ "moved": dropped.len(), "kept": msgs.len(), "summed": summed }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_json_takes_first_brace_to_last() {
        assert_eq!(parse_json("Here: {\"a\": 1} done"), Some(json!({ "a": 1 })));
        assert_eq!(parse_json("{\"a\": {\"b\": 2}}"), Some(json!({ "a": { "b": 2 } })));
        assert_eq!(parse_json("no json"), None);
        assert_eq!(parse_json("} {"), None);
        assert_eq!(parse_json("{a} and {b}"), None);
    }

    #[test]
    fn tail_counts_utf16_units() {
        assert_eq!(tail16("abcdef", 3), "def");
        assert_eq!(tail16("ab", 3), "ab");
        assert_eq!(tail16("a\u{1F600}b", 2), "b");
    }

    /// housekeeping.js tick from the five-minute timer: nothing until Bob has been idle ten minutes (no job, no
    /// activity), a scan at most every six hours, lastRun every time, and nothing with housekeeping off. With no brain
    /// loaded, no question is asked and no round shows in Tasks.
    #[test]
    fn the_idle_round_waits_for_quiet() {
        use crate::agent::live::{Desk, FixedLink, Setup};
        use std::sync::atomic::AtomicI64;
        let dir = std::env::temp_dir().join(format!("ls-hk-idle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inn").join("bob").join("sessions")).unwrap();
        let cfg_file = dir.join("config.json");
        std::fs::write(&cfg_file, "{}").unwrap();
        let home = crate::Home::new(cfg_file, Some(dir.clone()), &json!({}));
        let machine = crate::Machine { home_dir: dir.clone(), ..crate::Machine::test() };
        let b = Brain::with_machine(home.clone(), machine.clone());
        let clock = Arc::new(AtomicI64::new(1_800_000_000_000));
        let c2 = clock.clone();
        let (h2, m2) = (home.clone(), machine.clone());
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(crate::agent::Env { cfg: crate::config::load(&h2, &m2), home: h2.clone(), os: crate::agent::Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: crate::agent::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
            link: Arc::new(FixedLink { port: 9, wait: crate::agent::stream::Wait::default() }),
            now: Box::new(move || c2.load(Ordering::SeqCst)),
            zone: "UTC".into(),
            sessions: home.data_dir.join("sessions"),
        });
        let _ = b.agent.set(desk.clone());
        assert_eq!(tick(&b, false), json!({ "skipped": true }), "just started: not idle yet");
        clock.fetch_add(IDLE_MS, Ordering::SeqCst);
        assert_eq!(tick(&b, false), json!({ "summaries": 0, "topics": 0, "auto": 0, "ask": 0 }));
        let st = hk::state(&b);
        assert_eq!((st["lastScan"].as_f64(), st["lastRun"].as_f64()), (Some(1_800_000_600_000.0), Some(1_800_000_600_000.0)), "{st}");
        // An hour on: no new scan, but the round is noted.
        clock.fetch_add(3_600_000, Ordering::SeqCst);
        tick(&b, false);
        let st = hk::state(&b);
        assert_eq!((st["lastScan"].as_f64(), st["lastRun"].as_f64()), (Some(1_800_000_600_000.0), Some(1_800_004_200_000.0)));
        // A click in the window: not idle again for ten minutes.
        b.activity("POST", "/api/settings");
        assert_eq!(tick(&b, false), json!({ "skipped": true }));
        b.activity("POST", "/api/quit");
        clock.fetch_add(IDLE_MS, Ordering::SeqCst);
        assert!(tick(&b, false).get("skipped").is_none());
        // Housekeeping off: the timer does nothing.
        crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "housekeeping": { "enabled": false, "chosen": true } })).unwrap();
        clock.fetch_add(IDLE_MS, Ordering::SeqCst);
        assert_eq!(tick(&b, false), json!({ "skipped": true }));
        assert!(!runs_file(&b).exists(), "no brain loaded, so no round asked one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_round_says_what_it_did() {
        let dir = std::env::temp_dir().join(format!("ls-hk-runs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.json");
        std::fs::write(&cfg, "{}").unwrap();
        let home = crate::Home::new(cfg, Some(dir.clone()), &json!({}));
        let b = Brain::with_machine(home, crate::Machine { home_dir: dir.clone(), ..crate::Machine::test() });
        let mut list = vec![json!({ "id": "hk-1", "state": "working", "at": 5, "startedAt": 5 })];
        finish_in(&b, &mut list, &Did { summaries: 1, topics: 2, ..Did::default() }, false);
        assert_eq!(list[0]["done"], "1 chat summed up, Topics sorted in 2 chats");
        list[0]["state"] = json!("working");
        finish_in(&b, &mut list, &Did { error: Some("fetch failed".into()), ..Did::default() }, false);
        assert_eq!((list[0]["state"].as_str(), list[0]["error"].as_str()), (Some("failed"), Some("The brain said no: fetch failed")));
        list[0]["state"] = json!("working");
        finish_in(&b, &mut list, &Did { topics: 1, ..Did::default() }, true);
        assert_eq!(list[0]["error"], format!("{HK_STOPPED} Done before that: Topics sorted in 1 chat."));
        let v = view_of(&json!({ "id": "hk-1", "state": "done", "done": "x", "at": 1, "model": "m" }));
        assert_eq!(v["text"], "Housekeeping: x");
        assert_eq!(v["status"], "completed");
        assert!(v.get("error").is_none());
        // A round cut off by closing Bob is over when it is read again.
        std::fs::create_dir_all(b.home.data_dir.clone()).unwrap();
        std::fs::write(runs_file(&b), r#"[{"id":"hk-2","state":"working","at":3,"startedAt":4},{"x":1}]"#).unwrap();
        let l = load_runs(&b);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0]["state"].as_str(), l[0]["doneAt"].as_i64()), (Some("cancelled"), Some(4)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
