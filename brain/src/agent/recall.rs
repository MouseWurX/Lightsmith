//! What Bob carries into a turn besides the chat (brain-chats.js recall) and "Relevant memories only" (recall.js):
//! the summary of the chat's older part, the topic notes that fit the message, and, with the setting on, only the
//! memory lines that fit it (the rest of the memory file stays out of the instructions, bar the [always] lines).
//!
//! Matching is by meaning when the Memory slot's embedding model answers within the turn's wait (meaning.rs), and by
//! words otherwise (no model, the Gaming session, or a slow first load), as in Bob. Pinned messages (pins.js
//! pinsPrompt) and, with Auto notes, the quick notes that fit (notes.js notesPrompt) come in the same place.
//!
//! Memory settings (memory-more.js): "Expiring memories" (a line tagged [until: day] isn't read after that day) and
//! "Per-project memories" (with Relevant memories only: a project's lines only while the chat works on that project,
//! by name or by a tool touching a file in its folder).

use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use super::{jsre, Env};
use crate::housekeeping::norm_name;
use crate::js;

pub const RECALL_K: usize = 8;
pub const RECALL_CHARS: usize = 1500;
const RECENT: usize = 2;

pub fn recall_on(cfg: &Value) -> bool {
    super::is_true(cfg, "/memoryRecall")
}

/// topics.js words: the words of a text worth matching.
pub(crate) fn words(s: &str) -> Vec<String> {
    const STOP: &[&str] = &["the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "with", "is", "it", "this", "that", "be", "we", "i", "you", "my", "our", "at", "by", "from", "as", "are", "was", "what", "how", "about", "can", "do"];
    let mut out: Vec<String> = Vec::new();
    for w in norm_name(s).split(' ') {
        if w.len() > 2 && !STOP.contains(&w) && !out.iter().any(|x| x == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// topics.js overlap: shared words over the smaller set.
pub fn overlap(a: &str, b: &str) -> f64 {
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let n = a.iter().filter(|w| b.contains(w)).count();
    n as f64 / a.len().min(b.len()) as f64
}

/// One memory line Bob can pick (recall.js parseMemory).
#[derive(Debug, Clone)]
pub struct Line {
    pub i: usize,
    pub text: String,
    pub project: String,
    pub always: bool,
    /// recall.js lineKey: what the line's vector is kept under.
    pub key: String,
}

/// recall.js factText: what a line says, without the bullet, date and tags.
pub fn fact_text(line: &str) -> String {
    let t = jsre::replace(r"^\s*[-*]\s*", "", line, "");
    let t = jsre::replace(r"\[(?:topic|project|from|until):[^\]]*\]", "gi", &t, "");
    let t = jsre::replace(r"\[always\]", "gi", &t, "");
    let t = jsre::replace(r"\(\d{4}-\d{2}-\d{2}\)", "g", &t, "");
    js::trim(&jsre::replace(r"\s+", "g", &t, " ")).to_string()
}

fn project_of(line: &str) -> String {
    jsre::first(r"\[project:\s*([^\]]+)\]", "i", line).and_then(|m| m.get(1).cloned().flatten()).map(|(_, p)| js::trim(&p).to_string()).unwrap_or_default()
}

/// recall.js parseMemory. `today` (YYYY-MM-DD, with Expiring memories on): lines whose [until: day] has passed are left
/// out; "" keeps every line.
pub fn parse_memory(text: &str, today: &str) -> Vec<Line> {
    text.split('\n')
        .map(|raw| raw.trim_end())
        .filter(|raw| !js::trim(raw).is_empty() && !jsre::test(r"^\s*#", "", raw) && js::len16(&fact_text(raw)) > 3)
        .filter(|raw| today.is_empty() || { let u = until_of(raw); u.is_empty() || u.as_str() >= today })
        .enumerate()
        .map(|(i, raw)| {
            let text = fact_text(raw);
            Line { i, key: super::meaning::line_key(&norm_name(&text)), project: project_of(raw), always: jsre::test(r"\[always\]", "i", raw), text }
        })
        .collect()
}

/// recall.js activeProject: a project named in the message, else the one this chat was on, else the closest topic
/// note's, else the main project. Returns (project, why).
pub fn active_project(cfg: &Value, text: &str, sticky: &str, topic_project: &str, bank_names: &[String]) -> (String, &'static str) {
    let mut names: Vec<String> = Vec::new();
    let projects: Vec<String> = cfg.get("projects").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
    for n in projects.iter().chain(bank_names.iter()) {
        if !n.is_empty() && !names.contains(n) {
            names.push(n.clone());
        }
    }
    let said = format!(" {} ", norm_name(text));
    let mut named: Vec<&String> = names.iter().filter(|n| !norm_name(n).is_empty() && said.contains(&format!(" {} ", norm_name(n)))).collect();
    named.sort_by_key(|n| std::cmp::Reverse(js::len16(n)));
    if let Some(n) = named.first() {
        return ((*n).clone(), "named");
    }
    if !sticky.is_empty() {
        return (sticky.to_string(), "chat");
    }
    if !topic_project.is_empty() {
        if let Some(n) = names.iter().find(|n| norm_name(n) == norm_name(topic_project)) {
            return (n.clone(), "topic");
        }
    }
    if let Some(d) = cfg.get("defaultProject").and_then(Value::as_str).filter(|d| names.iter().any(|n| n == d)) {
        return (d.to_string(), "main");
    }
    (String::new(), "")
}

/// recall.js pickMemories, by words: the [always] lines, then the best fits (at most 8, about 1,500 characters), in
/// the file's order. `strict` (Per-project memories): on no project, only the general lines.
pub fn pick_memories(lines: &[Line], text: &str, project: &str, strict: bool) -> Vec<Line> {
    pick_memories_by(lines, text, project, strict, None, &BTreeMap::new())
}

/// recall.js pickMemories: a line with a vector is scored by meaning against the message's vector `q` (kept above
/// 0.55), the rest by words (above 0.34).
pub fn pick_memories_by(lines: &[Line], text: &str, project: &str, strict: bool, q: Option<&[f64]>, vecs: &BTreeMap<String, Vec<f64>>) -> Vec<Line> {
    let in_bank = |l: &Line| l.project.is_empty() || (project.is_empty() && !strict) || (!project.is_empty() && norm_name(&l.project) == norm_name(project));
    let pool: Vec<&Line> = lines.iter().filter(|l| in_bank(l)).collect();
    let always: Vec<&Line> = pool.iter().copied().filter(|l| l.always).collect();
    let rest: Vec<&Line> = pool.iter().copied().filter(|l| !l.always).collect();
    let newest: Vec<&str> = rest.iter().rev().take(RECENT).map(|l| l.key.as_str()).collect();
    let mut scored: Vec<(&Line, f64)> = rest
        .iter()
        .map(|l| {
            let v = q.and_then(|q| vecs.get(&l.key).map(|v| (q, v)));
            let mut s = match v {
                Some((q, v)) => super::meaning::cosine(q, v),
                None => overlap(text, &l.text) * 0.9,
            };
            if !project.is_empty() && !l.project.is_empty() {
                s += 0.05;
            }
            if project.is_empty() && !l.project.is_empty() {
                s -= 0.03;
            }
            if newest.contains(&l.key.as_str()) {
                s += 0.03;
            }
            (*l, s, v.is_some())
        })
        .filter(|(_, s, by_meaning)| *s >= if *by_meaning { 0.55 } else { 0.34 })
        .map(|(l, s, _)| (l, s))
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<Line> = Vec::new();
    let mut chars = 0;
    for l in &always {
        out.push((*l).clone());
        chars += js::len16(&l.text);
    }
    for (l, _) in scored {
        if out.len() >= always.len() + RECALL_K || chars + js::len16(&l.text) > RECALL_CHARS {
            break;
        }
        out.push(l.clone());
        chars += js::len16(&l.text);
    }
    out.sort_by_key(|l| l.i);
    out
}

fn line_out(l: &Line) -> String {
    format!("- {}{}", l.text, if l.project.is_empty() { String::new() } else { format!(" [{}]", l.project) })
}

/// recall.js recallText.
pub fn recall_text(picked: &[Line], project: &str, user: &str) -> String {
    if picked.is_empty() {
        return String::new();
    }
    let head = if project.is_empty() { format!("Things you remember about {user} that fit this message (from your memory file):") } else { format!("Things you remember that fit this message ({user}'s general memories and the {project} memory bank):") };
    format!("{head}\n{}", picked.iter().map(line_out).collect::<Vec<_>>().join("\n"))
}

/// recall.js alwaysText: what stays in the instructions with recall on.
pub fn always_text(text: &str, today: &str) -> String {
    parse_memory(text, today).iter().filter(|l| l.always).map(|l| format!("- {}", l.text)).collect::<Vec<_>>().join("\n")
}

/// recall.js tagLine.
pub fn tag_line(fact: &str, project: &str) -> String {
    let p = js::slice(js::trim(&project.replace(['[', ']'], "")), 60);
    if p.is_empty() {
        fact.to_string()
    } else {
        format!("{fact} [project: {p}]")
    }
}

/// memory-more.js fromTag: where a memory came from, with Memory sources on (" [from: chat id]", else "").
pub fn from_tag(cfg: &Value, chat: &str) -> String {
    let id = crate::chats::safe_id(chat);
    if super::is_true(cfg, "/memorySources") && !id.is_empty() { format!(" [from: {id}]") } else { String::new() }
}

/// topics.js Topics.load: every topic (none when there's no file).
fn topics_all(data_dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(data_dir.join("topics.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|d| d.get("topics").and_then(Value::as_array).cloned()).unwrap_or_default()
}

/// topics.js Topics.relevant: the 3 notes that fit best. With the message's vector `q`, a topic with a fresh vector
/// is scored by meaning, the rest by words, and the bar is 0.5 instead of 0.35.
fn topics_relevant(topics: Vec<Value>, text: &str, q: Option<&[f64]>) -> Vec<Value> {
    let s = |t: &Value, k: &str| t.get(k).map(|v| js::string(Some(v))).filter(|v| v != "undefined" && v != "null").unwrap_or_default();
    let mut scored: Vec<(Value, f64)> = topics
        .into_iter()
        .filter(|t| js::truthy(t.get("note")) || js::truthy(t.get("summary")))
        .map(|t| {
            let aliases = t.get("aliases").and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            let sc = match (q, super::meaning::fresh_vec(&t)) {
                (Some(q), Some(v)) => super::meaning::cosine(q, &v),
                _ => overlap(text, &format!("{} {} {} {aliases}", s(&t, "project"), s(&t, "name"), s(&t, "summary"))) * 0.9,
            };
            (t, sc)
        })
        .filter(|(_, sc)| *sc >= if q.is_some() { 0.5 } else { 0.35 })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(3).map(|(t, _)| t).collect()
}

/// The chat's own early part, summed up, as the turn note says it.
pub fn earlier(summary: &str) -> String {
    format!("Earlier in this chat (summed up): {summary}")
}

/// brain-chats.js recall by words only (no embedding model).
pub fn recall(env: &Env, session: &str, text: &str, sticky: &mut HashMap<String, String>, today: &str) -> (String, String) {
    let (words, project, _) = recall_by(env, session, text, sticky, today, None);
    (words, project)
}

/// brain-chats.js recall: the pinned messages, the chat's summary, the topic notes, (with recall on) the memory lines
/// that fit and (with Auto notes on) the quick notes that fit. `sticky` is brain.memProject: the project each chat was
/// last on by name (or, with Per-project memories, by a file a tool touched). `today` is YYYY-MM-DD in Bob's time zone
/// (only read with Expiring memories on). `embed` is the Memory slot's embedding model when one is here: the message
/// is embedded (at most 1.5 s) when there are topics or recall is on and the model is in use anyway (meaning.rs
/// `wanted`). Returns the words, the project a new quick note is tagged with (brain.notesProject) and the message's
/// vector (brain.recallVec), for the other matches of the turn.
pub fn recall_by(env: &Env, session: &str, text: &str, sticky: &mut HashMap<String, String>, today: &str, embed: Option<Arc<super::meaning::Embed>>) -> (String, String, Option<Vec<f64>>) {
    let mut parts: Vec<String> = Vec::new();
    let sessions = env.home.data_dir.join("sessions");
    // Pin messages (pins.js pinsPrompt): the pinned ones no longer in the chat's own messages.
    if !session.is_empty() {
        let pinned = pins_prompt(env, session);
        if !pinned.is_empty() {
            parts.push(pinned);
        }
    }
    if !session.is_empty() {
        let id: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(80).collect();
        let sum = crate::chats::read_vault_text(&sessions.join(format!("{id}.summary.json"))).ok().flatten().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
        if let Some(s) = sum.as_ref().and_then(|v| v.get("summary")).filter(|v| js::truthy(Some(v))) {
            parts.push(earlier(&js::string(Some(s))));
        }
    }
    let want = embed.is_some() && super::meaning::wanted(&env.cfg);
    let topics = topics_all(&env.home.data_dir);
    let mut q: Option<Vec<f64>> = None;
    if want && (!topics.is_empty() || recall_on(&env.cfg)) {
        q = super::meaning::query_vec(&env.cfg, embed.clone().unwrap(), text);
    }
    let notes = if topics.is_empty() { Vec::new() } else { topics_relevant(topics, text, q.as_deref()) };
    let topic_project = notes.first().and_then(|t| t.get("project")).filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    if !notes.is_empty() {
        let lines: Vec<String> = notes
            .iter()
            .map(|t| {
                let s = |k: &str| t.get(k).filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
                let body = if s("note").is_empty() { s("summary") } else { s("note") };
                let open = t.get("open").and_then(Value::as_array).filter(|a| !a.is_empty()).map(|a| format!(" Open: {}", a.iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join("; "))).unwrap_or_default();
                let project = s("project");
                format!("- {}{}: {}{open}", if project.is_empty() { String::new() } else { format!("{project} > ") }, s("name"), js::slice(&body, 600))
            })
            .collect();
        parts.push(format!("Notes from earlier talks (topics; the user can edit these):\n{}", lines.join("\n")));
    }
    let day = if expiry_on(&env.cfg) { today } else { "" };
    if recall_on(&env.cfg) {
        let file = env.cfg.get("memoryFile").and_then(Value::as_str).map(Into::into).unwrap_or_else(|| env.home.inn_dir.join("bob-memory.md"));
        let lines = parse_memory(&super::prompt::read_text(&file), day);
        if !lines.is_empty() {
            let mut banks: Vec<String> = Vec::new();
            for l in &lines {
                if !l.project.is_empty() && !banks.contains(&l.project) {
                    banks.push(l.project.clone());
                }
            }
            let held = sticky.get(session).cloned().unwrap_or_default();
            let (project, why) = active_project(&env.cfg, text, &held, &topic_project, &banks);
            if !session.is_empty() && why == "named" {
                sticky.insert(session.to_string(), project.clone());
            }
            let model = super::meaning::embed_model(&env.cfg);
            let vecs = if q.is_some() { super::meaning::memory_vectors(&env.home.data_dir, &super::meaning::vec_key(&model)) } else { BTreeMap::new() };
            let fresh: Vec<Line> = pick_memories_by(&lines, text, &project, where_on(&env.cfg), q.as_deref(), &vecs).into_iter().filter(|l| !l.always).collect();
            // Lines with no vector yet get one in the background (Bob's idle housekeeping does it), so the next
            // message is matched by meaning.
            if let (true, Some(e)) = (want, embed.clone()) {
                if lines.iter().any(|l| !vecs.contains_key(&l.key)) {
                    let rows: Vec<(String, String, String)> = lines.iter().map(|l| (l.key.clone(), l.project.clone(), l.text.clone())).collect();
                    let dir = env.home.data_dir.clone();
                    let _ = std::thread::Builder::new().name("memory-vectors".into()).spawn(move || super::meaning::fill_memory(&dir, &model, &rows, e.as_ref()));
                }
            }
            let user = env.cfg.get("userName").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("the user");
            let mem = recall_text(&fresh, &project, user);
            if !mem.is_empty() {
                parts.push(mem);
            }
        }
    }
    // Auto notes (notes.js): the quick notes that fit, and the project a new note's #tag comes from.
    let mut notes_project = String::new();
    if super::notes::smart_on(&env.cfg) {
        let held = sticky.get(session).cloned().unwrap_or_default();
        let (p, _) = active_project(&env.cfg, text, &held, &topic_project, &[]);
        notes_project = if p.is_empty() { topic_project.clone() } else { p };
        let fit = super::notes::notes_prompt(env, text, &notes_project);
        if !fit.is_empty() {
            parts.push(fit);
        }
    }
    (parts.join("\n\n"), notes_project, q)
}

/// pins.js pinsPrompt: the messages pinned in this chat that are no longer among its messages, word for word.
fn pins_prompt(env: &Env, session: &str) -> String {
    if !super::is_true(&env.cfg, "/pinMessages") {
        return String::new();
    }
    let id: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let read = |p: std::path::PathBuf| crate::chats::read_vault_text(&p).ok().flatten().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
    let sessions = env.home.data_dir.join("sessions");
    let in_view: Vec<String> = read(sessions.join(format!("{id}.json"))).and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|m| m.get("id").filter(|i| js::truthy(Some(i))).map(|i| js::string(Some(i)))).collect();
    let pins = crate::chats::read_pins(&sessions.join(format!("{}.pins.json", crate::chats::safe_id(session))));
    let out: Vec<&Value> = pins.iter().filter(|p| !p.get("id").is_some_and(|i| in_view.contains(&js::string(Some(i))))).collect();
    if out.is_empty() {
        return String::new();
    }
    let who = super::who(&env.cfg);
    let lines: Vec<String> = out.iter().map(|p| format!("- {}: {}", if p.get("role").and_then(Value::as_str) == Some("user") { who.as_str() } else { "You" }, jsre::replace(r"\s+", "g", &js::string_or_empty(p.get("text")), " "))).collect();
    format!("Pinned in this chat ({who} asked you to keep these in mind, word for word):\n{}", lines.join("\n"))
}

// ---- memory-more.js: Expiring memories and Per-project memories ------------------------------------------------

pub fn expiry_on(cfg: &Value) -> bool {
    super::is_true(cfg, "/memoryExpiry")
}

/// whereOn: Per-project memories works with Relevant memories only.
pub fn where_on(cfg: &Value) -> bool {
    super::is_true(cfg, "/memoryWhere") && recall_on(cfg)
}

/// untilOf: the day in a line's [until: YYYY-MM-DD] tag, or "".
pub fn until_of(line: &str) -> String {
    jsre::first(r"\[until:\s*(\d{4}-\d{2}-\d{2})\]", "i", line).and_then(|m| m.get(1).cloned().flatten()).map(|(_, d)| d).unwrap_or_default()
}

/// dropExpired: the memory text without the lines whose day has passed, and those lines.
pub fn drop_expired(text: &str, today: &str) -> (String, Vec<String>) {
    let mut gone = Vec::new();
    let kept: Vec<&str> = text
        .split('\n')
        .filter(|l| {
            let u = until_of(l);
            if !u.is_empty() && u.as_str() < today {
                gone.push(l.to_string());
                false
            } else {
                true
            }
        })
        .collect();
    (kept.join("\n"), gone)
}

/// keepUntil: "today", "day", "week", "month", "N days", "N weeks", "N months" or a date (YYYY-MM-DD) as the last day
/// the memory is read. "" keeps it for good (anything unclear, or a day already gone).
pub fn keep_until(keep: &str, today: &str) -> String {
    let k = js::trim(keep).to_lowercase();
    let is_day = |d: &str| jsre::test(r"^\d{4}-\d{2}-\d{2}$", "", d);
    if k.is_empty() || !is_day(today) {
        return String::new();
    }
    let noon = |d: &str| crate::reminders::utc_epoch(&format!("{d}T12:00"));
    let Some(base) = noon(today) else { return String::new() };
    const DAY: i64 = 86_400_000;
    if is_day(&k) {
        return match noon(&k) {
            // Date.parse rejects a day that doesn't exist (2026-02-30); the check below keeps to real days.
            Some(t) if t >= base && t - base <= 2 * 366 * DAY && super::run_tools::ymd(t) == k => k,
            _ => String::new(),
        };
    }
    let short = jsre::replace(r"^(a|one|the|this)\s+", "", &k, "");
    let named = match short.as_str() {
        "today" => Some(0),
        "day" | "tomorrow" => Some(1),
        "week" => Some(7),
        "weekend" => Some(3),
        "month" => Some(30),
        "year" => Some(365),
        _ => None,
    };
    let days = named.or_else(|| {
        let m = jsre::first(r"^(\d{1,3})\s*(day|days|week|weeks|month|months)$", "", &k)?;
        let n: i64 = m[1].clone()?.1.parse().ok()?;
        let unit = m[2].clone()?.1;
        Some(n * if unit.starts_with("week") { 7 } else if unit.starts_with("month") { 30 } else { 1 })
    });
    match days {
        Some(d) if d <= 731 => super::run_tools::ymd(base + d * DAY),
        _ => String::new(),
    }
}

/// untilTag: " [until: day]" for a memory kept only so long (with Expiring memories on), else "".
pub fn until_tag(cfg: &Value, keep: &str, today: &str) -> String {
    if !expiry_on(cfg) {
        return String::new();
    }
    let d = keep_until(keep, today);
    if d.is_empty() {
        String::new()
    } else {
        format!(" [until: {d}]")
    }
}

/// projectOfPath: the project whose folder holds this file (the deepest one), or "".
fn project_of_path(cfg: &Value, file: &str) -> String {
    let p = std::path::Path::new(file);
    if !js::is_abs(file) {
        return String::new();
    }
    let mut best = (String::new(), -1i64);
    for (name, dir) in cfg.get("projects").and_then(Value::as_object).into_iter().flatten() {
        let Some(d) = dir.as_str().filter(|d| !d.is_empty()) else { continue };
        if super::run_tools::is_inside(std::path::Path::new(d), p) && js::len16(d) as i64 > best.1 {
            best = (name.clone(), js::len16(d) as i64);
        }
    }
    best.0
}

/// pathsInArgs: full paths named in a tool call's inputs, one level deep, at most 20.
fn paths_in_args(args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut look = |v: &Value| {
        if let Some(s) = v.as_str() {
            if js::len16(s) < 1024 && (std::path::Path::new(s).is_absolute() || jsre::test(r"^[A-Za-z]:[\\/]", "", s)) {
                out.push(s.to_string());
            }
        }
    };
    for v in args.as_object().into_iter().flat_map(|o| o.values()) {
        match v {
            Value::Array(a) => a.iter().take(20).for_each(&mut look),
            Value::Object(o) => o.values().take(20).for_each(&mut look),
            v => look(v),
        }
    }
    out.truncate(20);
    out
}

/// projectOfCall: the one project a tool call worked in, from the paths in its inputs ("" for none or several).
pub fn project_of_call(cfg: &Value, args: &Value) -> String {
    let mut found: Vec<String> = Vec::new();
    for p in paths_in_args(args) {
        let n = project_of_path(cfg, &p);
        if !n.is_empty() && !found.contains(&n) {
            found.push(n);
        }
    }
    if found.len() == 1 {
        found.remove(0)
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_lines_that_fit_and_keeps_banks_apart() {
        let text = "# Memory\n- Sam likes green tea (2026-01-02)\n- The boiler service is due in March (2026-02-01)\n- Uses tabs, not spaces [project: Garden App] (2026-03-01)\n- Call me Sam [always]\n- Deploys go out on Fridays [project: Shop] (2026-03-02)\n";
        let lines = parse_memory(text, "");
        assert_eq!(lines.len(), 5);
        assert_eq!(always_text(text, ""), "- Call me Sam");
        let got = pick_memories(&lines, "When is the boiler service due?", "", false);
        assert_eq!(got.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["The boiler service is due in March", "Call me Sam"]);
        let cfg = json!({ "projects": { "Garden App": "/x" } });
        assert_eq!(active_project(&cfg, "Fix the garden app build", "", "", &[]), ("Garden App".to_string(), "named"));
        let on = pick_memories(&lines, "Which spaces or tabs does the garden app use", "Garden App", false);
        // Per-project memories: on no project, only the general lines.
        let general = pick_memories(&lines, "Which spaces or tabs do we use", "", true);
        assert!(general.iter().all(|l| l.project.is_empty()));
        assert!(pick_memories(&lines, "Which spaces or tabs do we use", "", false).iter().any(|l| l.project == "Garden App"));
        assert!(on.iter().any(|l| l.project == "Garden App") && !on.iter().any(|l| l.project == "Shop"));
        assert_eq!(tag_line("x", "[Shop]"), "x [project: Shop]");
    }

    /// recall.js pickMemories by meaning: a line with a vector is kept only above 0.55, whatever its words; lines
    /// with none are matched by words. Scores worked out with Bob's pickMemories on the same vectors.
    #[test]
    fn lines_with_vectors_are_matched_by_meaning() {
        let text = "- Sam likes green tea (2026-01-02)\n- The boiler service is due in March (2026-02-01)\n- Plant the peas in April\n";
        let lines = parse_memory(text, "");
        let mut vecs = BTreeMap::new();
        vecs.insert(lines[0].key.clone(), vec![1.0, 0.0]);
        vecs.insert(lines[1].key.clone(), vec![0.0, 1.0]);
        // "hot drinks" shares no word with the tea line, but means it; the boiler line shares words but not meaning.
        let got = pick_memories_by(&lines, "the boiler service hot drinks", "", false, Some(&[0.9, 0.1]), &vecs);
        assert_eq!(got.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Sam likes green tea"]);
        let words = pick_memories_by(&lines, "the boiler service hot drinks", "", false, None, &vecs);
        assert_eq!(words.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["The boiler service is due in March"]);
        let topics = vec![json!({ "name": "Tea", "summary": "drinks", "note": "n", "vec": [1.0, 0.0], "vp": 1 }), json!({ "name": "Boiler service", "summary": "boiler", "note": "m", "vec": [0.0, 1.0] })];
        let picked = topics_relevant(topics.clone(), "boiler service", Some(&[1.0, 0.0]));
        assert_eq!(picked.iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Tea", "Boiler service"], "an old vector (no vp) is matched by words");
        assert_eq!(topics_relevant(topics, "boiler service", None).len(), 1);
    }

    #[test]
    fn expiring_memories_run_out_after_their_day() {
        assert_eq!(keep_until("week", "2026-03-14"), "2026-03-21");
        assert_eq!(keep_until("3 days", "2026-03-14"), "2026-03-17");
        assert_eq!(keep_until("a month", "2026-03-14"), "2026-04-13");
        assert_eq!(keep_until("2026-04-01", "2026-03-14"), "2026-04-01");
        assert_eq!(keep_until("2026-03-01", "2026-03-14"), "");
        assert_eq!(keep_until("forever-ish", "2026-03-14"), "");
        assert_eq!(keep_until("999 days", "2026-03-14"), "");
        let text = "- Sam is in Paris [until: 2026-03-13] (2026-03-10)\n- Sam likes tea (2026-03-01)\n- Guests stay [until: 2026-03-14]";
        assert_eq!(parse_memory(text, "2026-03-14").iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Sam likes tea", "Guests stay"]);
        assert_eq!(parse_memory(text, "").len(), 3);
        let (kept, gone) = drop_expired(text, "2026-03-14");
        assert_eq!(gone, ["- Sam is in Paris [until: 2026-03-13] (2026-03-10)"]);
        assert!(!kept.contains("Paris"));
        assert_eq!(until_tag(&json!({ "memoryExpiry": true }), "week", "2026-03-14"), " [until: 2026-03-21]");
        assert_eq!(until_tag(&json!({}), "week", "2026-03-14"), "");
    }

    #[test]
    fn a_tool_on_a_projects_file_names_the_project() {
        // Full paths as this system writes them (a folder that needn't exist; nothing is written).
        let base = std::env::temp_dir().join("ls-recall-projects");
        let at = |rel: &str| rel.split('/').fold(base.clone(), |p, part| p.join(part)).display().to_string();
        let cfg = json!({ "projects": { "Garden": at("garden"), "Beds": at("garden/beds"), "Shop": at("shop") } });
        assert_eq!(project_of_call(&cfg, &json!({ "path": at("garden/plan.md") })), "Garden");
        assert_eq!(project_of_call(&cfg, &json!({ "path": at("garden/beds/north.txt") })), "Beds");
        assert_eq!(project_of_call(&cfg, &json!({ "from": at("garden/a"), "to": at("shop/b") })), "");
        assert_eq!(project_of_call(&cfg, &json!({ "path": "plan.md" })), "");
        assert_eq!(project_of_call(&cfg, &json!({ "items": [{ "x": 1 }, at("shop/list.csv")] })), "Shop");
    }
}
