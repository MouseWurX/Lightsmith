// The "history" group: GET /api/history, one chat's messages for the chat window (src/server.js, brain-chats.js
// history, fade-chat.js visibleHistory).
//
//   ?session=<id>  the chat (else "main")
//   ?all=1         faded and cleared turns too (the window's Show them)
//
// Read from the chat's file (inn/bob/sessions/<id>.json) on every call. Node holds each chat it has opened in memory
// and writes the file when a turn ends, so while Node runs a turn this answer lags behind Node's by that turn: the
// question you just sent and Bob's words so far are in Node's memory only, until the turn finishes. Guest chats are
// never written to disk, so only Node can show them. See PORT.md.

use crate::chats::{self, js, read_json_bom, read_plain_json, session_dir, Locked};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};

/// fade-chat.js FADE_MIN, FADE_MAX and FADE_DEFAULT.
const FADE_MIN: f64 = 1.0;
const FADE_MAX: f64 = 60.0 * 24.0 * 365.0;
const FADE_DEFAULT_MINUTES: f64 = 60.0;

/// Brain.session(id) as read from disk: the recent part of the chat. Missing, unreadable or locked is empty, as in Node
/// (Node also keeps a locked chat out of its memory; Lightsmith keeps nothing in memory).
fn session(b: &Brain, id: &str) -> Vec<Value> {
    // A guest chat is only in the chat desk's memory.
    if chats::is_guest_id(id) {
        return b.agent.get().map(|d| d.guest_chat(id)).unwrap_or_default();
    }
    // brainChats.sessionFile: the id's letters, digits and dashes (no 80 cut, unlike chats.js safeId).
    let clean: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    match chats::read_vault_json(&session_dir(b).join(format!("{clean}.json"))) {
        Ok(Some(Value::Array(a))) => a,
        Ok(_) | Err(Locked) => vec![],
    }
}

/// The pictures from the reference shelf a message carries (refs.js RefShelf.find, then name and address).
fn shelf(b: &Brain) -> Vec<Value> {
    match read_plain_json(&b.home.inn_dir.join("references").join("refs.json")) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    }
}

fn find_ref<'a>(list: &'a [Value], id: &Value) -> Option<&'a Value> {
    let q = js::lower(js::trim(&js::string_or_empty(Some(id))));
    if q.is_empty() {
        return None;
    }
    let name = |r: &Value| r.get("name").and_then(Value::as_str).map(js::lower);
    list.iter()
        .find(|r| r.get("id").and_then(Value::as_str) == Some(q.as_str()))
        .or_else(|| list.iter().find(|r| name(r).as_deref() == Some(q.as_str())))
        .or_else(|| list.iter().find(|r| name(r).is_some_and(|n| n.contains(q.as_str()))))
}

/// Brain.history(id): what the window shows of each message of yours and Bob's.
pub fn history(b: &Brain, id: &str) -> Vec<Value> {
    let refs = shelf(b);
    let mut out = Vec::new();
    for m in session(b, id) {
        let Value::Object(m) = m else { continue };
        let g = |k: &str| m.get(k);
        let role = g("role").and_then(Value::as_str).unwrap_or("");
        let (user, bob) = (role == "user", role == "assistant");
        if !(user || bob) || !(js::truthy(g("content")) || js::has_length(g("media")) || js::truthy(g("correction"))) {
            continue;
        }
        let mut o = Map::new();
        o.insert("role".into(), json!(role));
        for k in ["id", "at"] {
            if let Some(v) = g(k) {
                o.insert(k.into(), v.clone());
            }
        }
        if js::truthy(g("forgotten")) {
            o.insert("forgotten".into(), json!(true));
        }
        let content = match g("text") {
            Some(t) if user && !t.is_null() => t.clone(),
            _ => js::or(js::or(g("showText"), g("content")), None).cloned().unwrap_or(json!("")),
        };
        o.insert("content".into(), content);
        if js::truthy(g("step")) {
            o.insert("step".into(), json!(true));
        }
        if js::has_length(g("media")) {
            o.insert("media".into(), g("media").cloned().unwrap_or_default());
        }
        if js::truthy(g("correction")) {
            o.insert("correction".into(), g("correction").cloned().unwrap_or_default());
        }
        if js::truthy(g("replaced")) {
            o.insert("replaced".into(), json!(true));
        }
        if js::truthy(g("edited")) {
            o.insert("edited".into(), g("edited").cloned().unwrap_or_default());
            o.insert("was".into(), g("was").filter(|w| !w.is_null()).cloned().unwrap_or(json!("")));
            if g("editedBy").and_then(Value::as_str) == Some("you") {
                o.insert("editedBy".into(), json!("you"));
            }
        }
        if bob && js::has_length(g("steps")) {
            o.insert("steps".into(), g("steps").cloned().unwrap_or_default());
        }
        // The job receipt and what was decided alone (decisions.rs) go under the answer.
        for k in ["receipt", "decisions"] {
            if bob && js::has_length(g(k)) {
                o.insert(k.into(), g(k).cloned().unwrap_or_default());
            }
        }
        if bob && js::has_length(g("guppi")) {
            o.insert("guppi".into(), g("guppi").cloned().unwrap_or_default());
        }
        if bob && g("fill").and_then(|f| f.as_object()).is_some_and(|f| js::truthy(f.get("ctx"))) {
            o.insert("fill".into(), g("fill").cloned().unwrap_or_default());
        }
        if bob && g("speed").and_then(|f| f.get("total")).is_some_and(Value::is_object) {
            o.insert("speed".into(), g("speed").cloned().unwrap_or_default());
        }
        if user && js::has_length(g("versions")) {
            o.insert("versions".into(), g("versions").cloned().unwrap_or_default());
        }
        let ids = match g("refs") {
            Some(Value::Array(a)) => a.as_slice(),
            _ => &[],
        };
        let pics: Vec<Value> = ids
            .iter()
            .filter_map(|id| find_ref(&refs, id))
            .map(|r| json!({ "name": r.get("name").cloned().unwrap_or(Value::Null), "url": format!("/refs/{}", js::string(r.get("file"))) }))
            .collect();
        o.insert("pics".into(), Value::Array(pics));
        out.push(Value::Object(o));
    }
    out
}

/// fade-chat.js fadeOf(cfg): { on, minutes } (mode only matters to the sweep, which is Node's).
fn fade_of(cfg: &Value) -> (bool, f64) {
    let f = cfg.get("fadeChat").filter(|f| f.is_object());
    let on = f.and_then(|f| f.get("on")) == Some(&Value::Bool(true));
    // Math.round(Number(f.minutes)): halves go up.
    let n = (js::number(f.and_then(|f| f.get("minutes"))) + 0.5).floor();
    let minutes = if n.is_finite() { n.clamp(FADE_MIN, FADE_MAX) } else { FADE_DEFAULT_MINUTES };
    (on, minutes)
}

/// fade-chat.js clearedAt: when Clear chat was last pressed on this chat (inn/bob/sessions-cleared.json), or 0.
pub(crate) fn cleared_at(b: &Brain, id: &str) -> f64 {
    let file = crate::people::own_dir(&b.home.data_dir).join("sessions-cleared.json");
    let map = read_json_bom(&file).filter(Value::is_object).unwrap_or(json!({}));
    let n = js::number(map.get(chats::safe_id(id)));
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

/// fade-chat.js visibleHistory: the history without faded or cleared turns. A turn is your message and everything
/// after it up to your next one, and goes by its newest time; a turn with no time counts as old only once cleared.
pub fn visible_history(b: &Brain, id: &str, list: Vec<Value>, now: f64) -> Vec<Value> {
    let (on, minutes) = fade_of(&b.cfg());
    let cleared = cleared_at(b, id);
    let before = cleared.max(if on { now - minutes * 60e3 } else { 0.0 });
    if before == 0.0 || before.is_nan() {
        return list;
    }
    let mut turns: Vec<(Vec<Value>, f64)> = Vec::new();
    for m in list {
        if m.get("role").and_then(Value::as_str) == Some("user") || turns.is_empty() {
            turns.push((vec![], 0.0));
        }
        let t = turns.last_mut().unwrap();
        let at = js::number(m.get("at"));
        t.1 = t.1.max(if at.is_nan() || at == 0.0 { 0.0 } else { at });
        t.0.push(m);
    }
    let mut keep = Vec::new();
    for (msgs, at) in turns {
        let old = if at != 0.0 { at < before } else { cleared > 0.0 };
        if !old {
            keep.extend(msgs);
        }
    }
    keep
}

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

pub fn get_history(b: &Brain, c: &Call) -> Reply {
    let id = c.q("session").filter(|s| !s.is_empty()).unwrap_or("main");
    let list = history(b, id);
    if c.q("all") == Some("1") {
        return Reply::ok(Value::Array(list));
    }
    Reply::ok(Value::Array(visible_history(b, id, list, now_ms())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Home;
    use std::path::PathBuf;

    fn home(tag: &str, chat: &Value, settings: &Value, cleared: &Value) -> (Brain, PathBuf) {
        let root = std::env::temp_dir().join(format!("ls-history-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bob = root.join("inn/bob");
        std::fs::create_dir_all(bob.join("sessions")).unwrap();
        std::fs::write(bob.join("sessions/main.json"), chat.to_string()).unwrap();
        std::fs::write(bob.join("settings.json"), settings.to_string()).unwrap();
        std::fs::write(bob.join("sessions-cleared.json"), cleared.to_string()).unwrap();
        (Brain::new(Home::new(root.join("config.json"), Some(root.clone()), &Value::Null)), root)
    }

    fn contents(v: &[Value]) -> Vec<&str> {
        v.iter().map(|m| m["content"].as_str().unwrap()).collect()
    }

    #[test]
    fn turns_fade_whole_and_by_their_newest_time() {
        let now = 10_000_000.0;
        let chat = json!([
            { "role": "user", "content": "old q", "at": 1000 },
            { "role": "assistant", "content": "old a", "at": 2000 },
            { "role": "user", "content": "late q", "at": 3000 },
            { "role": "assistant", "content": "late a", "at": now - 1000.0 },
            { "role": "user", "content": "no time" }
        ]);
        let (b, root) = home("fade", &chat, &json!({ "fadeChat": { "on": true, "minutes": 5 } }), &json!({}));
        let all = history(&b, "main");
        assert_eq!(contents(&visible_history(&b, "main", all.clone(), now)), vec!["late q", "late a", "no time"]);
        // cleared: a turn with no time goes too
        std::fs::write(b.home.data_dir.join("sessions-cleared.json"), json!({ "main": now - 500.0 }).to_string()).unwrap();
        assert!(visible_history(&b, "main", all, now).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn history_keeps_only_what_the_window_shows() {
        let chat = json!([
            { "role": "system", "content": "rules" },
            { "role": "user", "content": "sent to brain", "text": "typed", "id": "a1", "at": 5, "refs": ["r1", "nope"], "images": ["x"] },
            { "role": "assistant", "content": "", "tool_calls": [{}] },
            { "role": "tool", "content": "result" },
            { "role": "assistant", "content": "shown", "showText": "nicer", "steps": [1], "fill": { "used": 1, "ctx": 2 }, "edited": 9, "editedBy": "bob" },
            { "role": "assistant", "content": "", "correction": "fixed", "failed": true }
        ]);
        let (b, root) = home("map", &chat, &json!({}), &json!({}));
        std::fs::create_dir_all(b.home.inn_dir.join("references")).unwrap();
        std::fs::write(b.home.inn_dir.join("references/refs.json"), json!([{ "id": "r1", "name": "Cat", "file": "r1.png" }]).to_string()).unwrap();
        let h = history(&b, "main");
        assert_eq!(h.len(), 3);
        assert_eq!(h[0], json!({ "role": "user", "id": "a1", "at": 5, "content": "typed", "pics": [{ "name": "Cat", "url": "/refs/r1.png" }] }));
        assert_eq!(h[1], json!({ "role": "assistant", "content": "nicer", "edited": 9, "was": "", "steps": [1], "fill": { "used": 1, "ctx": 2 }, "pics": [] }));
        assert_eq!(h[2]["correction"], "fixed");
        let r = get_history(&b, &Call::get("/api/history?session=&all=0"));
        assert_eq!(r.body.as_array().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fade_minutes_are_kept_in_range() {
        assert_eq!(fade_of(&json!({ "fadeChat": { "on": true, "minutes": 0.4 } })), (true, 1.0));
        assert_eq!(fade_of(&json!({ "fadeChat": { "minutes": "x" } })), (false, 60.0));
        assert_eq!(fade_of(&json!({ "fadeChat": { "minutes": 1e12 } })).1, FADE_MAX);
    }
}
