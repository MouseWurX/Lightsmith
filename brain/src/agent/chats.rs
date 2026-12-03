//! Trimming a saved chat, as Bob's brain-chats.js saveSession and chats.js keepOlder do it: Bob reads the last 40
//! messages of a chat every turn (more for a brain with a big context: historyKeep), and the older ones move, word for
//! word, to the chat's older file (`<id>.older.json`) for the housekeeper to sum up.

use crate::js;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// brain-words.js MAX_HISTORY, HISTORY_PER and HISTORY_MAX.
pub const MAX_HISTORY: usize = 40;
pub const HISTORY_PER: i64 = 800;
pub const HISTORY_MAX: usize = 240;

/// brain-words.js historyKeep(ctx): one message per 800 tokens of the chat brain's context, from 40 to 240.
pub fn history_keep(ctx: i64) -> usize {
    let per = if ctx > 0 { (ctx / HISTORY_PER) as usize } else { 0 };
    per.clamp(MAX_HISTORY, HISTORY_MAX)
}

/// chats.js safeId: the id's letters, digits and dashes, at most 80 of them.
pub fn safe_id(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(80).collect()
}

/// chats.js olderFile. The chat file itself (brain-chats.js sessionFile) doesn't cut the id at 80; the older file does.
pub fn older_file(sessions: &Path, id: &str) -> PathBuf {
    sessions.join(format!("{}.older.json", safe_id(id)))
}

/// saveSession's trim: the messages that leave the recent part, oldest first. `msgs` keeps at most `keep`, and never
/// starts with anything but the user's message. One turn longer than the whole window (a runaway tool loop) keeps
/// its question and what Bob said in it; the tool steps go too.
pub fn trim(msgs: &mut Vec<Value>, keep: usize) -> Vec<Value> {
    let mut dropped = Vec::new();
    let last_user = msgs.iter().rposition(|m| m["role"] == "user");
    if let Some(lu) = last_user {
        if msgs.len() - lu > keep {
            let turn: Vec<Value> = msgs[lu + 1..].to_vec();
            let spoke: Vec<usize> = (0..turn.len())
                .filter(|&i| {
                    let m = &turn[i];
                    m["role"] == "assistant"
                        && !m.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
                        && (!js::string_or_empty(m.get("content")).trim().is_empty() || m.get("media").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) || js::truthy(m.get("correction")))
                })
                .collect();
            let said: Vec<usize> = spoke[spoke.len().saturating_sub(keep.saturating_sub(1))..].to_vec();
            dropped.extend(msgs[..lu].iter().cloned());
            dropped.extend((0..turn.len()).filter(|i| !said.contains(i)).map(|i| turn[i].clone()));
            let question = msgs[lu].clone();
            *msgs = std::iter::once(question).chain(said.iter().map(|&i| turn[i].clone())).collect();
        }
    }
    while msgs.len() > keep {
        dropped.push(msgs.remove(0));
    }
    while !msgs.is_empty() && msgs[0]["role"] != "user" {
        dropped.push(msgs.remove(0));
    }
    dropped
}

/// chats.js spoken: what the user and Bob said (no tool calls, which an empty list counts as in Node).
fn spoken(m: &Value) -> bool {
    (m["role"] == "user" || m["role"] == "assistant") && !js::truthy(m.get("tool_calls")) && {
        let t = m.get("text").filter(|t| !t.is_null()).or_else(|| m.get("content"));
        js::truthy(t)
    }
}

/// chats.js said: the user's own words (`text`), or the message's content.
fn said(m: &Value) -> String {
    if m["role"] == "user" && m.get("text").is_some_and(|t| !t.is_null()) {
        return js::string(m.get("text"));
    }
    js::string_or_empty(m.get("content"))
}

/// chats.js keepOlder: the spoken messages that left, shortened to 6000 characters each, go after the older file's
/// own (the newest 5000 kept). Nothing spoken, nothing written.
pub fn keep_older(file: &Path, dropped: &[Value]) {
    let keep: Vec<Value> = dropped
        .iter()
        .filter(|m| spoken(m))
        .map(|m| {
            let mut o = Map::new();
            // `{ id: m.id, at: m.at }`: JSON.stringify leaves out a field that isn't there.
            for k in ["id", "at", "role"] {
                if let Some(v) = m.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
            o.insert("content".into(), json!(js::slice(&said(m), 6000)));
            if m.get("media").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
                o.insert("media".into(), m["media"].clone());
            }
            if js::truthy(m.get("chatTitle")) {
                o.insert("chatTitle".into(), m["chatTitle"].clone());
                if let Some(v) = m.get("from") {
                    o.insert("from".into(), v.clone());
                }
            }
            Value::Object(o)
        })
        .collect();
    if keep.is_empty() {
        return;
    }
    let mut all: Vec<Value> = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
    all.extend(keep);
    let cut = all.len().saturating_sub(5000);
    let all = &all[cut..];
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(file, serde_json::to_string(all).unwrap_or_default());
}

/// brain-chats.js saveSession: every user and assistant message gets an id and a time (stampMessages), the chat keeps
/// its last `keep` messages (the older ones go to its older file), pictures stay on the shelf (`images` goes), and the
/// file is written in one go, compact. `file` is the chat's own file (sessionFile, whose id is not cut at 80).
pub fn save_session(file: &Path, sessions: &Path, session: &str, msgs: &mut Vec<Value>, keep: usize, now: i64, new_id: fn() -> String) {
    stamp(msgs, now, new_id);
    let dropped = trim(msgs, keep);
    if !dropped.is_empty() {
        keep_older(&older_file(sessions, session), &dropped);
    }
    for m in msgs.iter_mut() {
        if let Some(o) = m.as_object_mut() {
            o.remove("images");
        }
    }
    let _ = crate::saving::save_file(file, &serde_json::to_string(&msgs).unwrap_or_default());
}

/// chats.js stampMessages: an id and a time on every user and assistant message that has none.
pub fn stamp(msgs: &mut [Value], now: i64, new_id: fn() -> String) {
    for m in msgs.iter_mut() {
        if m["role"] != "user" && m["role"] != "assistant" {
            continue;
        }
        if !js::truthy(m.get("id")) {
            m["id"] = json!(new_id());
        }
        if !js::truthy(m.get("at")) {
            m["at"] = json!(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(n: usize) -> Vec<Value> {
        (0..n).map(|i| json!({ "role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("m{i}") })).collect()
    }

    #[test]
    fn keep_follows_the_brain_size() {
        assert_eq!(history_keep(0), 40);
        assert_eq!(history_keep(32768), 40);
        assert_eq!(history_keep(65536), 81);
        assert_eq!(history_keep(262144), 240);
    }

    #[test]
    fn trims_from_the_front_to_a_user_message() {
        let mut m = chat(43);
        m[3] = json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "a" }] });
        m.insert(4, json!({ "role": "tool", "content": "x" }));
        let dropped = trim(&mut m, 40);
        assert_eq!(m.len(), 39);
        assert_eq!(m[0]["role"], "user");
        assert_eq!(dropped.len(), 5);
    }

    #[test]
    fn a_runaway_turn_keeps_its_question_and_what_was_said() {
        let mut m = vec![json!({ "role": "user", "content": "old" }), json!({ "role": "assistant", "content": "ok" }), json!({ "role": "user", "content": "go" })];
        for i in 0..45 {
            m.push(json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": i }] }));
            m.push(json!({ "role": "tool", "content": "r" }));
        }
        m.push(json!({ "role": "assistant", "content": "done" }));
        let dropped = trim(&mut m, 40);
        assert_eq!(m, vec![json!({ "role": "user", "content": "go" }), json!({ "role": "assistant", "content": "done" })]);
        assert_eq!(dropped.len(), 92);
        let spoke: Vec<&Value> = dropped.iter().filter(|m| spoken(m)).collect();
        assert_eq!(spoke.len(), 2);
    }
}
