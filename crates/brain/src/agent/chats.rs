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

/// Rough tokens in a message: its words and its tool calls, three characters a token (the loop's own guess, flow.rs).
pub fn tokens_of(m: &Value) -> usize {
    let mut chars = js::string_or_empty(m.get("content")).chars().count();
    if let Some(calls) = m.get("tool_calls").filter(|c| !c.is_null()) {
        chars += calls.to_string().chars().count();
    }
    // The turn note a message keeps (flow.rs NOTE).
    chars += m.get(super::flow::NOTE).and_then(Value::as_str).map_or(0, |n| n.chars().count());
    // Reasoning a reply keeps for the rest of its job (Models handoff 202), which may go back with it.
    chars += m.get("reasoning_content").and_then(Value::as_str).map_or(0, |r| r.chars().count());
    // A picture sent to the brain counts about 800 tokens (brain-words.js fitContext).
    let pics = m.get("images").and_then(Value::as_array).map_or(0, Vec::len);
    chars / 3 + 4 + pics * 800
}

/// Rough tokens in a run of messages.
pub fn tokens(msgs: &[Value]) -> usize {
    msgs.iter().map(tokens_of).sum()
}

/// How much a saved chat may hold before its oldest messages go, and how far one trim cuts back. Lightsmith's own
/// rule, not Bob's: Bob cut one or two messages off the front every turn once a chat was full, which changed the start
/// of the prompt every turn and made the engine read the whole chat again (its prompt cache matches from the front).
/// Here the chat grows a quarter past `keep` messages, or to three fifths of the chat memory, and then the oldest
/// exchanges go in one chunk, back to `keep` messages and two fifths of the memory. The brain never sees fewer
/// messages than Bob's rule gives it while the memory has room, and the start of the prompt changes once per chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    /// Messages kept after a trim (historyKeep).
    pub keep: usize,
    /// The chat memory, in tokens (the Size setting, or what the engine loaded the brain with).
    pub ctx: usize,
}

impl Fit {
    /// For a chat brain holding `ctx` tokens: historyKeep's count, and the memory itself.
    pub fn for_ctx(ctx: usize) -> Fit {
        Fit { keep: history_keep(ctx as i64), ctx }
    }
    /// Messages the chat may reach before a trim.
    pub fn most(&self) -> usize {
        self.keep + self.keep / 4
    }
    /// Tokens the chat may reach before a trim.
    pub fn high(&self) -> usize {
        self.ctx * 3 / 5
    }
    /// Tokens a trim cuts back to.
    pub fn low(&self) -> usize {
        self.ctx * 2 / 5
    }
}

/// The first message a trim keeps: the earliest user message from which the chat is within `count` messages and
/// `budget` tokens, else the last user message (the turn itself stays whole here). `from` is where to start looking.
pub fn cut_point(msgs: &[Value], from: usize, count: usize, budget: usize) -> usize {
    let last_user = msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0).max(from);
    let mut tail: Vec<usize> = vec![0; msgs.len() + 1];
    for i in (0..msgs.len()).rev() {
        tail[i] = tail[i + 1] + tokens_of(&msgs[i]);
    }
    (from..last_user).find(|&c| msgs[c]["role"] == "user" && msgs.len() - c <= count && tail[c] <= budget).unwrap_or(last_user)
}

/// Lightsmith's trim (see `Fit`): nothing goes until the chat passes `fit.most()` messages or `fit.high()` tokens;
/// then the oldest exchanges go in one chunk, down to `fit.keep` messages and `fit.low()` tokens. `cut` messages at the
/// front go first whatever the size (the turn already left them out to fit the memory, flow.rs). Bob's own rules
/// still apply after that: a turn longer than the whole window keeps its question and what was said, and the chat
/// starts with the user's message.
pub fn trim_chunked(msgs: &mut Vec<Value>, fit: &Fit, cut: usize) -> Vec<Value> {
    let mut dropped: Vec<Value> = msgs.drain(..cut.min(msgs.len())).collect();
    if msgs.len() > fit.most() || tokens(msgs) > fit.high() {
        let at = cut_point(msgs, 0, fit.keep, fit.low());
        dropped.extend(msgs.drain(..at));
    }
    dropped.extend(trim(msgs, fit.most()));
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
    let keep = older_of(dropped);
    if keep.is_empty() {
        return;
    }
    // A locked older file (Lock my chats and memory) opens with the key held; with none it is left as it is.
    let Ok(text) = crate::chats::read_vault_text(file) else { return };
    let mut all: Vec<Value> = text.and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
    all.extend(keep);
    let cut = all.len().saturating_sub(5000);
    let _ = crate::vault::save_keeping(file, &serde_json::to_string(&all[cut..]).unwrap_or_default());
}

/// What keepOlder keeps of the messages that left: the spoken ones, shortened to 6000 characters each.
pub fn older_of(dropped: &[Value]) -> Vec<Value> {
    dropped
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
        .collect()
}

/// brain-chats.js saveSession: every user and assistant message gets an id and a time (stampMessages), the chat keeps
/// its last `keep` messages (the older ones go to its older file), pictures stay on the shelf (`images` goes), and the
/// file is written in one go, compact. `file` is the chat's own file (sessionFile, whose id is not cut at 80).
pub fn save_session(file: &Path, sessions: &Path, session: &str, msgs: &mut Vec<Value>, keep: usize, now: i64, new_id: fn() -> String) {
    stamp(msgs, now, new_id);
    drop_thinking(msgs);
    let dropped = trim(msgs, keep);
    write_saved(file, sessions, session, msgs, &dropped);
}

/// The chat brain's save after a turn: as `save_session`, with Lightsmith's chunked trim (`trim_chunked`).
pub fn save_turn(file: &Path, sessions: &Path, session: &str, msgs: &mut Vec<Value>, fit: &Fit, cut: usize, now: i64, new_id: fn() -> String) {
    stamp(msgs, now, new_id);
    drop_thinking(msgs);
    let dropped = trim_chunked(msgs, fit, cut);
    write_saved(file, sessions, session, msgs, &dropped);
}

/// Models handoff 202: reasoning goes back only within the job that wrote it (request.rs thinking_kept), so a saved
/// chat doesn't keep it, and it doesn't count against the chat's room once the job is over.
pub fn drop_thinking(msgs: &mut [Value]) {
    for m in msgs.iter_mut() {
        if let Some(o) = m.as_object_mut() {
            o.remove("reasoning_content");
        }
    }
}

fn write_saved(file: &Path, sessions: &Path, session: &str, msgs: &mut [Value], dropped: &[Value]) {
    if !dropped.is_empty() {
        keep_older(&older_file(sessions, session), dropped);
    }
    for m in msgs.iter_mut() {
        if let Some(o) = m.as_object_mut() {
            o.remove("images");
        }
    }
    // A locked chat (Lock my chats and memory) stays locked; one no key held opens isn't written over.
    if let Ok(bytes) = crate::vault::bytes_keeping(file, &serde_json::to_string(msgs).unwrap_or_default()) {
        let _ = crate::vault::save_bytes(file, &bytes);
    }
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
    fn reasoning_counts_in_the_job_and_is_not_kept_after_it() {
        let mut m = vec![json!({ "role": "assistant", "content": "ok", "reasoning_content": "x".repeat(300) })];
        assert!(tokens(&m) >= 100);
        drop_thinking(&mut m);
        assert!(m[0].get("reasoning_content").is_none());
    }

    #[test]
    fn a_full_chat_is_cut_back_in_one_chunk_not_a_message_a_turn() {
        let fit = Fit::for_ctx(32768);
        assert_eq!((fit.keep, fit.most()), (40, 50));
        // Up to 50 messages nothing goes, so the start of the chat (and the engine's cache) stays the same.
        let mut m = chat(49);
        assert!(trim_chunked(&mut m, &fit, 0).is_empty());
        assert_eq!(m.len(), 49);
        // Past it, the oldest go in one go, back to 40 or fewer, starting with the user.
        let mut m = chat(51);
        let dropped = trim_chunked(&mut m, &fit, 0);
        assert_eq!(dropped.len(), 12);
        assert_eq!(m.len(), 39);
        assert_eq!(m[0]["content"], "m12");
        // The next few turns add to the end and leave the front alone.
        m.extend(chat(8).into_iter().map(|mut x| {
            x["content"] = json!("new");
            x
        }));
        assert!(trim_chunked(&mut m, &fit, 0).is_empty());
        assert_eq!(m[0]["content"], "m12");
    }

    #[test]
    fn a_chat_too_big_for_the_memory_drops_its_oldest_exchanges_to_two_fifths() {
        let fit = Fit::for_ctx(32768);
        let big = "word ".repeat(600); // about 1000 tokens
        let mut m: Vec<Value> = (0..30).map(|i| json!({ "role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("{i} {big}") })).collect();
        assert!(tokens(&m) > fit.high());
        let dropped = trim_chunked(&mut m, &fit, 0);
        assert!(tokens(&m) <= fit.low(), "{} tokens left", tokens(&m));
        assert!(tokens(&m) + 1100 > fit.low(), "cut no deeper than needed");
        assert_eq!(m[0]["role"], "user");
        assert_eq!(dropped.len() + m.len(), 30);
    }

    #[test]
    fn what_the_turn_left_out_goes_first() {
        let fit = Fit::for_ctx(32768);
        let mut m = chat(10);
        let dropped = trim_chunked(&mut m, &fit, 4);
        assert_eq!(dropped.len(), 4);
        assert_eq!(m[0]["content"], "m4");
    }

    #[test]
    fn the_cut_keeps_the_last_ask_when_nothing_else_fits() {
        let m = vec![json!({ "role": "user", "content": "a" }), json!({ "role": "assistant", "content": "b" }), json!({ "role": "user", "content": "x".repeat(3000) })];
        assert_eq!(cut_point(&m, 0, 100, 10), 2);
        assert_eq!(cut_point(&m, 0, 100, 10_000), 0);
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
