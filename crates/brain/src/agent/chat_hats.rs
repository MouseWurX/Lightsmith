//! Who answers in a chat (Bob's chat-hats.js, Dec 13 2026): each chat can have a specialist of its own (Coding,
//! Spreadsheets, Research, Images & video or Review), and every message in it then goes straight to that specialist,
//! with no front-desk turn first. No pick: Automatic, where the assistant hands a job over itself when one fits.
//!
//! Never for a guest's chat, an agent's own chat or the Telegram chat, where someone else answers. The picks are in
//! chat-hats.json in the data folder: { chat id: hat }.

use super::prompt::Hat;
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Chats kept in the file; past that the oldest picks go first.
const MAX_CHATS: usize = 2000;
/// The picker's order (persona.js HATS).
const HATS: [Hat; 5] = [Hat::Tinker, Hat::Ledger, Hat::Scout, Hat::Painter, Hat::Reviewer];
const AUTOMATIC: &str = "Automatic";

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("chat-hats.json")
}

/// Whether the assistant's own helpers answer in this chat.
fn own_chat(id: &str) -> bool {
    !id.is_empty() && !id.starts_with("guest-") && !id.starts_with("head-") && id != "telegram"
}

fn read(data_dir: &Path) -> Map<String, Value> {
    std::fs::read_to_string(file(data_dir)).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn hat_of(v: Option<&Value>) -> Option<Hat> {
    v.and_then(Value::as_str).and_then(Hat::from_id)
}

/// This chat's pick, if it has one that still exists.
pub fn hat_for(data_dir: &Path, chat: &str) -> Option<Hat> {
    let id = crate::brains::safe_chat(chat);
    if !own_chat(&id) {
        return None;
    }
    hat_of(read(data_dir).get(&id))
}

/// Picks (or with "" clears) this chat's hat. Returns the hat it has now.
fn set_hat(data_dir: &Path, chat: &str, hat: &str) -> Result<Option<Hat>, String> {
    let id = crate::brains::safe_chat(chat);
    if id.is_empty() {
        return Err("Which chat?".into());
    }
    if !own_chat(&id) {
        return Err("Someone else answers in this chat, so it can't have a specialist of its own.".into());
    }
    let want = Hat::from_id(hat);
    if want.is_none() && !hat.is_empty() {
        return Err("There is no specialist with that name.".into());
    }
    let f = file(data_dir);
    crate::saving::one_writer(&f, || {
        let mut all: Vec<(String, Value)> = read(data_dir).into_iter().filter(|(k, v)| *k != id && hat_of(Some(v)).is_some()).collect();
        if let Some(h) = want {
            all.push((id, json!(h.id()))); // newest last, so the oldest go first past the limit
        }
        let skip = all.len().saturating_sub(MAX_CHATS);
        crate::saving::save_json(&f, &Value::Object(all.into_iter().skip(skip).collect()), 0)
    })
    .map_err(|e| e.to_string())?;
    Ok(want)
}

/// What the chat page shows: the pick, whether this chat can have one, and the choices.
fn view(data_dir: &Path, chat: &str) -> Value {
    let mut choices = vec![json!({ "id": "", "label": AUTOMATIC })];
    choices.extend(HATS.iter().map(|h| json!({ "id": h.id(), "label": h.label() })));
    json!({ "hat": hat_for(data_dir, chat).map(Hat::id).unwrap_or(""), "canWear": own_chat(&crate::brains::safe_chat(chat)), "choices": choices })
}

/// GET /api/chat-hat?session=<chat>.
pub fn get_chat_hat(b: &Brain, c: &Call) -> Reply {
    Reply::ok(view(&b.home.data_dir, c.query.iter().find(|q| q.0 == "session").map(|q| q.1.as_str()).unwrap_or("")))
}

/// POST /api/chat-hat { sessionId, hat }.
pub fn post_chat_hat(b: &Brain, c: &Call) -> Reply {
    let bd = crate::chat_memory::body(c);
    let chat = js::string_or_empty(bd.get("sessionId"));
    match set_hat(&b.home.data_dir, &chat, &js::string_or_empty(bd.get("hat"))) {
        Ok(h) => {
            let label = h.map(Hat::label).unwrap_or(AUTOMATIC);
            crate::logbook::log(&b.cfg(), "chat", &format!("chat {}: {label} answers", js::slice(&chat, 40)));
            Reply::ok(json!({ "hat": h.map(Hat::id).unwrap_or(""), "label": label }))
        }
        Err(e) => Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_keeps_its_pick_until_it_is_cleared() {
        let d = std::env::temp_dir().join(format!("ls-chat-hats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(hat_for(&d, "main"), None);
        assert_eq!(set_hat(&d, "main", "tinker"), Ok(Some(Hat::Tinker)));
        assert_eq!(set_hat(&d, "chat-2", "scout"), Ok(Some(Hat::Scout)));
        assert_eq!(hat_for(&d, "main"), Some(Hat::Tinker));
        assert_eq!(view(&d, "main")["hat"], "tinker");
        assert_eq!(set_hat(&d, "main", ""), Ok(None));
        assert_eq!((hat_for(&d, "main"), hat_for(&d, "chat-2")), (None, Some(Hat::Scout)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn someone_elses_chat_and_an_unknown_name_are_refused() {
        let d = std::env::temp_dir().join(format!("ls-chat-hats-no-{}", std::process::id()));
        for chat in ["guest-1", "head-x", "telegram"] {
            assert!(set_hat(&d, chat, "tinker").is_err(), "{chat}");
            assert_eq!(view(&d, chat)["canWear"], false);
        }
        assert!(set_hat(&d, "", "tinker").is_err());
        assert!(set_hat(&d, "main", "wizard").is_err());
        assert!(!file(&d).exists());
    }

    #[test]
    fn the_choices_start_with_automatic() {
        let v = view(Path::new("/nowhere"), "main");
        let labels: Vec<&str> = v["choices"].as_array().unwrap().iter().filter_map(|c| c["label"].as_str()).collect();
        assert_eq!(labels, ["Automatic", "Coding", "Spreadsheets", "Research", "Images & video", "Review"]);
    }
}
