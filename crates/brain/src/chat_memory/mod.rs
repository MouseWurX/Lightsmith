// Slice 9 of the Rust brain: the chat and memory routes that change things, ported from Bob's Node brain in a module
// of their own (see MAP.md beside this file and docs/handoffs/chat-memory-routes.md).
//
//   kit.rs     group "kit-writes": saved prompts, the reference shelf, Bob's own tools and how-tos
//   memory.rs  group "memory-writes": the memory file from Settings, Memory sources, recall for the phone, the digest
//   chats.rs   group "chat-writes": Fade and Amnesia mode, Try from here, Save as a test, share, bring in chats
//   lessons.rs group "chat-writes": Save as a lesson

pub mod chats;
pub mod kit;
pub mod lessons;
pub mod memory;

use crate::{Brain, Call};
use serde_json::{json, Value};

/// The request's JSON body as an object (anything else is an empty one).
pub(crate) fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// brain.log: a line in the logbook.
pub(crate) fn log(b: &Brain, kind: &str, text: &str) {
    crate::logbook::log(&b.cfg(), kind, text);
}

/// tools.js today: YYYY-MM-DD in Bob's time zone (the computer's own when none is set) at `ms`.
pub(crate) fn today(b: &Brain, cfg: &Value, ms: f64) -> String {
    let zone = cfg.get("timeZone").and_then(Value::as_str).unwrap_or("");
    let off = crate::agent::zone_offset(zone, Some(&b.machine), ms as i64).unwrap_or_else(|_| (b.machine.local_offset)(ms as i64));
    let l = crate::days::split(ms as i64, off);
    crate::days::ymd(&l)
}

#[cfg(test)]
mod tests;
