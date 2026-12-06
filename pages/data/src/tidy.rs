//! Tidy up (Bob's public/tidy.js on GET /api/hk, POST /api/hk/scan, /api/hk/tidy, /api/pin): what hasn't come up for
//! longer than your cleanup rules, each with Tidy or Keep. Everything tidied goes to the Recycle Bin (or the
//! system's trash), so it can be restored; pinned chats and pictures are never offered.
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub kind: String,
    pub label: String,
    pub detail: String,
    pub bytes: u64,
    /// What the brain suggests ("delete", "summarize", "forget").
    pub def: String,
    pub actions: Vec<String>,
    /// The chat or picture behind it, for Pin.
    pub id: String,
}

pub fn items(v: &Value) -> Vec<Item> {
    let s = |i: &Value, k: &str| i.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    v.get("items").and_then(|i| i.as_array()).into_iter().flatten().map(|i| Item {
        key: s(i, "key"), kind: s(i, "kind"), label: s(i, "label"), detail: s(i, "detail"),
        bytes: i.get("bytes").and_then(|b| b.as_u64()).unwrap_or(0), def: s(i, "def"),
        actions: i.get("actions").and_then(|a| a.as_array()).into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect(),
        id: s(i, "ref"),
    }).filter(|i| !i.key.is_empty()).collect()
}

/// Group headings, in the order Bob showed them.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "chats" => "Chats", "pictures" => "Images and video", "sounds" => "Audio", "tasks" => "Finished tasks", "logs" => "Logs",
        "topics" => "Projects set to fade", "spare" => "Duplicate copies", "folders" => "Files in your added folders", other => other,
    }
}

pub fn action_label(a: &str) -> &str {
    match a { "summarize" => "Summarize, then move to the trash", "delete" => "Move to the trash", "forget" => "Remove the chat, keep its summary", "keep" => "Keep", other => other }
}

/// What will happen to each item: its suggested action, until you pick another or Keep.
#[derive(Default)]
pub struct Picks(pub HashMap<String, String>);

impl Picks {
    pub fn of<'a>(&'a self, i: &'a Item) -> &'a str { self.0.get(&i.key).map(|s| s.as_str()).unwrap_or(&i.def) }
    pub fn set(&mut self, key: &str, action: &str) { self.0.insert(key.into(), action.into()); }
    pub fn keep_all(&mut self, items: &[Item]) { for i in items { self.set(&i.key, "keep"); } }
    /// (how many will be tidied, how many bytes).
    pub fn tally(&self, items: &[Item]) -> (usize, u64) {
        items.iter().filter(|i| self.of(i) != "keep").fold((0, 0), |(n, b), i| (n + 1, b + i.bytes))
    }
    /// POST /api/hk/tidy's body: every item with its action (Keep included, so the brain asks again later).
    pub fn body(&self, items: &[Item]) -> Value {
        json!({ "choices": items.iter().map(|i| json!({ "key": i.key, "action": self.of(i) })).collect::<Vec<_>>() })
    }
}

/// POST /api/pin's body: never ask about this chat or picture again.
pub fn pin_body(i: &Item) -> Option<Value> {
    if i.id.is_empty() || !(i.kind == "chats" || i.kind == "pictures") { return None; }
    Some(json!({ "kind": if i.kind == "chats" { "chats" } else { "pictures" }, "id": i.id, "pinned": true }))
}

/// The line after a tidy: how many were tidied, kept, and why any failed.
pub fn result_line(v: &Value) -> String {
    let rs = v.get("results").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    let done = rs.iter().filter(|x| x.get("done").and_then(|d| d.as_str()).is_some_and(|d| d != "kept")).count();
    let kept = rs.iter().filter(|x| x.get("done").and_then(|d| d.as_str()) == Some("kept")).count();
    let bad: Vec<&str> = rs.iter().filter_map(|x| x.get("error").and_then(|e| e.as_str())).collect();
    let mut out = format!("{} tidied{}.", done, if kept > 0 { format!(", {} kept", kept) } else { String::new() });
    if !bad.is_empty() { out.push_str(&format!(" {} could not be tidied: {}.", bad.len(), bad.join("; "))); }
    out.push_str(" Tidied items are in the trash, and the activity log lists them.");
    out
}

/// Bytes as people read them.
pub fn size(b: u64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 { v /= 1024.0; u += 1; }
    if u == 0 { format!("{} bytes", b) } else { format!("{:.1} {}", v, units[u]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Item> {
        items(&json!({ "items": [
            { "key": "c:1", "kind": "chats", "label": "Trip plans", "bytes": 2048, "def": "summarize", "actions": ["summarize", "delete", "forget"], "ref": "chat-1" },
            { "key": "p:1", "kind": "pictures", "label": "dragon.png", "bytes": 1048576, "def": "delete", "actions": ["delete"], "ref": "dragon.png" },
            { "key": "l:1", "kind": "logs", "label": "old.log", "bytes": 10, "def": "delete", "actions": ["delete"] },
            { "kind": "logs" }
        ] }))
    }

    #[test]
    fn every_item_starts_on_its_suggestion_and_keep_is_sent_too() {
        let it = sample();
        assert_eq!(it.len(), 3, "an item without a key is dropped");
        let mut p = Picks::default();
        assert_eq!(p.tally(&it), (3, 2048 + 1048576 + 10));
        p.set("p:1", "keep");
        p.set("c:1", "forget");
        assert_eq!(p.tally(&it), (2, 2058));
        assert_eq!(p.body(&it), json!({ "choices": [{ "key": "c:1", "action": "forget" }, { "key": "p:1", "action": "keep" }, { "key": "l:1", "action": "delete" }] }));
        p.keep_all(&it);
        assert_eq!(p.tally(&it), (0, 0));
    }

    #[test]
    fn only_chats_and_pictures_can_be_pinned() {
        let it = sample();
        assert_eq!(pin_body(&it[0]), Some(json!({ "kind": "chats", "id": "chat-1", "pinned": true })));
        assert_eq!(pin_body(&it[1]).unwrap()["kind"], "pictures");
        assert_eq!(pin_body(&it[2]), None);
    }

    #[test]
    fn the_result_line_counts_and_names_failures() {
        let v = json!({ "results": [{ "key": "a", "done": "deleted" }, { "key": "b", "done": "kept" }, { "key": "c", "error": "file in use" }] });
        assert_eq!(result_line(&v), "1 tidied, 1 kept. 1 could not be tidied: file in use. Tidied items are in the trash, and the activity log lists them.");
        assert_eq!(size(10), "10 bytes");
        assert_eq!(size(1536), "1.5 KB");
    }
}
