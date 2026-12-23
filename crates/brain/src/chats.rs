// The "chats" group: Bob's saved chats as lists, read straight from their files (src/chats.js, housekeeping.js
// chats and summaries, topics.js list, search.js, tidy-routes.js and the GET of /api/pins in harness-routes.js).
//
//   GET /api/chats            { chats: every saved chat, newest first, pinned on top; tidied: chats tidied away }
//   GET /api/topics           Topics, without their meaning vectors
//   GET /api/topics/messages  the chat moments one topic came from (?id=)
//   GET /api/search           one search box over chats, summaries, topics, pictures and notes (?q=)
//   GET /api/pins             this chat's pinned messages (?session=)
//
// Each chat lives in inn/bob/sessions: <id>.json (the recent part), <id>.older.json (everything older, word for word),
// <id>.summary.json and <id>.pins.json. Node writes a chat file when a turn ends (see history.rs for what that means
// while Node runs); everything here reads the files fresh on every call, as Node's own code for these routes does.

pub mod js;

use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// "Lock my chats and memory" (src/vault.js, vault.rs): a locked file opens with the key held after the passcode is
/// typed, and reads as Node's does with none (Locked) until then.
pub const LOCKED: &str = "Bob is locked: type the passcode to open your chats and memory.";

/// A chat file could not be opened: it is locked and Lightsmith holds no key (Node's VaultLocked).
#[derive(Debug)]
pub struct Locked;

pub fn session_dir(b: &Brain) -> PathBuf {
    crate::people::sessions_dir(&b.home.data_dir)
}

/// chats.js safeId: letters, digits and dashes, at most 80.
pub fn safe_id(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(80).collect()
}

pub(crate) fn chat_file(b: &Brain, id: &str) -> PathBuf {
    session_dir(b).join(format!("{}.json", safe_id(id)))
}
pub(crate) fn older_file(b: &Brain, id: &str) -> PathBuf {
    session_dir(b).join(format!("{}.older.json", safe_id(id)))
}
pub(crate) fn summary_file(b: &Brain, id: &str) -> PathBuf {
    session_dir(b).join(format!("{}.summary.json", safe_id(id)))
}
pub(crate) fn pins_file(b: &Brain, id: &str) -> PathBuf {
    session_dir(b).join(format!("{}.pins.json", safe_id(id)))
}

/// A file's words through the vault (vault.js readText): plain as it is, a locked one is `Locked`. No byte-order mark
/// is dropped, as Node drops none there. None when the file can't be read.
pub fn read_vault_text(p: &Path) -> Result<Option<String>, Locked> {
    let Ok(buf) = std::fs::read(p) else { return Ok(None) };
    // Opened with the passcode lock's key once it is held (vault.rs); Locked while none is.
    crate::vault::unseal_any(&buf).map(Some).map_err(|_| Locked)
}

/// vault.js readJson: missing or unreadable is None (the caller's default), a locked file is `Locked`.
pub fn read_vault_json(p: &Path) -> Result<Option<Value>, Locked> {
    Ok(read_vault_text(p)?.and_then(|t| serde_json::from_str(&t).ok()))
}

/// JSON.parse(fs.readFileSync(f, 'utf8')): no byte-order mark dropped (a file starting with one doesn't parse).
pub fn read_plain_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&read_vault_text(p).ok()??).ok()
}

/// The same with a leading byte-order mark dropped first (the files Node reads with .replace(/^﻿/, '')).
pub fn read_json_bom(p: &Path) -> Option<Value> {
    let t = read_vault_text(p).ok()??;
    serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()
}

/// A chat's pins file, through the vault (Lock my chats and memory covers every file of a chat). Empty when it isn't
/// there or no key held opens it.
pub(crate) fn read_pins(p: &Path) -> Vec<Value> {
    let text = read_vault_text(p).ok().flatten().unwrap_or_default();
    list_of(serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
}

pub(crate) fn list_of(v: Option<Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a,
        _ => vec![],
    }
}

pub fn read_chat(b: &Brain, id: &str) -> Result<Vec<Value>, Locked> {
    Ok(list_of(read_vault_json(&chat_file(b, id))?))
}
pub fn read_older(b: &Brain, id: &str) -> Result<Vec<Value>, Locked> {
    Ok(list_of(read_vault_json(&older_file(b, id))?))
}
pub fn read_summary(b: &Brain, id: &str) -> Result<Value, Locked> {
    Ok(read_vault_json(&summary_file(b, id))?.unwrap_or(Value::Null))
}
/// Every message of a chat, oldest first.
pub fn whole_chat(b: &Brain, id: &str) -> Result<Vec<Value>, Locked> {
    let mut all = read_older(b, id)?;
    all.extend(read_chat(b, id)?);
    Ok(all)
}

fn get<'a>(m: &'a Value, k: &str) -> Option<&'a Value> {
    m.as_object().and_then(|o| o.get(k))
}
fn role(m: &Value) -> &str {
    get(m, "role").and_then(Value::as_str).unwrap_or("")
}

/// What the user and Bob said: no tool calls, no tool results, nothing empty.
pub fn is_spoken(m: &Value) -> bool {
    let r = role(m);
    let text = match get(m, "text") {
        Some(t) if !t.is_null() => Some(t),
        _ => get(m, "content"),
    };
    (r == "user" || r == "assistant") && !js::truthy(get(m, "tool_calls")) && js::truthy(text)
}

pub fn spoken(msgs: &[Value]) -> Vec<&Value> {
    msgs.iter().filter(|m| is_spoken(m)).collect()
}

/// chats.js said: your own words (text) when kept apart, else the message.
pub fn said(m: &Value) -> String {
    match get(m, "text") {
        Some(t) if role(m) == "user" && !t.is_null() => js::string(Some(t)),
        _ => js::string_or_empty(get(m, "content")),
    }
}

/// chats.js chatTitle: the title a brought-in chat had, else your first words, else "(empty chat)".
pub fn chat_title(msgs: &[&Value]) -> String {
    if let Some(m) = msgs.iter().find(|m| js::truthy(Some(m)) && js::truthy(get(m, "chatTitle"))) {
        return js::cut(&js::string(get(m, "chatTitle")), 70);
    }
    match msgs.iter().find(|m| is_spoken(m) && role(m) == "user") {
        Some(first) => js::cut(js::trim(&js::squash(&said(first))), 70),
        None => "(empty chat)".into(),
    }
}

/// housekeeping.js chatTitleOf: your first words only (no kept title, not trimmed).
fn chat_title_of(msgs: &[&Value]) -> String {
    match msgs.iter().find(|m| role(m) == "user") {
        Some(u) => js::cut(&js::squash(&said(u)), 70),
        None => "(empty chat)".into(),
    }
}

/// chats.js chatIds: every <id>.json in the chats folder, in Node's order (libuv sorts names bytewise).
pub fn chat_ids(b: &Brain) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(session_dir(b)) else { return vec![] };
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|f| {
            let id = f.strip_suffix(".json")?;
            (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then(|| id.to_string())
        })
        .collect()
}

/// fs.statSync(f).mtimeMs, worked out as Node does (seconds * 1e3 + nanoseconds / 1e6).
pub fn mtime_ms(p: &Path) -> Option<f64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    let (sec, nsec) = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as f64, f64::from(d.subsec_nanos())),
        Err(e) => {
            let d = e.duration();
            let (s, n) = (d.as_secs() as f64, f64::from(d.subsec_nanos()));
            if n == 0.0 {
                (-s, 0.0)
            } else {
                (-s - 1.0, 1e9 - n)
            }
        }
    };
    Some(sec * 1e3 + nsec / 1e6)
}

/// chats.js lastTouched: the newest message time in the recent part, else when its file was last written.
pub(crate) fn last_touched(b: &Brain, id: &str) -> Result<f64, Locked> {
    let msgs = read_chat(b, id)?;
    // Math.max(0, ...msgs.map((m) => m.at || 0)): one time that isn't a number makes it NaN, which falls through.
    let mut at = 0f64;
    for m in &msgs {
        let n = js::number_or_zero(get(m, "at"));
        at = if n.is_nan() || at.is_nan() { f64::NAN } else { at.max(n) };
    }
    if js::truthy(Some(&js::num_value(at))) {
        return Ok(at);
    }
    Ok(mtime_ms(&chat_file(b, id)).unwrap_or(0.0))
}

/// The chat's files that exist, as chats.js chatFiles lists them.
pub(crate) fn chat_files(b: &Brain, id: &str) -> Vec<PathBuf> {
    [chat_file(b, id), older_file(b, id), summary_file(b, id), pins_file(b, id)].into_iter().filter(|f| f.exists()).collect()
}

/// `list.includes(id)`: an array holds it, or a string contains it.
fn includes(list: &Value, id: &str) -> bool {
    match list {
        Value::Array(a) => a.iter().any(|x| x.as_str() == Some(id)),
        Value::String(s) => s.contains(id),
        _ => false,
    }
}

/// chats.js chatInfo.
fn chat_info(b: &Brain, id: &str, pins: &Value) -> Result<Value, Locked> {
    let all = whole_chat(b, id)?;
    let refs: Vec<&Value> = all.iter().collect();
    let bytes: u64 = chat_files(b, id).iter().map(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0)).sum();
    let sum = read_summary(b, id)?;
    let from = all.iter().find(|m| js::truthy(Some(m)) && js::truthy(get(m, "from"))).and_then(|m| get(m, "from")).cloned();
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("title".into(), json!(chat_title(&refs)));
    if let Some(f) = from {
        o.insert("from".into(), f);
    }
    o.insert("messages".into(), json!(spoken(&all).len()));
    o.insert("lastTouched".into(), js::num_value(last_touched(b, id)?));
    o.insert("bytes".into(), json!(bytes));
    o.insert("summary".into(), js::or(get(&sum, "summary"), None).cloned().unwrap_or(json!("")));
    o.insert("pinned".into(), json!(includes(pins, id)));
    Ok(Value::Object(o))
}

/// Housekeeper.state().pins.chats, from inn/bob/housekeeping.json.
fn pinned_chats(b: &Brain) -> Value {
    let s = read_plain_json(&b.home.data_dir.join("housekeeping.json")).unwrap_or(json!({}));
    let pins = get(&s, "pins").filter(|p| js::truthy(Some(p)));
    pins.and_then(|p| get(p, "chats")).cloned().unwrap_or(json!([]))
}

/// Housekeeper.chats(): every chat, pinned first, then the most recently touched.
pub fn chats(b: &Brain) -> Result<Vec<Value>, Locked> {
    let pins = pinned_chats(b);
    let mut list = chat_ids(b).iter().map(|id| chat_info(b, id, &pins)).collect::<Result<Vec<_>, _>>()?;
    js::sort(&mut list, &|a, b| {
        let p = |x: &Value| js::number(get(x, "pinned"));
        js::then(p(b) - p(a), || js::number(get(b, "lastTouched")) - js::number(get(a, "lastTouched")))
    });
    Ok(list)
}

/// Housekeeper.summaries(): chats tidied away, newest first (inn/bob/chat-summaries.json).
pub fn summaries(b: &Brain) -> Vec<Value> {
    list_of(read_plain_json(&crate::people::own_dir(&b.home.data_dir).join("chat-summaries.json")))
}

/// Topics.load().topics (inn/bob/topics.json).
fn load_topics(b: &Brain) -> Vec<Value> {
    let d = read_plain_json(&crate::people::own_dir(&b.home.data_dir).join("topics.json"));
    list_of(d.and_then(|d| get(&d, "topics").cloned()))
}

/// Node's answer when its code throws: 500 with the message.
fn thrown(msg: &str) -> Reply {
    Reply::err(500, msg)
}

/// Topics.list(): no vectors, a count of messages, pinned first, then the most recently seen.
pub fn topics_list(b: &Brain) -> Result<Vec<Value>, Reply> {
    let mut out = Vec::new();
    for t in load_topics(b) {
        let mut o = match t {
            Value::Object(o) => o,
            Value::Null => return Err(thrown("Cannot destructure 'undefined' as it is undefined.")),
            _ => Map::new(),
        };
        let mut n = 0f64;
        if let Some(spans) = o.get("spans").filter(|s| js::truthy(Some(s))) {
            for s in spans.as_array().map(Vec::as_slice).unwrap_or(&[]) {
                match get(s, "msgIds") {
                    Some(Value::Array(a)) => n += a.len() as f64,
                    Some(Value::String(x)) => n += js::len(x) as f64,
                    None | Some(Value::Null) => return Err(thrown("Cannot read properties of undefined (reading 'length')")),
                    _ => n = f64::NAN,
                }
            }
        }
        o.shift_remove("vec");
        o.insert("messages".into(), js::num_value(n));
        out.push(Value::Object(o));
    }
    js::sort(&mut out, &|a, b| {
        let p = |x: &Value| js::number(get(x, "pinned"));
        js::then(p(b) - p(a), || js::number_or_zero(get(b, "lastSeen")) - js::number_or_zero(get(a, "lastSeen")))
    });
    Ok(out)
}

/// Housekeeper.topicMessages: the chat moments one topic came from, newest first.
fn topic_messages(b: &Brain, t: &Value) -> Result<Vec<Value>, Locked> {
    let mut out = Vec::new();
    let spans = get(t, "spans").filter(|s| js::truthy(Some(s))).and_then(Value::as_array).cloned().unwrap_or_default();
    for s in &spans {
        let ids: Vec<Value> = match get(s, "msgIds") {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(x)) => x.chars().map(|c| json!(c.to_string())).collect(),
            _ => vec![],
        };
        let session = get(s, "session");
        let sid = js::string_or_empty(session);
        let all = whole_chat(b, &sid)?;
        let title = chat_title_of(&spoken(&all));
        for m in &all {
            let Some(id) = get(m, "id").filter(|i| js::truthy(Some(i))) else { continue };
            if !ids.contains(id) {
                continue;
            }
            let media: Vec<Value> = match get(m, "media").filter(|x| js::truthy(Some(x))) {
                Some(Value::Array(a)) => a.iter().map(|x| get(x, "url").cloned().unwrap_or(Value::Null)).collect(),
                _ => vec![],
            };
            let mut o = Map::new();
            if let Some(sv) = session {
                o.insert("session".into(), sv.clone());
            }
            o.insert("chat".into(), json!(title));
            o.insert("msgId".into(), id.clone());
            if let Some(r) = get(m, "role") {
                o.insert("role".into(), r.clone());
            }
            o.insert("at".into(), js::or(get(m, "at"), None).cloned().unwrap_or(json!(0)));
            o.insert("text".into(), json!(js::cut(&js::squash(&said(m)), 300)));
            o.insert("media".into(), Value::Array(media));
            out.push(Value::Object(o));
        }
    }
    js::sort(&mut out, &|a, b| js::number(get(b, "at")) - js::number(get(a, "at")));
    out.truncate(300);
    Ok(out)
}

// ---- search.js

const MAX_HITS: usize = 60;

fn terms(q: &str) -> Vec<String> {
    js::split_space(&js::lower(q)).into_iter().filter(|w| js::len(w) > 1).take(8).collect()
}

fn hits(text: &str, ts: &[String]) -> bool {
    let t = js::lower(text);
    ts.iter().all(|w| t.contains(w.as_str()))
}

/// search.js snippet: the words around the first term, 160 long, with … where cut. Counted in UTF-16, as Node does.
fn snippet(text: &str, ts: &[String]) -> String {
    const N: usize = 160;
    let s = js::squash(text);
    let low = js::lower(&s);
    let at = low.find(ts[0].as_str()).map(|i| js::len(&low[..i]) as i64).unwrap_or(-1);
    let i = (at - 50).max(0) as usize;
    let u = js::utf16(&s);
    let end = (i + N).min(u.len());
    let body = if i < u.len() { js::text(&u[i..end]) } else { String::new() };
    format!("{}{}{}", if i > 0 { "…" } else { "" }, body, if u.len() > i + N { "…" } else { "" })
}

fn tpl(v: Option<&Value>) -> String {
    js::string(v)
}

fn joined(v: Option<&Value>) -> String {
    match js::or(v, None) {
        None => String::new(),
        Some(Value::Array(a)) => js::join(a, " "),
        Some(other) => js::string(Some(other)),
    }
}

/// search.js search.
pub fn search(b: &Brain, q: &str) -> Result<Vec<Value>, Reply> {
    let ts = terms(q);
    if ts.is_empty() {
        return Ok(vec![]);
    }
    let locked = |_| Reply::err(500, LOCKED);
    let mut out: Vec<Value> = Vec::new();
    for t in topics_list(b)? {
        let g = |k: &str| get(&t, k);
        let text = format!("{} {} {} {} {} {}", tpl(g("project")), tpl(g("name")), joined(g("aliases")), tpl(g("summary")), tpl(g("note")), joined(g("open")));
        if hits(&text, &ts) {
            let title = format!("{}{}", if js::truthy(g("project")) { format!("{} > ", tpl(g("project"))) } else { String::new() }, tpl(g("name")));
            let mut o = Map::new();
            o.insert("type".into(), json!("topic"));
            if let Some(id) = g("id") {
                o.insert("id".into(), id.clone());
            }
            o.insert("title".into(), json!(title));
            o.insert("snippet".into(), json!(snippet(&js::string_or_empty(js::or(g("note"), g("summary"))), &ts)));
            o.insert("at".into(), js::or(g("lastSeen"), None).cloned().unwrap_or(json!(0)));
            out.push(Value::Object(o));
        }
    }
    for id in chat_ids(b) {
        let all = whole_chat(b, &id).map_err(locked)?;
        let msgs: Vec<&Value> = spoken(&all).into_iter().filter(|m| !js::truthy(get(m, "forgotten"))).collect();
        let title = chat_title(&msgs);
        let sum = read_summary(b, &id).map_err(locked)?;
        if let Some(s) = get(&sum, "summary").filter(|s| js::truthy(Some(s))) {
            let s = js::string(Some(s));
            if hits(&s, &ts) {
                out.push(json!({ "type": "summary", "session": id, "title": format!("Summary: {title}"), "snippet": snippet(&s, &ts), "at": 0 }));
            }
        }
        for m in msgs {
            let words = said(m);
            if hits(&words, &ts) {
                let mut o = Map::new();
                o.insert("type".into(), json!("chat"));
                o.insert("session".into(), json!(id));
                if let Some(mid) = get(m, "id") {
                    o.insert("msgId".into(), mid.clone());
                }
                o.insert("title".into(), json!(title));
                o.insert("who".into(), json!(if role(m) == "user" { "you" } else { "Bob" }));
                o.insert("snippet".into(), json!(snippet(&words, &ts)));
                o.insert("at".into(), js::or(get(m, "at"), None).cloned().unwrap_or(json!(0)));
                out.push(Value::Object(o));
            }
        }
    }
    for s in summaries(b) {
        if hits(&format!("{} {}", tpl(get(&s, "title")), tpl(get(&s, "summary"))), &ts) {
            out.push(json!({
                "type": "removed", "title": format!("Tidied chat: {}", tpl(get(&s, "title"))),
                "snippet": snippet(&js::string_or_empty(get(&s, "summary")), &ts),
                "at": js::or(get(&s, "to"), None).cloned().unwrap_or(json!(0)),
            }));
        }
    }
    // The owner's pictures and notes are theirs: a person who is in finds their own chats and memory only.
    let cfg = b.cfg();
    let theirs = js::truthy(cfg.get("profileNow"));
    // Bob's own pictures folder (inn/painter). A file that won't stat ends the walk, as Node's one try does.
    let own = b.home.inn_dir.join("painter");
    if let Some(rd) = (!theirs).then(|| std::fs::read_dir(&own).ok()).flatten() {
        let mut names: Vec<String> = rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
        names.sort();
        for f in names {
            if hits(&format!("{f} {}", f.replace(['-', '_', '.'], " ")), &ts) {
                let Some(at) = mtime_ms(&own.join(&f)) else { break };
                out.push(json!({ "type": "file", "title": f, "url": format!("/images/{}", js::encode_uri_component(&f)), "at": js::num_value(at) }));
            }
        }
    }
    let inn = &b.home.inn_dir;
    let notes = [
        ("memory", inn.join("bob-memory.md"), "Bob's memory"),
        ("about", b.home.data_dir.join("about-me.md"), "About you"),
        ("board", inn.join("notice-board.md"), "Notice board"),
        ("quick", inn.join("quick-notes.md"), "Quick notes"),
    ];
    let mine = [("memory", PathBuf::from(js::string_or_empty(cfg.get("memoryFile"))), "Bob's memory")];
    for (kind, f, label) in if theirs { mine.to_vec() } else { notes.to_vec() } {
        let Ok(Some(text)) = read_vault_text(&f) else { continue };
        for line in text.split('\n') {
            if !js::trim(line).is_empty() && !(kind == "quick" && !line.starts_with("- ")) && hits(line, &ts) {
                out.push(json!({ "type": "note", "kind": kind, "title": label, "snippet": snippet(line, &ts), "at": 0 }));
            }
        }
    }
    let rank = |v: &Value| match get(v, "type").and_then(Value::as_str) {
        Some("topic") => 0.0,
        Some("summary") => 1.0,
        Some("note") => 2.0,
        Some("chat") => 3.0,
        Some("removed") => 4.0,
        _ => 5.0,
    };
    js::sort(&mut out, &|a, b| js::then(rank(a) - rank(b), || js::number(get(b, "at")) - js::number(get(a, "at"))));
    out.truncate(MAX_HITS);
    Ok(out)
}

// ---- Handlers

pub fn get_chats(b: &Brain, _c: &Call) -> Reply {
    match chats(b) {
        Ok(list) => {
            let mut tidied = summaries(b);
            tidied.truncate(200);
            Reply::ok(json!({ "chats": list, "tidied": tidied }))
        }
        Err(Locked) => Reply::err(500, LOCKED),
    }
}

pub fn get_topics(b: &Brain, _c: &Call) -> Reply {
    match topics_list(b) {
        Ok(list) => Reply::ok(Value::Array(list)),
        Err(r) => r,
    }
}

pub fn get_topic_messages(b: &Brain, c: &Call) -> Reply {
    let id = c.q("id").unwrap_or("");
    let Some(t) = load_topics(b).into_iter().find(|t| get(t, "id").and_then(Value::as_str) == Some(id)) else {
        return Reply::err(404, "No such topic.");
    };
    match topic_messages(b, &t) {
        Ok(list) => Reply::ok(Value::Array(list)),
        Err(Locked) => Reply::err(500, LOCKED),
    }
}

pub fn get_search(b: &Brain, c: &Call) -> Reply {
    let q = js::cut(c.q("q").unwrap_or(""), 200);
    match search(b, &q) {
        Ok(list) => Reply::ok(Value::Array(list)),
        Err(r) => r,
    }
}

/// guest-chat.js isGuestId: a guest chat is never saved, so it has no pins.
pub fn is_guest_id(id: &str) -> bool {
    id.strip_prefix("guest-").is_some_and(|r| !r.is_empty() && r.len() <= 60 && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

pub fn get_pins(b: &Brain, c: &Call) -> Reply {
    let id = safe_id(c.q("session").unwrap_or(""));
    let on = b.cfg().get("pinMessages") == Some(&Value::Bool(true));
    let pins = if !id.is_empty() && !is_guest_id(&id) { read_pins(&pins_file(b, &id)) } else { vec![] };
    Reply::ok(json!({ "on": on, "pins": pins }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Home;

    fn brain_at(root: &Path) -> Brain {
        Brain::new(Home::new(root.join("config.json"), Some(root.to_path_buf()), &Value::Null))
    }

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ls-chats-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("inn/bob/sessions")).unwrap();
        p
    }

    #[test]
    fn titles_come_from_the_first_words_or_a_kept_title() {
        let m = [json!({ "role": "assistant", "content": "hi" }), json!({ "role": "user", "content": "  hello\n\tthere  " })];
        assert_eq!(chat_title(&m.iter().collect::<Vec<_>>()), "hello there");
        let m = [json!({ "role": "user", "content": "x" }), json!({ "role": "user", "chatTitle": "Kept" })];
        assert_eq!(chat_title(&m.iter().collect::<Vec<_>>()), "Kept");
        assert_eq!(chat_title(&[]), "(empty chat)");
        // your own words (text) win over what Bob was sent; an empty text hides the message from spoken()
        assert_eq!(said(&json!({ "role": "user", "text": "mine", "content": "sent" })), "mine");
        assert!(spoken(&[json!({ "role": "user", "text": "", "content": "sent" })]).is_empty());
        assert!(spoken(&[json!({ "role": "assistant", "content": "x", "tool_calls": [] })]).is_empty());
    }

    #[test]
    fn a_chat_with_no_times_is_as_new_as_its_file_and_locked_files_say_so() {
        let root = temp("touch");
        let b = brain_at(&root);
        let f = session_dir(&b).join("old.json");
        std::fs::write(&f, r#"[{"role":"user","content":"hi"}]"#).unwrap();
        let t = last_touched(&b, "old").unwrap();
        assert_eq!(t, mtime_ms(&f).unwrap());
        assert!(t > 1.0e12);
        std::fs::write(session_dir(&b).join("shut.json"), [crate::vault::MAGIC, b"xx"].concat()).unwrap();
        assert!(chats(&b).is_err());
        assert_eq!(get_chats(&b, &Call::get("/api/chats")).status, 500);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn snippets_cut_around_the_first_term() {
        let long = format!("{} needle {}", "a".repeat(100), "b".repeat(300));
        let s = snippet(&long, &["needle".into()]);
        assert!(s.starts_with('…') && s.ends_with('…'));
        assert_eq!(js::len(&s), 162);
        assert_eq!(snippet("short needle", &["needle".into()]), "short needle");
        assert_eq!(terms("  A bb  c dd "), vec!["bb", "dd"]);
    }

    #[test]
    fn guest_ids_are_known() {
        assert!(is_guest_id("guest-ab12"));
        assert!(!is_guest_id("guest-"));
        assert!(!is_guest_id("main"));
    }
}
