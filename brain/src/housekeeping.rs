// Bob the housekeeper (housekeeping.js), the parts the person starts by hand: forgetting a topic (POST
// /api/topics/forget and its preview), finding old things (POST /api/hk/scan, GET /api/hk) and tidying them (POST
// /api/hk/tidy). Everything thrown away goes through recycle.rs. Cut-over: Node holds the chats it opened and the
// items it found in memory.
//
// Node behaviour kept:
// - Forgetting swaps each of the topic's exchanges for "[forgotten: <name>]" and "(Forgotten, as you asked.)", in the
//   recent part and the older part of every chat the topic came from. A copy of each part as it was goes to the
//   Recycle Bin first (tidy-backups, "<name> (before forgetting YYYY-MM-DD-HH-MM).json"). The recent part is saved
//   stamped (messages without an id or time get them) and not trimmed; the older part is saved as it is (deleted when
//   empty) and its summary starts again (summary '', upto 0).
// - topics.json is saved once per chat the topic came from (dropMessages), then once more for the topic itself.
// - Mode "all" takes the memory lines tagged with the topic out of the memory file (a copy to the Recycle Bin first,
//   then a line in memory-changes.jsonl by "housekeeping") and removes the topic; mode "note" keeps the topic with its
//   note and marks it forgotten.

use crate::chat_writes::{change, drop_messages, load_topics, save_topics};
use crate::chats::{self, js as cjs, said, LOCKED};
use crate::js;
use crate::recycle;
use crate::Brain;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn now() -> f64 {
    js::now_ms()
}

fn cfg_path(cfg: &Value, k: &str) -> PathBuf {
    PathBuf::from(cfg.get(k).and_then(Value::as_str).unwrap_or(""))
}

/// topics.js normName: lower case, every run of characters outside a-z and 0-9 one space, trimmed.
pub fn norm_name(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// `normName(x)` of a value: String(x || '').
fn norm_of(v: Option<&Value>) -> String {
    if js::truthy(v) {
        norm_name(&js::string(v))
    } else {
        String::new()
    }
}

/// housekeeping.js tagOf: the topic a memory line is tagged with, as normName gives it.
fn tag_of(line: &str) -> String {
    let low = line.to_lowercase();
    let Some(i) = low.find("[topic:") else { return String::new() };
    let rest = &line[i + 7..];
    let rest = rest.trim_start_matches(|c: char| js::is_js_space(c));
    match rest.find(']') {
        Some(j) if j > 0 => norm_name(&rest[..j]),
        _ => String::new(),
    }
}

// ---- The memory file and its change log (vault.js writeText, turn-changes.js logMemoryChange) ----------------------

/// turn-changes.js memoryDiff: the lines added and removed, each counted, trimmed, empty ones left out.
pub fn memory_diff(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let lines = |t: &str| t.replace("\r\n", "\n").split('\n').map(|l| js::trim(l).to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    let (a, b) = (lines(before), lines(after));
    let mut left: Vec<(String, usize)> = Vec::new();
    for l in a {
        match left.iter_mut().find(|(x, _)| *x == l) {
            Some(e) => e.1 += 1,
            None => left.push((l, 1)),
        }
    }
    let mut added = Vec::new();
    for l in b {
        match left.iter_mut().find(|(x, n)| *x == l && *n > 0) {
            Some(e) => e.1 -= 1,
            None => added.push(l),
        }
    }
    let removed = left.into_iter().flat_map(|(l, n)| std::iter::repeat_n(l, n)).collect();
    (added, removed)
}

/// turn-changes.js memLogFile: memory-changes.jsonl beside the memory file.
fn mem_log_file(cfg: &Value) -> PathBuf {
    let mem = cfg_path(cfg, "memoryFile");
    match mem.parent().filter(|_| !mem.as_os_str().is_empty()) {
        Some(d) => d.join("memory-changes.jsonl"),
        None => cfg_path(cfg, "innDir").join("memory-changes.jsonl"),
    }
}

/// turn-changes.js logMemoryChange outside a turn: one line by `who`, kept to the last 500 lines past 1 MB.
pub fn log_memory_change(cfg: &Value, before: &str, after: &str, who: &str, at: f64) {
    let (added, removed) = memory_diff(before, after);
    if added.is_empty() && removed.is_empty() {
        return;
    }
    let entry = json!({ "at": js::iso_time(at), "by": if who.is_empty() { "Bob" } else { who }, "added": added.iter().take(20).collect::<Vec<_>>(), "removed": removed.iter().take(20).collect::<Vec<_>>() });
    let f = mem_log_file(cfg);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let line = format!("{}\n", crate::saving::compact(&entry));
    // memIo: locked with the memory file while Lock my chats and memory is on.
    let _ = crate::vault::append_text(cfg, &f, &line);
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > 1024 * 1024) {
        let Ok(Some(text)) = crate::vault::read_text(cfg, &f) else { return };
        let all: Vec<&str> = text.split('\n').filter(|l| !l.is_empty()).collect();
        let keep = &all[all.len().saturating_sub(500)..];
        let _ = crate::vault::write_text(cfg, &f, &format!("{}\n", keep.join("\n")));
    }
}

/// vault.js readText for the memory file. None when it isn't there, or is locked and no key is held.
fn read_memory(cfg: &Value) -> Option<String> {
    let f = cfg_path(cfg, "memoryFile");
    chats::read_vault_text(&f).unwrap_or_default()
}

/// vault.js writeText for the memory file: saved whole (locked while Lock my chats and memory is on), the change
/// logged. Nothing is written while the file is locked and no key is held.
fn write_memory(cfg: &Value, text: &str, who: &str) {
    let f = cfg_path(cfg, "memoryFile");
    // A locked file no key opens is left as it is.
    let Ok(before) = crate::vault::read_text(cfg, &f) else { return };
    let before = before.unwrap_or_default();
    if crate::vault::write_text(cfg, &f, text).is_err() {
        return;
    }
    log_memory_change(cfg, &before, text, who, now());
}

/// housekeeping.js backupMemory: a copy of the memory file in tidy-backups, thrown away at once.
fn backup_memory(b: &Brain, cfg: &Value) {
    let copy = cfg_path(cfg, "dataDir").join("tidy-backups").join(format!("bob-memory (before tidying {}).md", recycle::minute_stamp(now())));
    if let Some(d) = copy.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if std::fs::copy(cfg_path(cfg, "memoryFile"), &copy).is_ok() && recycle::may_recycle(&b.machine, cfg, &copy, &recycle::tidy_roots(cfg)) {
        recycle::recycle(b, cfg, &[copy], None);
    }
}

/// housekeeping.js dropExpiredMemories ("Expiring memories"): the lines whose [until: day] has passed leave the memory
/// file, a copy of the old file going to the Recycle Bin first. Bob already stopped reading them that day; this only
/// keeps the file tidy. How many went.
pub fn drop_expired_memories(b: &Brain, cfg: &Value, today: &str) -> usize {
    if !crate::agent::recall::expiry_on(cfg) {
        return 0;
    }
    let Some(text) = read_memory(cfg) else { return 0 };
    let (kept, gone) = crate::agent::recall::drop_expired(&text, today);
    if gone.is_empty() {
        return 0;
    }
    backup_memory(b, cfg);
    write_memory(cfg, &kept, "");
    let n = gone.len();
    crate::logbook::log(cfg, "housekeeping", &format!("{n} memor{} ran out and left the memory file", if n == 1 { "y" } else { "ies" }));
    n
}

// ---- Forgetting a topic ------------------------------------------------------------------------------------------

fn find_topic(b: &Brain, id: &str) -> Option<Value> {
    load_topics(b).0.into_iter().find(|t| t.get("id").and_then(Value::as_str) == Some(id))
}

fn spans(t: &Value) -> Vec<Value> {
    t.get("spans").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn ids_of(s: &Value) -> Vec<Value> {
    s.get("msgIds").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn session_of(s: &Value) -> String {
    cjs::string_or_empty(s.get("session"))
}

/// `m.id && ids.has(m.id)`.
fn picked(m: &Value, ids: &[Value]) -> bool {
    m.get("id").is_some_and(|i| js::truthy(Some(i)) && ids.contains(i))
}

/// housekeeping.js forgetPreview: what forgetting would take (GET /api/topics/forget-preview).
pub fn forget_preview(b: &Brain, id: &str, all: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    let t = find_topic(b, id).ok_or("No such topic.")?;
    let mut chats_out = Vec::new();
    let mut pics: Vec<Value> = Vec::new();
    let mut messages = 0;
    for s in spans(&t) {
        let ids = ids_of(&s);
        let msgs: Vec<Value> = chats::whole_chat(b, &session_of(&s)).map_err(|_| LOCKED.to_string())?.into_iter().filter(|m| m.get("id").is_some_and(|i| ids.contains(i))).collect();
        if msgs.is_empty() {
            continue;
        }
        messages += msgs.len();
        let sample: Vec<String> = msgs.iter().take(3).map(|m| js::slice(&js::squash_space(&said(m)), 100)).collect();
        chats_out.push(json!({ "session": s.get("session"), "count": msgs.len(), "sample": sample }));
        for m in &msgs {
            for x in m.get("media").and_then(Value::as_array).into_iter().flatten() {
                let u = x.get("url").cloned().unwrap_or(Value::Null);
                if !pics.contains(&u) {
                    pics.push(u);
                }
            }
        }
    }
    let others: Vec<Value> = load_topics(b).0.iter().filter(|x| x.get("id").and_then(Value::as_str) != Some(id)).flat_map(|x| x.get("pics").and_then(Value::as_array).cloned().unwrap_or_default()).collect();
    let mut only: Vec<Value> = Vec::new();
    for u in pics.into_iter().chain(t.get("pics").and_then(Value::as_array).cloned().unwrap_or_default()) {
        if !only.contains(&u) && !others.contains(&u) && cjs::string(Some(&u)).starts_with("/images/") {
            only.push(u);
        }
    }
    let name = norm_of(t.get("name"));
    let memory: Vec<String> = if all { read_memory(&cfg).map(|m| m.split('\n').filter(|l| tag_of(l) == name).map(String::from).collect()).unwrap_or_default() } else { vec![] };
    let mut topic = Map::new();
    for k in ["id", "name", "project", "note", "pinned"] {
        if let Some(v) = t.get(k) {
            topic.insert(k.into(), v.clone());
        }
    }
    Ok(json!({ "topic": topic, "mode": if all { "all" } else { "note" }, "chats": chats_out, "messages": messages, "pictures": only, "memory": memory, "keepsNote": !all }))
}

/// The placeholder for a forgotten message. `at` is the message's own time; with `stamped` (the recent part, which is
/// stamped before it is saved) a missing time keeps its place in the object, as JavaScript keeps `at: undefined`.
fn placeholder(role: &str, content: String, id: Option<&Value>, at: Option<&Value>, stamped: bool) -> Value {
    let mut o = Map::new();
    o.insert("role".into(), json!(role));
    o.insert("content".into(), json!(content));
    if let Some(id) = id {
        o.insert("id".into(), id.clone());
    }
    let put_at = |o: &mut Map<String, Value>| match at {
        Some(a) => {
            o.insert("at".into(), a.clone());
        }
        None if stamped => {
            o.insert("at".into(), Value::Null);
        }
        None => {}
    };
    if id.is_some() {
        put_at(&mut o);
        o.insert("forgotten".into(), json!(true));
    } else {
        o.insert("forgotten".into(), json!(true));
        put_at(&mut o);
    }
    Value::Object(o)
}

/// housekeeping.js redact's fix: the topic's exchanges swapped for placeholders. Returns the messages, whether any
/// changed, and how many of the topic's messages it met.
fn redact_part(msgs: Vec<Value>, ids: &[Value], name: &str, stamped: bool) -> (Vec<Value>, bool, usize) {
    let mut out: Vec<Value> = Vec::new();
    let (mut dropping, mut changed, mut count) = (false, false, 0);
    let last_forgotten = |out: &Vec<Value>| out.last().is_some_and(|m| js::truthy(m.get("forgotten")));
    let note = format!("[forgotten: {name}]");
    for m in msgs {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        if (role == "user" || (role == "assistant" && !js::truthy(m.get("tool_calls")))) && picked(&m, ids) {
            count += 1;
            changed = true;
            if !last_forgotten(&out) {
                out.push(placeholder("user", note.clone(), m.get("id"), m.get("at"), stamped));
            }
            dropping = role == "user";
            continue;
        }
        if role == "user" {
            dropping = false;
        }
        if dropping {
            changed = true;
            continue;
        }
        out.push(m);
    }
    // Bob's turn always follows a user turn: a short reply after each placeholder.
    let mut fin = Vec::new();
    for i in 0..out.len() {
        fin.push(out[i].clone());
        if js::truthy(out[i].get("forgotten")) && out.get(i + 1).and_then(|n| n.get("role")).and_then(Value::as_str) != Some("assistant") {
            fin.push(placeholder("assistant", "(Forgotten, as you asked.)".into(), None, out[i].get("at"), stamped));
        }
    }
    (fin, changed, count)
}

/// housekeeping.js redact: one chat's parts with the topic's exchanges forgotten. The number of messages met.
fn redact(b: &Brain, cfg: &Value, session: &str, ids: &[Value], name: &str) -> Result<usize, String> {
    let cur = chats::read_chat(b, session).map_err(|_| LOCKED.to_string())?;
    let old = chats::read_older(b, session).map_err(|_| LOCKED.to_string())?;
    let (mut cur, cur_changed, n1) = redact_part(cur, ids, name, true);
    let (old, old_changed, n2) = redact_part(old, ids, name, false);
    let sessions = crate::people::sessions_dir_of(cfg);
    let id = chats::safe_id(session);
    if cur_changed {
        recycle::backup_to_bin(b, cfg, &sessions.join(format!("{id}.json")), "before forgetting");
        crate::agent::chats::stamp(&mut cur, now() as i64, crate::agent::live::new_msg_id);
        let _ = crate::vault::save_keeping(&chats::chat_file(b, session), &crate::saving::compact(&Value::Array(cur)));
    }
    if old_changed {
        recycle::backup_to_bin(b, cfg, &sessions.join(format!("{id}.older.json")), "before forgetting");
        let f = chats::older_file(b, session);
        if old.is_empty() {
            let _ = std::fs::remove_file(&f);
        } else {
            let _ = crate::vault::save_keeping(&f, &crate::saving::compact(&Value::Array(old)));
        }
        let _ = crate::vault::save_keeping(&chats::summary_file(b, session), &crate::saving::compact(&json!({ "summary": "", "upto": 0, "updated": js::num(now().floor()) })));
    }
    drop_messages(b, session, Some(ids));
    Ok(n1 + n2)
}

/// config.js findOutput: the first of Bob's output folders that has the name, else the pictures folder.
fn find_output(m: &crate::Machine, cfg: &Value, name: &str) -> PathBuf {
    let base = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut dirs: Vec<String> = Vec::new();
    let mut all: Vec<Value> = ["painterDir", "defaultPainterDir", "saveDir"].iter().map(|k| cfg.get(*k).cloned().unwrap_or(Value::Null)).collect();
    all.extend(cfg.get("saveDirsUsed").and_then(Value::as_array).cloned().unwrap_or_default());
    for d in all {
        let d = crate::config::clean_dir(Some(&d));
        if d.is_empty() {
            continue;
        }
        let key = recycle::norm(m, Path::new(&d));
        if !dirs.iter().any(|x| recycle::norm(m, Path::new(x)) == key) {
            dirs.push(d);
        }
    }
    for d in &dirs {
        let f = Path::new(d).join(&base);
        if f.exists() {
            return f;
        }
    }
    cfg_path(cfg, "painterDir").join(base)
}

/// decodeURIComponent, keeping the text as it is when it doesn't decode (Node would throw there).
fn decode_uri(s: &str) -> Result<String, ()> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3).and_then(|x| u8::from_str_radix(x, 16).ok()).ok_or(())?;
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

/// housekeeping.js forget: what was said about a topic goes; mode "all" takes its note and memory lines too.
pub fn forget(b: &Brain, id: &str, all: bool, pictures: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    let t = find_topic(b, id).ok_or("No such topic.")?;
    let name = cjs::string(t.get("name"));
    if js::truthy(t.get("pinned")) {
        return Err(format!("\"{name}\" is pinned. Unpin it first."));
    }
    let pv = forget_preview(b, id, all)?;
    let mut n = 0;
    for s in spans(&t) {
        n += redact(b, &cfg, &session_of(&s), &ids_of(&s), &name)?;
    }
    if all {
        if let Some(text) = read_memory(&cfg) {
            let want = norm_of(t.get("name"));
            let lines: Vec<&str> = text.split('\n').collect();
            let kept: Vec<&str> = lines.iter().copied().filter(|l| tag_of(l) != want).collect();
            if kept.len() != lines.len() {
                backup_memory(b, &cfg);
                write_memory(&cfg, &kept.join("\n"), "housekeeping");
            }
        }
        let (mut topics, cursors) = load_topics(b);
        topics.retain(|x| x.get("id").and_then(Value::as_str) != Some(id));
        save_topics(b, &topics, &cursors);
    } else {
        let at = now();
        change(b, id, |x| {
            x["spans"] = json!([]);
            x["pics"] = json!([]);
            x["fade"] = Value::Null;
            let v = if js::truthy(x.get("vec")) { x["vec"].clone() } else { Value::Null };
            x["vec"] = v;
            x["forgotten"] = js::num(at.floor());
        })?;
    }
    let mut gone = 0;
    let list = pv["pictures"].as_array().cloned().unwrap_or_default();
    if pictures && !list.is_empty() {
        let mut files = Vec::new();
        for u in &list {
            let s = cjs::string(Some(u));
            let tail: String = s.chars().skip(8).collect();
            files.push(find_output(&b.machine, &cfg, &decode_uri(&tail).map_err(|_| "URI malformed".to_string())?));
        }
        gone = recycle::recycle(b, &cfg, &files, None).gone.len();
    }
    let plural = |k: usize, w: &str| format!("{k} {w}{}", if k == 1 { "" } else { "s" });
    crate::logbook::log(&cfg, "housekeeping", &format!(
        "forgot \"{name}\": {} from chats{}{}; the chats as they were are in the Recycle Bin",
        plural(n, "message"),
        if all { ", its note and memory lines" } else { " (the note stays)" },
        if gone > 0 { format!(", {}", plural(gone, "picture")) } else { String::new() }
    ));
    Ok(json!({ "messages": n, "pictures": gone, "keptNote": !all }))
}

// ---- What the housekeeper holds between calls ---------------------------------------------------------------------

/// The housekeeper's memory while this brain runs (Node's Housekeeper object): the items the last scan found (with
/// their paths, which the page never sees), and whether a round is running.
#[derive(Default)]
pub struct Keeper {
    pub items: std::sync::Mutex<Vec<Value>>,
    pub working: std::sync::atomic::AtomicBool,
    /// Stops the question being asked now (housekeeping.js pause: a new message, or Stop on the round).
    pub stop: std::sync::atomic::AtomicBool,
    /// A round started by "Tidy up now" asks: its questions show as a round in Tasks (listRound).
    pub list_round: std::sync::atomic::AtomicBool,
    /// The rounds in Tasks (housekeeping-runs.json), read on first use and held (hk_brain.rs).
    pub runs: std::sync::Mutex<Option<Vec<Value>>>,
    /// The folders listened to for changed documents ("Live document index", hk_brain.rs sync_doc_watch).
    pub watch: std::sync::Mutex<Option<crate::agent::doc_index::Watch>>,
    /// A test's stand-in for the Memory slot's embedding model; None is the real one (meaning.rs `live`).
    pub embed: std::sync::Mutex<Option<std::sync::Arc<crate::agent::meaning::Embed>>>,
}

/// hk-settings.js UNITS.
fn unit_ms(u: &str) -> Option<f64> {
    Some(match u {
        "minutes" => 60e3,
        "hours" => 3600e3,
        "days" => 864e5,
        "weeks" => 7.0 * 864e5,
        "months" => 30.0 * 864e5,
        _ => return None,
    })
}

/// hk-settings.js ageMs: n of a unit, or forever.
pub fn age_ms(a: Option<&Value>) -> f64 {
    let n = js::number(a.and_then(|a| a.get("n")));
    match a.and_then(|a| a.get("unit")).and_then(Value::as_str).and_then(unit_ms) {
        Some(u) if n > 0.0 => n * u,
        _ => f64::INFINITY,
    }
}

/// hk-settings.js hkSettings.
pub fn hk_settings(cfg: &Value) -> Value {
    crate::config::clean_housekeeping(js::or(cfg.get("housekeeping"), &json!({})))
}

/// The date part of a time (dateOf).
fn date_of(ms: f64) -> String {
    js::iso_time(ms)[..10].to_string()
}

/// housekeeping.js state: housekeeping.json as Node reads it (pins with chats and pictures first, kept, the times).
pub fn state(b: &Brain) -> Value {
    let s = chats::read_plain_json(&b.home.data_dir.join("housekeeping.json")).unwrap_or(json!({}));
    let mut pins = json!({ "chats": [], "pictures": [] });
    if let Some(p) = s.get("pins").filter(|p| js::truthy(Some(p))).and_then(Value::as_object) {
        for (k, v) in p {
            pins[k] = v.clone();
        }
    }
    let or0 = |k: &str| s.get(k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!(0));
    let kept = s.get("kept").filter(|v| js::truthy(Some(v))).cloned().unwrap_or_else(|| json!({}));
    json!({ "pins": pins, "kept": kept, "lastScan": or0("lastScan"), "lastAsk": or0("lastAsk"), "lastRun": or0("lastRun") })
}

/// housekeeping.js saveState: writeJsonAtomic, one space.
pub fn save_state(b: &Brain, s: &Value) {
    let _ = crate::saving::save_json(&b.home.data_dir.join("housekeeping.json"), s, 1);
}

fn list_has(v: &Value, x: &str) -> bool {
    v.as_array().is_some_and(|a| a.iter().any(|y| y.as_str() == Some(x)))
}

/// A folder's files (not folders, not links), in Node's order.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut names: Vec<(String, PathBuf)> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    names.sort();
    names.into_iter().map(|(_, p)| p).collect()
}

fn mtime(p: &Path) -> f64 {
    chats::mtime_ms(p).unwrap_or(0.0)
}

/// housekeeping.js sizeOf: a file's size, or everything under a folder.
fn size_of(p: &Path) -> u64 {
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

fn base_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// housekeeping.js memKey: a memory line without its dash, tags and date, as normName gives it.
pub fn mem_key(line: &str) -> String {
    use crate::agent::jsre::replace;
    let l = replace(r"^\s*-\s*", "", line, "");
    let l = replace(r"\[(?:topic|project|from|until):[^\]]*\]|\[always\]", "gi", &l, "");
    norm_name(&replace(r"\(\d{4}-\d{2}-\d{2}\)", "g", &l, ""))
}

/// housekeeping.js memoryRepeats: memory lines said again (without their dates and tags), and the text without them.
pub fn memory_repeats(text: &str) -> (usize, String) {
    let mut seen: Vec<String> = Vec::new();
    let mut n = 0;
    let mut kept = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let k = if crate::agent::jsre::test(r"^\s*-\s+", "", line) { mem_key(line) } else { String::new() };
        if !k.is_empty() && seen.contains(&k) {
            n += 1;
            continue;
        }
        if !k.is_empty() {
            seen.push(k);
        }
        kept.push(line);
    }
    (n, kept.join("\n"))
}

/// housekeeping.js oldLogLines: the logbook's lines dated before the cutoff's day.
fn old_log_lines(cfg: &Value, cutoff: f64) -> (Vec<String>, usize) {
    let Ok(text) = std::fs::read_to_string(cfg_path(cfg, "logbook")) else { return (vec![], 0) };
    let day = date_of(cutoff);
    let lines: Vec<String> = text
        .split('\n')
        .filter(|l| {
            let b = l.as_bytes();
            l.len() >= 12 && l.starts_with("- ") && b[2..12].iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() }) && l[2..12] < *day
        })
        .map(String::from)
        .collect();
    let bytes = lines.iter().map(|l| l.len() + 1).sum();
    (lines, bytes)
}

/// housekeeping.js oldFolderFiles: files in the added folders changed before the cutoff, oldest first. Hidden files
/// and folders are skipped; the walk stops at a sensible size.
fn old_folder_files(folders: &[String], cutoff: f64) -> Vec<(PathBuf, String, f64)> {
    let mut out = Vec::new();
    let mut seen = 0usize;
    fn walk(dir: &Path, depth: usize, root: &str, cutoff: f64, seen: &mut usize, out: &mut Vec<(PathBuf, String, f64)>) {
        if depth > 6 || *seen > 20000 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut list: Vec<std::fs::DirEntry> = rd.flatten().collect();
        list.sort_by_key(|e| e.file_name());
        for d in list {
            *seen += 1;
            if *seen > 20000 {
                return;
            }
            let name = d.file_name().to_string_lossy().into_owned();
            let low = name.to_lowercase();
            if name.starts_with('.') || low == "desktop.ini" || low == "thumbs.db" {
                continue;
            }
            let full = dir.join(&name);
            let Ok(t) = d.file_type() else { continue };
            if t.is_dir() {
                walk(&full, depth + 1, root, cutoff, seen, out);
            } else if t.is_file() {
                let at = mtime(&full);
                if at != 0.0 && at < cutoff {
                    out.push((full, root.to_string(), at));
                }
            }
        }
    }
    for f in folders {
        walk(Path::new(f), 0, f, cutoff, &mut seen, &mut out);
    }
    out.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(300);
    out
}

/// One item as housekeeping.js builds it: the fields in Node's order, absent ones left out.
fn item(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(fields.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.to_string(), v)).collect())
}

fn delete() -> (Value, Value) {
    (json!(["delete"]), json!("delete"))
}

/// The finished jobs in Tasks, as Node holds them (the desk's queue while the desk runs here, else queue.json as Node
/// read it at start): each one's doneAt, else its at.
fn finished_jobs(b: &Brain, cfg: &Value, at: f64) -> Vec<f64> {
    match b.agent.get() {
        Some(d) => d.finished_times(),
        None => crate::agent::live::finished_times_in(&b.home.data_dir, cfg, at as i64),
    }
    .into_iter()
    .map(|t| t as f64)
    .collect()
}

/// housekeeping.js scan: old chats, pictures and sounds, chat pictures on the shelf, voice samples, finished tasks,
/// logbook lines and update logs, topics set to fade, files in the added folders, repeated memory lines. Each kind
/// past its age limit, less what is pinned or was kept after it last changed. lastScan is saved.
pub fn scan(b: &Brain, at: f64) -> Result<Vec<Value>, String> {
    let cfg = b.cfg();
    let hk = hk_settings(&cfg);
    let mut st = state(b);
    let mut items: Vec<Value> = Vec::new();
    let kept_map = st["kept"].clone();
    let old = |kind: &str, touched: f64| at - touched > age_ms(hk.get(kind));
    let mut add = |it: Value| {
        let touched = js::number(it.get("touched"));
        let touched = if touched.is_nan() || touched == 0.0 { 0.0 } else { touched };
        let k = it["key"].as_str().unwrap_or("");
        let kept = kept_map.get(k).filter(|v| js::truthy(Some(v))).is_some_and(|v| js::number(Some(v)) > touched);
        if !kept {
            items.push(it);
        }
    };
    let (acts, def) = delete();
    for c in chats::chats(b).map_err(|_| LOCKED.to_string())? {
        let touched = js::number(c.get("lastTouched"));
        if js::truthy(c.get("pinned")) || !old("chats", touched) {
            continue;
        }
        let id = cjs::string(c.get("id"));
        add(item(vec![
            ("key", json!(format!("chat:{id}"))),
            ("kind", json!("chats")),
            ("ref", json!(id)),
            ("label", c.get("title").cloned().unwrap_or(Value::Null)),
            ("detail", json!(format!("{} messages, last talked about {}", cjs::string(c.get("messages")), date_of(touched)))),
            ("bytes", c.get("bytes").cloned().unwrap_or(Value::Null)),
            ("touched", js::num(touched)),
            ("actions", json!(["summarize", "delete"])),
            ("def", json!("summarize")),
        ]));
    }
    let pins_p = st["pins"]["pictures"].clone();
    let painter = cfg.get("defaultPainterDir").filter(|v| js::truthy(Some(v))).or(cfg.get("painterDir")).and_then(Value::as_str).unwrap_or("").to_string();
    for f in files_in(Path::new(&painter)) {
        let name = base_name(&f);
        let ext = recycle::parse_name(&f).1.to_lowercase();
        let t = mtime(&f);
        let kind = if [".png", ".jpg", ".jpeg", ".webp", ".gif", ".mp4", ".webm", ".mov"].contains(&ext.as_str()) {
            "pictures"
        } else if [".wav", ".mp3", ".ogg", ".flac", ".m4a"].contains(&ext.as_str()) {
            "sounds"
        } else {
            continue;
        };
        if list_has(&pins_p, &name) || !old(kind, t) {
            continue;
        }
        add(item(vec![
            ("key", json!(format!("file:{name}"))),
            ("kind", json!(kind)),
            ("ref", json!(name)),
            ("label", json!(name)),
            ("detail", json!(format!("made {}", date_of(t)))),
            ("bytes", json!(size_of(&f))),
            ("touched", js::num(t)),
            ("url", json!(format!("/images/{}", cjs::encode_uri_component(&name)))),
            ("actions", acts.clone()),
            ("def", def.clone()),
            ("paths", json!([js::ps(&f)])),
        ]));
    }
    // Pictures attached in chats sit on the reference shelf as "From chats"; the user's own shelf pictures stay.
    let shelf = b.home.inn_dir.join("references");
    for r in refs_list(&shelf) {
        let id = cjs::string(r.get("id"));
        if r.get("kind").and_then(Value::as_str) != Some("chat") || list_has(&pins_p, &format!("ref:{id}")) {
            continue;
        }
        let file = cjs::string(r.get("file"));
        let f = shelf.join(&file);
        let t = mtime(&f);
        if !old("pictures", t) {
            continue;
        }
        add(item(vec![
            ("key", json!(format!("ref:{id}"))),
            ("kind", json!("pictures")),
            ("ref", json!(format!("ref:{id}"))),
            ("label", r.get("name").cloned().unwrap_or(Value::Null)),
            ("detail", json!(format!("attached in a chat, {}", date_of(t)))),
            ("bytes", json!(size_of(&f))),
            ("touched", js::num(t)),
            ("url", json!(format!("/refs/{}", cjs::encode_uri_component(&file)))),
            ("actions", acts.clone()),
            ("def", def.clone()),
            ("refId", r.get("id").cloned().unwrap_or(Value::Null)),
        ]));
    }
    let vs = b.home.data_dir.join("voice-samples");
    if vs.exists() && old("sounds", mtime(&vs)) {
        add(item(vec![
            ("key", json!("voice-samples")),
            ("kind", json!("sounds")),
            ("label", json!("Voice samples made on this replicant matrix")),
            ("detail", json!("made again the next time you press \u{25b6} Hear a sample")),
            ("bytes", json!(size_of(&vs))),
            ("touched", js::num(mtime(&vs))),
            ("actions", acts.clone()),
            ("def", def.clone()),
            ("paths", json!([js::ps(&vs)])),
        ]));
    }
    let done: Vec<f64> = finished_jobs(b, &cfg, at).into_iter().filter(|t| old("tasks", *t)).collect();
    if !done.is_empty() {
        let n = done.len();
        add(item(vec![
            ("key", json!("tasks")),
            ("kind", json!("tasks")),
            ("label", json!(format!("{n} finished task{}", if n == 1 { "" } else { "s" }))),
            ("detail", json!("from the Tasks list (the chats keep what was said)")),
            ("bytes", json!(0)),
            ("touched", js::num(done.iter().copied().fold(f64::NEG_INFINITY, f64::max))),
            ("actions", acts.clone()),
            ("def", def.clone()),
        ]));
    }
    let cutoff = at - age_ms(hk.get("logs"));
    let (lines, bytes) = old_log_lines(&cfg, cutoff);
    if !lines.is_empty() {
        let n = lines.len();
        add(item(vec![
            ("key", json!("logbook")),
            ("kind", json!("logs")),
            ("label", json!(format!("{n} old logbook line{}", if n == 1 { "" } else { "s" }))),
            ("detail", json!(format!("older than {}; recent lines stay", date_of(cutoff)))),
            ("bytes", json!(bytes)),
            ("touched", json!(0)),
            ("actions", acts.clone()),
            ("def", def.clone()),
        ]));
    }
    for f in files_in(&b.home.data_dir) {
        let name = base_name(&f);
        let low = name.to_lowercase();
        if !(low.starts_with("update") && (low.ends_with(".txt") || low.ends_with(".log"))) || !old("logs", mtime(&f)) {
            continue;
        }
        add(item(vec![
            ("key", json!(format!("file:{name}"))),
            ("kind", json!("logs")),
            ("label", json!(name)),
            ("detail", json!(format!("update log from {}", date_of(mtime(&f))))),
            ("bytes", json!(size_of(&f))),
            ("touched", js::num(mtime(&f))),
            ("actions", acts.clone()),
            ("def", def.clone()),
            ("paths", json!([js::ps(&f)])),
        ]));
    }
    for t in load_topics(b).0 {
        let seen = if js::truthy(t.get("lastSeen")) { js::number(t.get("lastSeen")) } else { 0.0 };
        if js::truthy(t.get("pinned")) || !js::truthy(t.get("fade")) || at - seen <= age_ms(t.get("fade")) {
            continue;
        }
        let project = if js::truthy(t.get("project")) { format!("{} > ", cjs::string(t.get("project"))) } else { String::new() };
        add(item(vec![
            ("key", json!(format!("topic:{}", cjs::string(t.get("id"))))),
            ("kind", json!("topics")),
            ("ref", t.get("id").cloned().unwrap_or(Value::Null)),
            ("label", json!(format!("{project}{}", cjs::string(t.get("name"))))),
            ("detail", json!(format!("you asked Bob to forget it after {} {} unused; the note stays", cjs::string(t["fade"].get("n")), cjs::string(t["fade"].get("unit"))))),
            ("bytes", json!(0)),
            ("touched", js::num(seen)),
            ("actions", json!(["forget"])),
            ("def", json!("forget")),
        ]));
    }
    let folders: Vec<String> = hk["extraFolders"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    if !folders.is_empty() {
        for (file, root, touched) in old_folder_files(&folders, at - age_ms(hk.get("folders"))) {
            let rel = file.strip_prefix(&root).map(|r| b.machine.path_text(r)).unwrap_or_default();
            add(item(vec![
                ("key", json!(format!("folder:{}", js::ps(&file)))),
                ("kind", json!("folders")),
                ("label", json!(if rel.is_empty() { base_name(&file) } else { rel })),
                ("detail", json!(format!("in {root}, last changed {}", date_of(touched)))),
                ("bytes", json!(size_of(&file))),
                ("touched", js::num(touched)),
                ("actions", acts.clone()),
                ("def", def.clone()),
                ("paths", json!([js::ps(&file)])),
            ]));
        }
    }
    // Spare copies: always asked about, never tidied by himself.
    if let Some(text) = read_memory(&cfg) {
        let (repeats, _) = memory_repeats(&text);
        if repeats > 0 {
            add(item(vec![
                ("key", json!("memory-repeats")),
                ("kind", json!("spare")),
                ("label", json!(format!("{repeats} repeated line{} in Bob's memory file", if repeats == 1 { "" } else { "s" }))),
                ("detail", json!("the first copy of each stays")),
                ("bytes", json!(0)),
                ("touched", js::num(mtime(&cfg_path(&cfg, "memoryFile")))),
                ("actions", acts.clone()),
                ("def", def.clone()),
            ]));
        }
    }
    *b.keeper.items.lock().unwrap() = items.clone();
    st["lastScan"] = js::num(at.floor());
    save_state(b, &st);
    Ok(items)
}

/// publicItems: the items without their paths.
pub fn public_items(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|i| {
            let mut i = i.clone();
            if let Some(o) = i.as_object_mut() {
                o.shift_remove("paths");
            }
            i
        })
        .collect()
}

/// RefShelf.list: refs.json, or nothing.
fn refs_list(shelf: &Path) -> Vec<Value> {
    chats::read_plain_json(&shelf.join("refs.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// RefShelf.find: by id, then by name, then a name holding the words (all in lower case).
fn refs_find(shelf: &Path, q: &str) -> Option<Value> {
    let q = js::trim(q).to_lowercase();
    if q.is_empty() {
        return None;
    }
    let list = refs_list(shelf);
    let name = |r: &Value| cjs::string_or_empty(r.get("name")).to_lowercase();
    list.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(q.as_str())).or_else(|| list.iter().find(|r| name(r) == q)).or_else(|| list.iter().find(|r| name(r).contains(&q))).cloned()
}

fn paths_of(it: &Value) -> Vec<PathBuf> {
    it.get("paths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect()
}

/// housekeeping.js leaveSummary: before a chat goes, its topics are sorted and one paragraph is left in
/// chat-summaries.json (only its title and dates when no brain answers).
fn leave_summary(b: &Brain, cfg: &Value, id: &str) -> Result<String, String> {
    let all: Vec<Value> = chats::whole_chat(b, id).map_err(|_| LOCKED.to_string())?.into_iter().filter(chats::is_spoken).collect();
    let summary = crate::hk_brain::summary_before_tidy(b, cfg, id, &all).unwrap_or_default();
    let mut list = chats::summaries(b);
    let title = if all.is_empty() { id.to_string() } else { title_of(&all) };
    let at = |m: Option<&Value>| m.and_then(|m| m.get("at")).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!(0));
    let text = if summary.is_empty() { "(Bob had no brain loaded when this chat was tidied, so only its title and dates were kept.)".to_string() } else { summary.clone() };
    list.insert(0, json!({ "id": id, "title": title, "summary": text, "from": at(all.first()), "to": at(all.last()), "removed": js::num(js::now_ms().floor()) }));
    list.truncate(2000);
    let _ = crate::saving::save_json(&crate::people::own_dir(&b.home.data_dir).join("chat-summaries.json"), &Value::Array(list), 0);
    Ok(summary)
}

/// housekeeping.js chatTitleOf: the first user message's words, spaces squashed, 70 characters.
pub(crate) fn title_of(msgs: &[Value]) -> String {
    match msgs.iter().find(|m| m.get("role").and_then(Value::as_str) == Some("user")) {
        Some(u) => cjs::cut(&cjs::squash(&said(u)), 70),
        None => "(empty chat)".into(),
    }
}

/// housekeeping.js doItem: one item tidied. Its line for the logbook.
fn do_item(b: &Brain, cfg: &Value, it: &Value, action: &str) -> Result<String, String> {
    let kind = it.get("kind").and_then(Value::as_str).unwrap_or("");
    let key = it.get("key").and_then(Value::as_str).unwrap_or("");
    let label = cjs::string(it.get("label"));
    if kind == "chats" {
        let id = cjs::string(it.get("ref"));
        if list_has(&state(b)["pins"]["chats"], &id) {
            return Err("pinned".into());
        }
        let left = if action == "summarize" { leave_summary(b, cfg, &id)? } else { String::new() };
        let r = recycle::recycle(b, cfg, &chats::chat_files(b, &id), None);
        if !r.refused.is_empty() {
            return Err("a file could not go to the Recycle Bin".into());
        }
        drop_messages(b, &id, None);
        return Ok(format!("chat \"{label}\" to the Recycle Bin{}", if left.is_empty() { "" } else { " (its summary stays)" }));
    }
    if js::truthy(it.get("refId")) {
        let shelf = b.home.inn_dir.join("references");
        if let Some(r) = refs_find(&shelf, &cjs::string(it.get("refId"))) {
            recycle::recycle(b, cfg, &[shelf.join(cjs::string(r.get("file")))], None);
            // RefShelf.remove: the file (gone already) and its line.
            let mut list = refs_list(&shelf);
            if let Some(i) = list.iter().position(|x| x.get("id") == r.get("id")) {
                let _ = std::fs::remove_file(shelf.join(cjs::string(list[i].get("file"))));
                list.remove(i);
                let _ = crate::saving::save_json(&shelf.join("refs.json"), &Value::Array(list), 2);
            }
        }
        return Ok(format!("picture \"{label}\" to the Recycle Bin"));
    }
    if js::truthy(it.get("paths")) {
        let r = recycle::recycle(b, cfg, &paths_of(it), None);
        if !r.refused.is_empty() {
            return Err("not in a folder Bob may tidy".into());
        }
        return Ok(format!("{label} ({} KB) to the Recycle Bin", js::num_text(js::round(js::number(it.get("bytes")) / 1024.0))));
    }
    let hk = hk_settings(cfg);
    let at = js::now_ms();
    match key {
        "tasks" => {
            let age = age_ms(hk.get("tasks"));
            let gone = match b.agent.get() {
                Some(d) => d.drop_finished(&|t| at - t as f64 > age),
                None => crate::agent::live::drop_finished_in(&b.home.data_dir, cfg, at as i64, &|t| at - t as f64 > age),
            };
            Ok(format!("{gone} finished tasks from the list"))
        }
        "logbook" => {
            let cutoff = at - age_ms(hk.get("logs"));
            let (lines, _) = old_log_lines(cfg, cutoff);
            if lines.is_empty() {
                return Ok("nothing (already tidy)".into());
            }
            let old = cfg_path(cfg, "dataDir").join(format!("logbook-before-{}.md", date_of(cutoff)));
            let _ = std::fs::write(&old, format!("{}\n", lines.join("\n")));
            recycle::recycle(b, cfg, std::slice::from_ref(&old), None);
            let book = cfg_path(cfg, "logbook");
            let text = std::fs::read_to_string(&book).unwrap_or_default();
            let left: Vec<&str> = text.split('\n').filter(|l| !lines.iter().any(|x| x == l)).collect();
            let _ = std::fs::write(&book, left.join("\n"));
            Ok(format!("{} old logbook lines (to the Recycle Bin as {})", lines.len(), base_name(&old)))
        }
        "memory-repeats" => {
            let text = read_memory(cfg).ok_or_else(|| format!("ENOENT: no such file or directory, open '{}'", cfg_path(cfg, "memoryFile").display()))?;
            let (repeats, tidy) = memory_repeats(&text);
            backup_memory(b, cfg);
            write_memory(cfg, &tidy, "housekeeping");
            Ok(format!("{repeats} repeated memory lines (the old memory file is in the Recycle Bin)"))
        }
        _ if kind == "topics" => {
            forget(b, &cjs::string(it.get("ref")), false, false)?;
            Ok(format!("the chat parts of \"{label}\" (its note stays)"))
        }
        _ => Err("unknown item".into()),
    }
}

/// housekeeping.js tidy: each choice done (its action, another of the item's, or keep), the done ones out of the
/// held items, keep answers older than a year forgotten, housekeeping.json saved.
/// `auto`: the housekeeper does it by itself (only kinds the user set to automatic).
pub fn tidy(b: &Brain, choices: &[Value], auto: bool) -> Result<Vec<Value>, String> {
    let cfg = b.cfg();
    let by_key: Vec<Value> = b.keeper.items.lock().unwrap().clone();
    let find = |k: &str| by_key.iter().rev().find(|i| i.get("key").and_then(Value::as_str) == Some(k)).cloned();
    let mut st = state(b);
    let mut out = Vec::new();
    for c in choices {
        if c.is_null() {
            return Err("Cannot read properties of null (reading 'key')".into());
        }
        let Some(it) = find(&cjs::string(c.get("key"))) else { continue };
        let key = it["key"].clone();
        let actions = it.get("actions").and_then(Value::as_array).cloned().unwrap_or_default();
        let want = c.get("action").cloned().unwrap_or(Value::Null);
        let action = if want == json!("keep") {
            "keep".to_string()
        } else if actions.contains(&want) {
            cjs::string(Some(&want))
        } else {
            cjs::string(it.get("def"))
        };
        if action == "keep" {
            // Node's `continue` here also skips taking the item out of the held list: it stays until the next scan.
            st["kept"][key.as_str().unwrap_or("")] = js::num(js::now_ms().floor());
            out.push(json!({ "key": key, "done": "kept" }));
            continue;
        }
        match do_item(b, &cfg, &it, &action) {
            Ok(what) => {
                crate::logbook::log(&cfg, "housekeeping", &format!("{}: {what}", if auto { "tidied by itself" } else { "tidied" }));
                out.push(json!({ "key": key, "done": action, "what": what }))
            }
            Err(e) => {
                crate::logbook::log(&cfg, "housekeeping", &format!("couldn't tidy {}: {e}", cjs::string(it.get("label"))));
                out.push(json!({ "key": key, "error": e }))
            }
        }
        b.keeper.items.lock().unwrap().retain(|x| x.get("key") != Some(&key));
    }
    let at = js::now_ms();
    if let Some(k) = st["kept"].as_object_mut() {
        k.retain(|_, v| (at - js::number(Some(v))).partial_cmp(&(365.0 * 864e5)) != Some(std::cmp::Ordering::Greater));
    }
    let mut now_st = state(b);
    now_st["kept"] = st["kept"].clone();
    save_state(b, &now_st);
    Ok(out)
}

fn hk_reply(r: Result<Value, String>) -> crate::Reply {
    match r {
        Ok(v) => crate::Reply::ok(v),
        Err(e) => crate::Reply::err(409, &e),
    }
}

/// POST /api/hk/scan: find old things now.
pub fn post_scan(b: &Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Tidying and topics can only be changed on this replicant matrix itself.");
    }
    hk_reply(scan(b, js::now_ms()).map(|items| json!({ "items": public_items(&items) })))
}

/// POST /api/hk/tidy { choices: [{ key, action }] }: scans first when nothing is held.
pub fn post_tidy(b: &Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Tidying and topics can only be changed on this replicant matrix itself.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let r = (|| {
        if b.keeper.items.lock().unwrap().is_empty() {
            scan(b, js::now_ms())?;
        }
        let choices: Vec<Value> = js::concat_list(body.get("choices").filter(|v| js::truthy(Some(v)))).into_iter().take(2000).collect();
        let results = tidy(b, &choices, false)?;
        Ok(json!({ "results": results, "items": public_items(&b.keeper.items.lock().unwrap()) }))
    })();
    hk_reply(r)
}

/// GET /api/hk: the housekeeping settings, kinds and units, the held items, the last run and scan, and whether a round
/// is running.
pub fn get_hk(b: &Brain, _c: &crate::Call) -> crate::Reply {
    let cfg = b.cfg();
    let st = state(b);
    let units: Vec<&str> = vec!["minutes", "hours", "days", "weeks", "months"];
    crate::Reply::ok(json!({
        "settings": hk_settings(&cfg),
        "kinds": crate::config::tables()["housekeeping"],
        "units": units,
        "items": public_items(&b.keeper.items.lock().unwrap()),
        "lastRun": st["lastRun"],
        "lastScan": st["lastScan"],
        "working": b.keeper.working.load(std::sync::atomic::Ordering::SeqCst),
    }))
}

/// GET /api/topics/forget-preview?id=&mode=: what forgetting would take; a topic that isn't there is 404.
pub fn get_forget_preview(b: &Brain, c: &crate::Call) -> crate::Reply {
    match forget_preview(b, c.q("id").unwrap_or(""), c.q("mode") == Some("all")) {
        Ok(v) => crate::Reply::ok(v),
        Err(e) => crate::Reply::err(404, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_tags_compare_as_topics_js_does() {
        assert_eq!(norm_name("  Starfall -- Map! "), "starfall map");
        assert_eq!(norm_name("Café"), "caf");
        assert_eq!(tag_of("- Six rooms (2025-01-01) [Topic:  Starfall map ]"), "starfall map");
        assert_eq!(tag_of("- no tag"), "");
    }

    #[test]
    fn memory_diffs_count_repeats() {
        let (a, r) = memory_diff("- a\n- b\n- b\n", "- b\r\n- c\n");
        assert_eq!(a, vec!["- c"]);
        assert_eq!(r, vec!["- a", "- b"]);
    }

    /// The logbook and Tasks items: their dates are relative to now, so they are tested here instead of in a recorded
    /// parity home.
    #[test]
    fn old_logbook_lines_and_finished_tasks_are_tidied() {
        let dir = std::env::temp_dir().join(format!("ls-hk-tidy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inn/bob")).unwrap();
        let cfg_file = dir.join("config.json");
        std::fs::write(&cfg_file, "{}").unwrap();
        let home = crate::Home::new(cfg_file, Some(dir.clone()), &json!({}));
        let b = Brain::with_machine(home, crate::Machine { home_dir: dir.clone(), ..crate::Machine::test() });
        let cfg = b.cfg();
        let book = cfg_path(&cfg, "logbook");
        std::fs::write(&book, "# Bob's logbook\n\n- 2020-01-02, 10:00 | chat | old line\n- 2020-01-03, 11:00 | tools | another\n- 2999-01-01, 09:00 | chat | new line\n").unwrap();
        let now = js::now_ms();
        let old = 1577836800000_i64;
        std::fs::write(
            b.home.data_dir.join("queue.json"),
            json!([
                { "id": "j1", "sessionId": "main", "text": "old", "state": "done", "at": old, "doneAt": old },
                { "id": "j2", "sessionId": "main", "text": "failed long ago", "state": "failed", "at": old },
                { "id": "j3", "sessionId": "main", "text": "just now", "state": "done", "at": now as i64, "doneAt": now as i64 },
            ])
            .to_string(),
        )
        .unwrap();
        let items = scan(&b, now).unwrap();
        let find = |k: &str| items.iter().find(|i| i["key"] == k).cloned().unwrap_or_else(|| panic!("no {k} item in {items:?}"));
        assert_eq!(find("tasks")["label"], "2 finished tasks");
        let log = find("logbook");
        assert_eq!(do_item(&b, &cfg, &log, "delete").unwrap(), format!("2 old logbook lines (to the Recycle Bin as logbook-before-{}.md)", date_of(now - age_ms(hk_settings(&cfg).get("logs")))));
        assert_eq!(std::fs::read_to_string(&book).unwrap(), "# Bob's logbook\n\n- 2999-01-01, 09:00 | chat | new line\n");
        assert_eq!(do_item(&b, &cfg, &log, "delete").unwrap(), "nothing (already tidy)");
        assert_eq!(do_item(&b, &cfg, &find("tasks"), "delete").unwrap(), "2 finished tasks from the list");
        let left: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(b.home.data_dir.join("queue.json")).unwrap()).unwrap();
        assert_eq!(left.iter().map(|j| j["id"].as_str().unwrap()).collect::<Vec<_>>(), vec!["j3"]);
        // The old lines went to Bob's own trash (a test never reaches a real Recycle Bin).
        let trash = cfg_path(&cfg, "dataDir").join("trash");
        let day = std::fs::read_dir(&trash).unwrap().next().unwrap().unwrap().path();
        assert!(std::fs::read_dir(day).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with("logbook-before-")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_exchange_becomes_a_placeholder_and_a_short_reply() {
        let msgs = vec![
            json!({ "role": "user", "content": "q", "id": "u1", "at": 5 }),
            json!({ "role": "assistant", "content": "", "tool_calls": [{}] }),
            json!({ "role": "tool", "content": "r" }),
            json!({ "role": "assistant", "content": "a", "id": "a1", "at": 6 }),
            json!({ "role": "user", "content": "kept", "id": "u2", "at": 7 }),
            json!({ "role": "assistant", "content": "only Bob", "id": "a2" }),
        ];
        let (out, changed, n) = redact_part(msgs, &[json!("u1"), json!("a1"), json!("a2")], "Map", false);
        assert!(changed);
        assert_eq!(n, 3);
        assert_eq!(out[0], json!({ "role": "user", "content": "[forgotten: Map]", "id": "u1", "at": 5, "forgotten": true }));
        assert_eq!(out[1], json!({ "role": "assistant", "content": "(Forgotten, as you asked.)", "forgotten": true, "at": 5 }));
        assert_eq!(out[2]["id"], "u2");
        assert_eq!(serde_json::to_string(&out[3]).unwrap(), r#"{"role":"user","content":"[forgotten: Map]","id":"a2","forgotten":true}"#);
        assert_eq!(out.len(), 5);
    }
}
