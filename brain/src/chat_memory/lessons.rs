//! Save as a lesson (Bob's chat-lessons.js, Dec 6 2026): a good answer in the chat, with the question before it and every
//! step on the way, goes into the lesson set "From my chats" in the Lab, ready to teach. It stays on this computer.
//!
//! A test is something a model must never learn from, so the two are kept apart both ways: a question saved as a test
//! can't become a lesson, and a lesson's question can't become a test.

use super::{body, log};
use crate::js::{self, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const SET: &str = "from-my-chats";
const SET_NAME: &str = "From my chats";
/// Characters kept of each tool result.
const MAX_STEP_TEXT: usize = 6000;

/// Every write of the set and of the saved tests goes one at a time, so neither can slip past the other's check.
pub(super) static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The lesson sets' folder.
pub(super) fn root(cfg: &Value) -> PathBuf {
    crate::lab::lab_dir(cfg).join("lessons")
}

/// The words of a message as the chat shows them.
fn said(m: &Value) -> String {
    js::string_or_empty(m.get("text").filter(|v| !v.is_null()).or_else(|| m.get("content")))
}

/// Whether two questions are the same, spaces and capitals aside.
pub(super) fn same_ask(a: &str, b: &str) -> bool {
    let flat = |s: &str| js::squash_space(s).trim().to_lowercase();
    flat(a) == flat(b)
}

/// The lesson for the answer with this id: the question before it and every step up to the answer.
fn lesson_for(list: &[Value], id: &str, now: f64) -> Option<Value> {
    let at = list.iter().position(|m| m["id"] == id && m["role"] == "assistant")?;
    let q = list[..at].iter().rposition(|m| m["role"] == "user")?;
    let ask = js::slice(&said(&list[q]), 8000);
    if ask.trim().is_empty() || said(&list[at]).trim().is_empty() {
        return None;
    }
    let mut out = vec![json!({ "role": "user", "content": ask })];
    // The second look's own messages and the notes under an answer aren't the answer.
    for m in list[q + 1..=at].iter().filter(|m| !truthy(m.get("hidden")) && m.get("moot").is_none()) {
        match m["role"].as_str() {
            Some("assistant") => {
                let calls: Vec<Value> = m["tool_calls"].as_array().into_iter().flatten().filter(|c| truthy(c.pointer("/function/name"))).enumerate().map(|(i, c)| {
                    let args = match c.pointer("/function/arguments") {
                        Some(Value::String(s)) => s.clone(),
                        Some(v) => v.to_string(),
                        None => "{}".into(),
                    };
                    let id = c.get("id").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or(format!("call_{i}"));
                    json!({ "id": id, "type": "function", "function": { "name": c["function"]["name"], "arguments": args } })
                }).collect();
                let mut o = json!({ "role": "assistant", "content": said(m) });
                if !calls.is_empty() {
                    o["tool_calls"] = Value::Array(calls);
                }
                out.push(o);
            }
            Some("tool") => {
                let mut o = json!({ "role": "tool" });
                if let Some(n) = m.get("tool_name").or_else(|| m.get("name")).filter(|n| truthy(Some(n))) {
                    o["name"] = json!(js::string(Some(n)));
                }
                o["content"] = json!(js::slice(&said(m), MAX_STEP_TEXT));
                out.push(o);
            }
            _ => {}
        }
    }
    if out.last().is_none_or(|m| m["role"] != "assistant") {
        return None;
    }
    let idea = crate::hash::sha1_hex(format!("{ask}\n{}", js::num_text(now)).as_bytes());
    Some(json!({ "idea": format!("chat-{}", &idea[..10]), "job": "chat", "think": false, "from": "chat", "at": js::num(now), "messages": out }))
}

fn read(root: &Path) -> Vec<Value> {
    super::chats::read_lines(&root.join(SET).join("lessons.jsonl"))
}

/// Whether this question is one of the chat lessons (for "Save as a test").
pub(super) fn is_lesson(root: &Path, ask: &str) -> bool {
    read(root).iter().any(|l| same_ask(l.pointer("/messages/0/content").and_then(Value::as_str).unwrap_or(""), ask))
}

/// Adds the lesson; the same question saved again keeps the newer answer. How many the set has now.
fn save(root: &Path, lesson: &Value) -> std::io::Result<usize> {
    let ask = lesson["messages"][0]["content"].as_str().unwrap_or("");
    let dir = root.join(SET);
    let meta = dir.join("write.json");
    if !meta.exists() {
        crate::saving::save_json(&meta, &json!({ "name": SET_NAME, "skills": ["chat"], "done": true }), 1)?;
    }
    let mut all: Vec<Value> = read(root).into_iter().filter(|l| !same_ask(l.pointer("/messages/0/content").and_then(Value::as_str).unwrap_or(""), ask)).collect();
    all.push(lesson.clone());
    crate::saving::save_file(&dir.join("lessons.jsonl"), &(all.iter().map(crate::saving::compact).collect::<Vec<_>>().join("\n") + "\n"))?;
    Ok(all.len())
}

/// POST /api/chat/save-lesson { sessionId, id }.
pub fn post_save_lesson(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lessons can only be saved on this computer itself.");
    }
    let bd = body(c);
    let session = Some(js::string_or_empty(bd.get("sessionId"))).filter(|s| !s.is_empty()).unwrap_or("main".into());
    if crate::chats::is_guest_id(&session) {
        return Reply::err(400, "Nothing is kept from a guest chat, lessons included.");
    }
    // An answer made of several messages carries all their ids: the last is the answer.
    let ids = js::string_or_empty(bd.get("id"));
    let id = ids.split_whitespace().last().unwrap_or("");
    let Some(lesson) = lesson_for(&crate::chat_writes::read_session(b, &session), id, js::now_ms()) else { return Reply::err(400, "That answer is in the older part of the chat, or has no question before it.") };
    let ask = lesson["messages"][0]["content"].as_str().unwrap_or("").to_string();
    let cfg = b.cfg();
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if super::chats::saved_tests(&cfg).iter().any(|t| same_ask(&js::string_or_empty(t.get("text")), &ask)) {
        return Reply::err(409, "That question is saved as a test, so it can't be a lesson too: a model must never learn the answers to its own tests.");
    }
    match save(&root(&cfg), &lesson) {
        Ok(n) => {
            log(b, "lab", &format!("saved a lesson from the chat: \"{}\" ({n} in {SET_NAME})", js::slice(&ask, 80)));
            Reply::ok(json!({ "ok": true, "count": n, "set": SET, "name": SET_NAME }))
        }
        Err(e) => Reply::err(500, &e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> Vec<Value> {
        vec![
            json!({ "id": "u1", "role": "user", "content": "What is in a.txt?\n\n[a note]", "text": "What is in a.txt?" }),
            json!({ "role": "system", "content": "note", "hidden": true }),
            json!({ "id": "a0", "role": "assistant", "content": "", "tool_calls": [{ "id": "c1", "function": { "name": "read_file", "arguments": { "path": "a.txt" } } }] }),
            json!({ "role": "tool", "tool_name": "read_file", "content": "x".repeat(7000) }),
            json!({ "id": "a1", "role": "assistant", "content": "It holds x." }),
        ]
    }

    #[test]
    fn a_lesson_is_the_question_every_step_and_the_answer() {
        let l = lesson_for(&chat(), "a1", 5.0).unwrap();
        let m = l["messages"].as_array().unwrap();
        assert_eq!(m.iter().map(|x| x["role"].as_str().unwrap()).collect::<Vec<_>>(), ["user", "assistant", "tool", "assistant"]);
        assert_eq!(m[0]["content"], "What is in a.txt?");
        assert_eq!(m[1]["tool_calls"][0]["function"]["arguments"], "{\"path\":\"a.txt\"}");
        assert_eq!(m[2]["content"].as_str().unwrap().len(), 6000);
        assert!(lesson_for(&chat(), "u1", 5.0).is_none());
        assert!(lesson_for(&chat(), "a0", 5.0).is_none(), "a step with no words isn't an answer");
    }

    #[test]
    fn the_same_question_keeps_the_newer_answer() {
        let d = std::env::temp_dir().join(format!("ls-chat-lessons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut l = lesson_for(&chat(), "a1", 5.0).unwrap();
        assert_eq!(save(&d, &l).unwrap(), 1);
        l["messages"][3]["content"] = json!("Newer.");
        l["messages"][0]["content"] = json!("what is in  A.TXT?");
        assert_eq!(save(&d, &l).unwrap(), 1);
        assert_eq!(read(&d)[0]["messages"][3]["content"], "Newer.");
        assert!(is_lesson(&d, "What is in a.txt?") && !is_lesson(&d, "What is in b.txt?"));
        assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(d.join(SET).join("write.json")).unwrap()).unwrap()["name"], SET_NAME);
        let _ = std::fs::remove_dir_all(&d);
    }
}
