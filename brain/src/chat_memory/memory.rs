// Group "memory-writes" (cut-over): Bob's memory file changed and looked through from Settings, the memories that
// fit a phone's message, and the Sunday digest made on request, ported from Bob's Node brain (server.js,
// memory-more.js, digest.js).
//
//   POST /api/memory/text     { text }   the whole memory file saved as typed (Settings), the change logged
//   GET  /api/memory/sources             every memory with the chat it came from ("Memory sources")
//   POST /api/memory/forget   { key }    the line(s) with that key taken out ("Forget this one")
//   POST /api/memory/recall   { session, text }  what Bob would recall for this message (Bob for Android)
//   POST /api/digest/now                 "Make this week's digest now": the note written and shown in the chat
//
// GET /api/memory/text is in memory.rs (group "memory").
//
// Node behaviour kept:
// - With "Lock my chats and memory" on, the memory file is scrambled with a key only Node holds: Rust answers 401 as
//   Node does while locked.
// - The memory change goes in memory-changes.jsonl ("you, in Settings"; housekeeping.rs log_memory_change).
// - Recall gives the chat's summary, the topic notes that fit and the memory lines that fit (agent/recall.rs), and
//   the [always] lines. Deliberate differences, as in the Rust agent: topics are matched by words only (Node also
//   matches by meaning when the housekeeper's embedding model answers within 1.5 s), pinned messages are not added,
//   and the project a phone's chat was last on by name is not kept between calls.
// - The digest's chat list is sorted by day, newest first; chats of the same day keep the order they are read in
//   (Node's comparator never answers "the same", so V8 may order them otherwise).

use super::{body, log, today};
use crate::js::{self, get};
use crate::{chats, Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::PathBuf;

const LOCKED: &str = "Bob is locked: type the passcode to open your chats and memory.";
const MAGIC: &[u8] = b"BOBVAULT1\n";

fn memory_file(b: &Brain, cfg: &Value) -> PathBuf {
    match get(cfg, "memoryFile").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(f) => PathBuf::from(f),
        None => b.home.inn_dir.join("bob-memory.md"),
    }
}

/// vault.js vaultOn (the owner's lock; Rust answers only without people's profiles).
fn vault_on(cfg: &Value) -> bool {
    js::is_true(js::at(cfg, &["lock", "encrypt"])) && js::is_true(js::at(cfg, &["lock", "enabled"]))
}

/// vault.js readText: Ok(None) for a file that isn't there, Err for a scrambled one.
fn read_memory(f: &std::path::Path) -> Result<Option<String>, ()> {
    match std::fs::read(f) {
        Ok(buf) if buf.starts_with(MAGIC) => Err(()),
        Ok(buf) => Ok(Some(String::from_utf8_lossy(&buf).into_owned())),
        Err(_) => Ok(None),
    }
}

/// vault.js writeText for the memory file: saved whole, the change logged by `who`.
fn write_memory(cfg: &Value, f: &std::path::Path, text: &str, who: &str) -> std::io::Result<()> {
    let before = std::fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    crate::saving::save_file(f, text)?;
    crate::housekeeping::log_memory_change(cfg, &before, text, who, js::now_ms());
    Ok(())
}

/// POST /api/memory/text.
pub fn post_text(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Bob's memory can only be edited on this replicant matrix itself.");
    }
    if !c.raw.is_empty() && c.body.is_none() {
        return Reply::err(500, "That wasn't readable.");
    }
    let cfg = b.cfg();
    if vault_on(&cfg) {
        return Reply::err(401, LOCKED);
    }
    let bd = body(c);
    let text = match bd.get("text") {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    };
    let text = js::slice(&text, 500_000);
    if let Err(e) = write_memory(&cfg, &memory_file(b, &cfg), &text, "you, in Settings") {
        return Reply::err(500, &e.to_string());
    }
    log(b, "settings", "Bob's memory edited in Settings (your click)");
    Reply::ok(json!({ "ok": true }))
}

// ---- memory-more.js -----------------------------------------------------------------------------------------------

const FROM_TAG: &str = r"\[from:\s*([^\]]+)\]";
const UNTIL_TAG: &str = r"\[until:\s*(\d{4}-\d{2}-\d{2})\]";

fn tag(src: &str, line: &str) -> String {
    crate::agent::jsre::first(src, "i", line).and_then(|m| m.get(1).cloned().flatten()).map(|(_, v)| v).unwrap_or_default()
}

/// recall.js projectOf.
fn project_of(line: &str) -> String {
    js::trim(&tag(r"\[project:\s*([^\]]+)\]", line)).to_string()
}

/// recall.js lineKey: the first 16 hex digits of the SHA-1 of the fact's normalised words.
pub fn line_key(line: &str) -> String {
    let h = crate::hash::sha1_hex(crate::housekeeping::norm_name(&crate::agent::recall::fact_text(line)).as_bytes());
    h[..16].to_string()
}

/// `!l.trim() || /^\s*#/.test(l)`: JavaScript's \s takes in the byte-order mark too.
fn skip_line(l: &str) -> bool {
    let t = l.trim_start_matches(js::is_js_space);
    t.is_empty() || t.starts_with('#')
}

/// memory-more.js memorySources: newest first, at most 300. `title` gives a chat's title and whether it is gone.
fn memory_sources(text: &str, title: &dyn Fn(&str) -> Option<(String, bool)>, today: &str) -> Vec<Value> {
    let mut rows = vec![];
    for raw in text.split('\n') {
        if skip_line(raw) {
            continue;
        }
        let bare = crate::agent::jsre::replace(UNTIL_TAG, "i", &crate::agent::jsre::replace(FROM_TAG, "i", raw, ""), "");
        let t = crate::agent::recall::fact_text(&bare);
        if js::len16(&t) <= 3 {
            continue;
        }
        let from = js::trim(&tag(FROM_TAG, raw)).to_string();
        let until = tag(UNTIL_TAG, raw);
        let c = if from.is_empty() { None } else { title(&from) };
        rows.push(json!({
            "key": line_key(raw), "text": js::slice(&t, 300), "project": project_of(raw), "from": from,
            "title": c.as_ref().map(|x| x.0.clone()).unwrap_or_default(),
            "chatGone": !from.is_empty() && c.as_ref().is_none_or(|x| x.1),
            "until": until, "expired": !today.is_empty() && !until.is_empty() && until.as_str() < today,
        }));
    }
    rows.reverse();
    rows.truncate(300);
    rows
}

/// GET /api/memory/sources.
pub fn get_sources(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Bob's memory can only be looked through on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let on = cfg.get("memorySources") == Some(&json!(true));
    let text = match read_memory(&memory_file(b, &cfg)) {
        Err(()) => return Reply::err(401, LOCKED),
        Ok(None) => return Reply::ok(json!({ "on": on, "rows": [] })),
        Ok(Some(t)) => t,
    };
    let ids = chats::chat_ids(b);
    let tidied: Vec<(String, String)> = chats::summaries(b).iter().map(|x| (js::string(x.get("id")), js::string(x.get("title")))).collect();
    let title = |id: &str| -> Option<(String, bool)> {
        if ids.iter().any(|x| x == id) {
            let all = chats::whole_chat(b, id).unwrap_or_default();
            let refs: Vec<&Value> = all.iter().collect();
            return Some((chats::chat_title(&refs), false));
        }
        // new Map(...): the last entry with an id wins.
        tidied.iter().rev().find(|(i, _)| i == id).map(|(_, t)| (t.clone(), true))
    };
    let day = today(b, &cfg, js::now_ms());
    Reply::ok(json!({ "on": on, "rows": memory_sources(&text, &title, &day) }))
}

/// memory-more.js forgetLine: the memory file without the line(s) with this key, and how many went.
pub fn forget_line(text: &str, key: &str) -> (String, usize) {
    let mut n = 0;
    let kept: Vec<&str> = text
        .split('\n')
        .filter(|l| {
            if skip_line(l) || line_key(l) != key {
                return true;
            }
            n += 1;
            false
        })
        .collect();
    (kept.join("\n"), n)
}

/// POST /api/memory/forget.
pub fn post_forget(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Bob's memory can only be changed on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let f = memory_file(b, &cfg);
    let text = match read_memory(&f) {
        Err(()) => return Reply::err(401, LOCKED),
        Ok(None) => return Reply::err(500, &format!("ENOENT: no such file or directory, open '{}'", f.display())),
        Ok(Some(t)) => t,
    };
    let key = if js::truthy(body(c).get("key")) { js::string(body(c).get("key")) } else { String::new() };
    let (kept, n) = forget_line(&text, &key);
    if n > 0 {
        if vault_on(&cfg) {
            return Reply::err(401, LOCKED);
        }
        if let Err(e) = write_memory(&cfg, &f, &kept, "") {
            return Reply::err(500, &e.to_string());
        }
        log(b, "settings", "one memory forgotten in Settings (your click)");
    }
    Reply::ok(json!({ "ok": true, "forgot": n }))
}

/// POST /api/memory/recall: the memories that fit a message, for a chat the phone answers with its own brain.
pub fn post_recall(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !crate::agent::recall::recall_on(&cfg) {
        return Reply::ok(json!({ "on": false, "text": "" }));
    }
    let bd = body(c);
    let text = js::slice(&if js::truthy(bd.get("text")) { js::string(bd.get("text")) } else { String::new() }, 4000);
    let raw = if js::truthy(bd.get("session")) { js::string(bd.get("session")) } else { String::new() };
    let session: String = js::slice(&raw.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>(), 64);
    let env = crate::agent::Env {
        cfg: cfg.clone(),
        home: b.home.clone(),
        os: crate::agent::Os::from_platform(&b.machine.platform),
        home_dir: b.machine.home_dir.display().to_string(),
        ram_total: 0,
        ram_free: 0,
        can: crate::agent::Can::default(),
        max_ctx: None,
        meaning_groups: Vec::new(),
        recalled: String::new(),
        machine: Some(b.machine.clone()),
    };
    let day = today(b, &cfg, js::now_ms());
    let r = if chats::is_guest_id(&session) { String::new() } else { crate::agent::recall::recall(&env, &session, &text, &mut Default::default(), &day).0 };
    Reply::ok(json!({ "on": true, "text": r, "always": crate::agent::prompt::memory(&env, &day) }))
}

// ---- the Sunday digest (digest.js) --------------------------------------------------------------------------------

const DAY: f64 = 86_400_000.0;
const NOTICED: &str = "(noticed by Bob)";

/// digest.js addDays on a YYYY-MM-DD date.
fn add_days(date: &str, n: i64) -> String {
    let base = crate::days::wall_ms(date[..4].parse().unwrap_or(1970), date[5..7].parse::<i64>().unwrap_or(1) - 1, date[8..10].parse().unwrap_or(1), 12, 0);
    js::slice(&js::iso_time(base as f64 + n as f64 * DAY), 10)
}

/// The digest's parts: what went into the week from the Monday before `sunday` to that Sunday.
pub struct Week<'a> {
    pub sunday: &'a str,
    /// (title, the day it was last touched or tidied away)
    pub chats: Vec<(String, String)>,
    pub log: Vec<String>,
    pub notes: Vec<String>,
    pub memory: &'a str,
}

/// digest.js makeDigest: (title, counts, text).
pub fn make_digest(w: &Week) -> (String, Value, String) {
    use crate::agent::jsre;
    let from = add_days(w.sunday, -6);
    let in_week = |d: &str| !d.is_empty() && d >= from.as_str() && d <= w.sunday;
    let mut seen: Vec<String> = vec![];
    let mut rows: Vec<(String, String)> = vec![];
    for (t, d) in &w.chats {
        if !t.is_empty() && t != "(empty chat)" && in_week(d) && !seen.contains(t) {
            seen.push(t.clone());
            rows.push((t.clone(), d.clone()));
        }
    }
    crate::chats::js::sort(&mut rows, &|a, b| if a.1 < b.1 { 1.0 } else if a.1 > b.1 { -1.0 } else { 0.0 });
    let reminders: Vec<String> = w
        .log
        .iter()
        .filter_map(|l| jsre::first(r"^- (\d{4}-\d{2}-\d{2})[^|]*\| reminder \| (.+)$", "", l))
        .filter(|m| m[1].as_ref().is_some_and(|(_, d)| in_week(d)))
        .map(|m| js::trim(&m[2].clone().unwrap().1).to_string())
        .collect();
    let noticed: Vec<String> = w
        .notes
        .iter()
        .filter(|t| t.contains(NOTICED) && in_week(&js::slice(t, 10)))
        .map(|t| js::trim(&jsre::replace(r"^\d{4}-\d\d-\d\d \d\d:\d\d · ", "", t, "").replacen(NOTICED, "", 1)).to_string())
        .collect();
    let learned: Vec<String> = w
        .memory
        .split('\n')
        .filter_map(|l| jsre::first(r"^\s*-\s*(.+?)\s*\((\d{4}-\d{2}-\d{2})\)", "", l))
        .filter(|m| m[2].as_ref().is_some_and(|(_, d)| in_week(d)))
        .map(|m| js::trim(&m[1].clone().unwrap().1).to_string())
        .collect();
    let list = |rows: &[String], max: usize| -> Vec<String> {
        let mut out: Vec<String> = rows.iter().take(max).map(|r| format!("- {r}")).collect();
        if rows.len() > max {
            out.push(format!("- and {} more", rows.len() - max));
        }
        out
    };
    let title = format!("Week of {from} to {}", w.sunday);
    let mut parts = vec![format!("# {title}"), String::new(), format!("## Chats ({})", rows.len())];
    let names: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    parts.extend(if names.is_empty() { vec!["- None this week.".to_string()] } else { list(&names, 12) });
    parts.push(String::new());
    parts.push(format!("## Reminders that went off ({})", reminders.len()));
    parts.extend(if reminders.is_empty() { vec!["- None.".to_string()] } else { list(&reminders, 12) });
    parts.push(String::new());
    parts.push(format!("## Things I noticed ({})", noticed.len() + learned.len()));
    if noticed.is_empty() && learned.is_empty() {
        parts.push("- Nothing new.".into());
    } else {
        parts.extend(list(&noticed, 10));
        let rem: Vec<String> = learned.iter().map(|m| format!("Remembered: {m}")).collect();
        parts.extend(list(&rem, 10));
    }
    let counts = json!({ "chats": rows.len(), "reminders": reminders.len(), "noticed": noticed.len() + learned.len() });
    (title, counts, parts.join("\n") + "\n")
}

/// Digest.build at `now`: this week (Monday to the coming Sunday) from Bob's own files, written to inn/digests.
pub fn build_digest(b: &Brain, cfg: &Value, now: f64) -> Value {
    let date = today(b, cfg, now);
    let noon = crate::days::wall_ms(date[..4].parse().unwrap_or(1970), date[5..7].parse::<i64>().unwrap_or(1) - 1, date[8..10].parse().unwrap_or(1), 12, 0);
    let dow = (noon.div_euclid(86_400_000) + 4).rem_euclid(7);
    let sun = if dow == 0 { date.clone() } else { add_days(&date, 7 - dow) };
    let mut list: Vec<(String, String)> = vec![];
    for id in chats::chat_ids(b).iter().take(400) {
        let Ok(all) = chats::whole_chat(b, id) else { continue };
        let refs: Vec<&Value> = all.iter().collect();
        let touched = chats::last_touched(b, id).unwrap_or(0.0);
        list.push((chats::chat_title(&refs), today(b, cfg, touched)));
    }
    for s in chats::summaries(b) {
        let t = if js::truthy(s.get("title")) { js::string(s.get("title")) } else { String::new() };
        list.push((t, today(b, cfg, js::number(s.get("to")).max(0.0))));
    }
    let log: Vec<String> = match get(cfg, "logbook").and_then(Value::as_str).and_then(|f| std::fs::read_to_string(f).ok()) {
        Some(t) => {
            let all: Vec<String> = t.replace("\r\n", "\n").split('\n').map(String::from).collect();
            all[all.len().saturating_sub(5000)..].to_vec()
        }
        None => vec![],
    };
    let notes: Vec<String> = std::fs::read_to_string(b.home.inn_dir.join("quick-notes.md"))
        .map(|t| t.replace("\r\n", "\n").split('\n').filter(|l| l.starts_with("- ") && l.chars().nth(2).is_some_and(|c| !js::is_js_space(c))).map(|l| l[2..].to_string()).collect())
        .unwrap_or_default();
    let memory = read_memory(&memory_file(b, cfg)).ok().flatten().unwrap_or_default();
    let (title, counts, text) = make_digest(&Week { sunday: &sun, chats: list, log, notes, memory: &memory });
    let file = b.home.inn_dir.join("digests").join(format!("digest-{sun}.md"));
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&file, &text);
    json!({ "title": title, "sunday": sun, "counts": counts, "text": text, "file": file.display().to_string() })
}

/// POST /api/digest/now: "Make this week's digest now", shown in the chat.
pub fn post_digest_now(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let d = build_digest(b, &cfg, js::now_ms());
    crate::chat_writes::broadcast(b, json!({ "type": "digest", "title": d["title"], "text": d["text"], "file": d["file"], "counts": d["counts"] }));
    Reply::ok(json!({ "ok": true, "title": d["title"], "file": d["file"], "counts": d["counts"], "on": cfg.get("weeklyDigest") == Some(&json!(true)) }))
}
