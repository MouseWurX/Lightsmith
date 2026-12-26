// The "chat-writes" group (cut-over): the changes a person makes to saved chats and Topics, ported from Bob's Node
// brain. Node holds each chat it has opened in memory and writes the file after a change, so these switch over only
// when Node leaves (PORT.md, "While Node still runs"). Lightsmith keeps no chat in memory: each change reads the file,
// changes it and writes it back, as Node's saveSession writes it.
//
//   POST /api/chat/msg-edit    { sessionId, id, text }  Bob's message gets new words (msg-menu.js changeBob)
//   POST /api/chat/msg-delete  { sessionId, id }        a message goes; yours with Bob's answer (msg-menu.js removeMsg)
//   POST /api/chat/redo        { sessionId, id?, text?, last? }  Try again and Edit (redo.js rewind)
//   POST /api/chat/clear       { sessionId, forGood }   Clear chat (fade-chat.js clearChat)
//   POST /api/chats/delete     { ids }              chats picked in the list go to the Recycle Bin (Lightsmith's own)
//   POST /api/pins             { sessionId, id, pin }   Pin messages (pins.js)
//   POST /api/pin              { kind, id, pinned }     keep a chat or picture from tidying (housekeeping.js pin)
//   POST /api/topics/rename, edit, pin, fade, merge, move, accept   (topics.js through tidy-routes.js)
//
// Fading in delete mode (fade-chat.js sweepAll, every minute in Node) is `sweep_all`, run by the desk's minute timer.
//
// POST /api/topics/forget (housekeeping.rs forget) answers here too, with the other Topics changes.
//
// Saving a chat as a file (GET /api/chats/save) only reads, so it is in group "chats" (chat_export.rs).
//
// /api/chat/try, /api/chat/save-test, /api/chats/share, look and bring-in are in chat_memory/chats.rs.

use crate::agent::chats as saved;
use crate::chats::{self as chats, safe_id, said};
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// msg-menu.js and redo.js MAX_TEXT.
const MAX_TEXT: usize = 20000;
/// redo.js KEEP_VERSIONS, KEEP_SAID, KEEP_CHARS.
const KEEP_VERSIONS: usize = 5;
const KEEP_SAID: usize = 40;
const KEEP_CHARS: usize = 6000;
const OFF: &str = "\"Try again, Edit and Delete\" is off (Settings, How Bob works).";
const OLDER: &str = "That message is in the older part of this chat, which Bob keeps summed up. Only the recent part can be changed.";
const BUSY_LINE: &str = "Bob is still on this chat. Wait until he has finished, or press Stop first.";
/// pins.js MAX_PINS, PIN_CHARS.
const MAX_PINS: usize = 12;
const PIN_CHARS: usize = 2000;
/// topics.js MAX_TOPICS, MAX_NOTE.
const MAX_TOPICS: usize = 400;
const MAX_NOTE: usize = 1500;

fn now() -> f64 {
    js::now_ms()
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// `String(b[k] || dflt)`.
fn str_or(b: &Value, k: &str, dflt: &str) -> String {
    match b.get(k) {
        Some(v) if js::truthy(Some(v)) => js::string(Some(v)),
        _ => dflt.to_string(),
    }
}

/// `String(x)` for a value that may be missing (undefined).
fn js_str(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) => js::string(Some(v)),
    }
}

/// util.js clip: one line of at most n characters.
pub(crate) fn clip(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::string(Some(v)),
    };
    js::slice(js::trim(&js::squash_space(&s)), n)
}

fn redo_on(cfg: &Value) -> bool {
    cfg.get("chatRedo") != Some(&Value::Bool(false))
}

/// redo.js chatBusy (`waiting` and `working`), or with `any` compactChat and clearChat's "any job not done".
pub(crate) fn chat_busy(b: &Brain, session: &str, any: bool) -> bool {
    b.agent.get().is_some_and(|d| d.chat_has(session, if any { None } else { Some(&["waiting", "working"]) }))
}

pub(crate) fn broadcast(b: &Brain, ev: Value) {
    if let Some(d) = b.agent.get() {
        d.broadcast(ev);
    }
}

/// brain-chats.js sessionFile: the id's letters, digits and dashes (not cut at 80, unlike chats.js safeId).
pub(crate) fn session_file(b: &Brain, id: &str) -> PathBuf {
    let clean: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    chats::session_dir(b).join(format!("{clean}.json"))
}

/// Brain.session(id) as read from the file: the recent part of the chat (missing, unreadable or locked: empty). A
/// guest chat's is in the desk's memory.
pub(crate) fn read_session(b: &Brain, id: &str) -> Vec<Value> {
    if chats::is_guest_id(id) {
        return b.agent.get().map(|d| d.guest_held(id).msgs).unwrap_or_default();
    }
    match chats::read_vault_json(&session_file(b, id)) {
        Ok(Some(Value::Array(a))) => a,
        _ => vec![],
    }
}

/// Brain.saveSession(id): stamped, trimmed to historyKeep (by the chat brain's context), written whole. A guest chat
/// is held in memory only.
pub(crate) fn save_session(b: &Brain, cfg: &Value, id: &str, msgs: &mut Vec<Value>) {
    if chats::is_guest_id(id) {
        if let Some(d) = b.agent.get() {
            saved::stamp(msgs, now() as i64, crate::agent::live::new_msg_id);
            d.set_guest(id, crate::agent::live::GuestChat { msgs: msgs.clone(), ..d.guest_held(id) });
        }
        return;
    }
    let keep = saved::history_keep(crate::status::model_for(cfg, "bob").2.unwrap_or(0));
    saved::save_session(&session_file(b, id), &chats::session_dir(b), id, msgs, keep, now() as i64, crate::agent::live::new_msg_id);
}

fn role(m: &Value) -> &str {
    m.get("role").and_then(Value::as_str).unwrap_or("")
}

fn id_is(m: &Value, id: &str) -> bool {
    m.get("id").and_then(Value::as_str).is_some_and(|x| !x.is_empty() && x == id)
}

/// `String(x ?? '').replace(/\r\n/g, '\n')`.
fn squash_crlf(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::string(Some(v)).replace("\r\n", "\n"),
    }
}

fn has_calls(m: &Value) -> bool {
    m.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

fn reply(r: Result<Value, String>, bad: u16) -> Reply {
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(bad, &e),
    }
}

// ---- POST /api/chat/msg-edit and /api/chat/msg-delete (msg-menu.js) ------------------------------------------------

/// msg-menu.js changeBob.
fn change_bob(msgs: &mut [Value], id: &str, text: Option<&Value>, at: f64) -> Result<(String, String, String, Value, Value), String> {
    let Some(msg) = msgs.iter_mut().find(|m| role(m) == "assistant" && id_is(m, id)) else { return Err(OLDER.into()) };
    let before = squash_crlf(msg.get("content"));
    let after = js::slice(js::trim(&squash_crlf(text)), MAX_TEXT);
    if after.is_empty() {
        return Err("A message can't be changed to nothing. Press Delete to take it out instead.".into());
    }
    if after == js::trim(&before) {
        return Err("That message already says that. Nothing changed.".into());
    }
    if msg.get("was").is_none_or(Value::is_null) {
        msg["was"] = json!(before);
    }
    msg["content"] = json!(after);
    msg["edited"] = js::num(at);
    let edits = js::number(msg.get("edits"));
    msg["edits"] = js::num(if js::truthy(msg.get("edits")) { edits + 1.0 } else { 1.0 });
    msg["editedBy"] = json!("you");
    if !js::truthy(msg.get("at")) {
        msg["at"] = js::num(at);
    }
    Ok((js::string(msg.get("id")), before, after, msg["was"].clone(), msg["edits"].clone()))
}

/// msg-menu.js removeMsg: (role, ids removed).
fn remove_msg(msgs: &mut Vec<Value>, id: &str) -> Result<(&'static str, Vec<Value>), String> {
    let at = if id.is_empty() { None } else { msgs.iter().position(|m| (role(m) == "user" || role(m) == "assistant") && m.get("id").and_then(Value::as_str) == Some(id)) };
    let Some(at) = at else { return Err(OLDER.into()) };
    if role(&msgs[at]) == "user" {
        let mut end = at + 1;
        while end < msgs.len() && role(&msgs[end]) != "user" {
            end += 1;
        }
        let gone: Vec<Value> = msgs.drain(at..end).collect();
        return Ok(("user", gone.iter().filter_map(|m| m.get("id").filter(|v| js::truthy(Some(v))).cloned()).collect()));
    }
    if has_calls(&msgs[at]) {
        // The tool call and its result stay together, or the brain can't read the chat: only his words go.
        let m = msgs[at].as_object_mut().unwrap();
        m.insert("content".into(), json!(""));
        for k in ["media", "was", "edited", "edits", "editedBy"] {
            m.shift_remove(k);
        }
        return Ok(("assistant", vec![json!(id)]));
    }
    msgs.remove(at);
    Ok(("assistant", vec![json!(id)]))
}

pub fn msg_edit(b: &Brain, c: &Call) -> Reply {
    msg_menu(b, c, "edit")
}
pub fn msg_delete(b: &Brain, c: &Call) -> Reply {
    msg_menu(b, c, "delete")
}

fn msg_menu(b: &Brain, c: &Call, action: &str) -> Reply {
    let body = body(c);
    let session = str_or(&body, "sessionId", "main");
    let id = str_or(&body, "id", "");
    let cfg = b.cfg();
    if !redo_on(&cfg) {
        return Reply::err(400, OFF);
    }
    if chat_busy(b, &session, false) {
        return Reply::err(400, BUSY_LINE);
    }
    let mut msgs = read_session(b, &session);
    if action == "edit" {
        let text = body.get("text").filter(|t| t.is_string());
        return match change_bob(&mut msgs, &id, text, now()) {
            Err(e) => Reply::err(400, &e),
            Ok((mid, before, after, was, edits)) => {
                save_session(b, &cfg, &session, &mut msgs);
                crate::logbook::log(&cfg, "chat", &format!("you edited Bob's message {mid}"));
                broadcast(b, json!({ "type": "msg-edited", "sessionId": session, "id": mid, "text": after, "before": before, "was": was, "edits": edits, "by": "you" }));
                Reply::ok(json!({ "ok": true, "id": mid, "text": after, "was": was }))
            }
        };
    }
    match remove_msg(&mut msgs, &id) {
        Err(e) => Reply::err(400, &e),
        Ok((who, removed)) => {
            save_session(b, &cfg, &session, &mut msgs);
            crate::logbook::log(&cfg, "chat", &format!("deleted {} ({} gone)", if who == "user" { "your message and Bob's answer" } else { "Bob's message" }, removed.len()));
            broadcast(b, json!({ "type": "rewound", "sessionId": session, "id": id }));
            Reply::ok(json!({ "ok": true, "removed": removed }))
        }
    }
}

// ---- POST /api/chat/redo (redo.js) ---------------------------------------------------------------------------------

/// What the user saw after a message (no tool steps, no hidden notes), kept with the version.
fn spoken_after(list: &[Value]) -> Vec<Value> {
    list.iter()
        .filter(|m| {
            (role(m) == "user" || role(m) == "assistant")
                && !js::truthy(m.get("hidden"))
                && !has_calls(m)
                && (!js::trim(&said(m)).is_empty() || m.get("media").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) || js::truthy(m.get("correction")))
        })
        .take(KEEP_SAID)
        .map(|m| {
            let words = if js::truthy(Some(&json!(said(m)))) { said(m) } else { js::string_or_empty(m.get("correction")) };
            let mut o = json!({ "role": m["role"], "content": js::slice(&words, KEEP_CHARS) });
            if let Some(a) = m.get("media").and_then(Value::as_array).filter(|a| !a.is_empty()) {
                o["media"] = Value::Array(a.iter().take(24).cloned().collect());
            }
            o
        })
        .collect()
}

/// redo.js rewind: (message id, the words, edited).
fn rewind(msgs: &mut Vec<Value>, body: &Value, at_now: f64) -> Result<(usize, String, bool), String> {
    let editing = body.get("text").is_some_and(Value::is_string);
    let by_id = js::truthy(body.get("id"));
    let is_user = |m: &Value| role(m) == "user" && !js::truthy(m.get("forgotten"));
    let at = if editing && by_id {
        let id = js::string(body.get("id"));
        msgs.iter().position(|m| is_user(m) && m.get("id").and_then(Value::as_str) == Some(id.as_str()))
    } else {
        msgs.iter().rposition(is_user)
    };
    let Some(at) = at else {
        return Err(if editing && by_id { "That message is in the older part of this chat, which Bob keeps summed up. Only the recent part can be edited." } else { "There is no message of yours in this chat to answer again." }.into());
    };
    let before = said(&msgs[at]);
    let text = if editing { js::slice(js::trim(&js::string(body.get("text")).replace("\r\n", "\n")), MAX_TEXT) } else { before.clone() };
    if js::trim(&text).is_empty() {
        return Err(if editing { "A message can't be sent empty. Type what you want to say." } else { "That message has no words to answer again." }.into());
    }
    if editing && text == js::trim(&before) {
        return Err("That message already says that. Change the words, or press Try again for a new answer.".into());
    }
    let tail: Vec<Value> = msgs[at + 1..].to_vec();
    let msg = &mut msgs[at];
    let when = [msg.get("edited"), msg.get("at")].into_iter().flatten().find(|v| js::truthy(Some(v))).cloned().unwrap_or_else(|| js::num(at_now));
    let version = json!({ "at": when, "text": before, "said": spoken_after(&tail) });
    let mut versions: Vec<Value> = msg.get("versions").and_then(Value::as_array).cloned().unwrap_or_default();
    versions.push(version);
    let cut = versions.len().saturating_sub(KEEP_VERSIONS);
    msg["versions"] = Value::Array(versions.split_off(cut));
    if editing {
        // Pictures you attached stay attached: their description (after your words) is kept, your words are swapped.
        let rest = js::string_or_empty(msg.get("content"));
        let has_refs = msg.get("refs").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
        let mine = msg.get("text").filter(|t| !t.is_null()).map(|t| js::string(Some(t)));
        let extra = match &mine {
            Some(t) if has_refs && rest.starts_with(t.as_str()) => rest[t.len()..].to_string(),
            _ => String::new(),
        };
        if msg.get("was").is_none_or(Value::is_null) {
            msg["was"] = json!(before);
        }
        msg["content"] = json!(format!("{text}{extra}"));
        if extra.is_empty() {
            msg.as_object_mut().unwrap().shift_remove("text");
        } else {
            msg["text"] = json!(text);
        }
        msg["edited"] = js::num(at_now);
        let edits = js::number(msg.get("edits"));
        msg["edits"] = js::num(if js::truthy(msg.get("edits")) { edits + 1.0 } else { 1.0 });
    }
    if !js::truthy(msg.get("id")) {
        msg["id"] = json!(crate::agent::live::new_msg_id());
    }
    if !js::truthy(msg.get("at")) {
        msg["at"] = js::num(at_now);
    }
    msgs.truncate(at + 1);
    Ok((at, text, editing))
}

pub fn redo(b: &Brain, c: &Call) -> Reply {
    let body = body(c);
    let session = str_or(&body, "sessionId", "main");
    // server.js passes on only an id that is there, `last` when it is true and text when it is words.
    let mut args = Map::new();
    if js::truthy(body.get("id")) {
        args.insert("id".into(), json!(js::string(body.get("id"))));
    }
    if let Some(t) = body.get("text").filter(|t| t.is_string()) {
        args.insert("text".into(), t.clone());
    }
    let cfg = b.cfg();
    if !redo_on(&cfg) {
        return Reply::err(400, OFF);
    }
    if chat_busy(b, &session, false) {
        return Reply::err(400, BUSY_LINE);
    }
    let mut msgs = read_session(b, &session);
    match rewind(&mut msgs, &Value::Object(args), now()) {
        Err(e) => Reply::err(400, &e),
        Ok((at, text, edited)) => {
            let id = msgs[at]["id"].clone();
            let refs = msgs[at].get("refs").filter(|r| js::truthy(Some(r))).cloned().unwrap_or_else(|| json!([]));
            save_session(b, &cfg, &session, &mut msgs);
            crate::logbook::log(&cfg, "chat", &if edited { format!("edited message {} and sent it again", js::string(Some(&id))) } else { format!("Try again on {}", js::string(Some(&id))) });
            broadcast(b, json!({ "type": "rewound", "sessionId": session, "id": id }));
            Reply::ok(json!({ "ok": true, "id": id, "text": text, "refs": refs, "edited": edited }))
        }
    }
}

// ---- POST /api/chat/clear and fading (fade-chat.js) ----------------------------------------------------------------

fn cleared_file(b: &Brain) -> PathBuf {
    crate::people::own_dir(&b.home.data_dir).join("sessions-cleared.json")
}

fn read_cleared(b: &Brain) -> Map<String, Value> {
    chats::read_json_bom(&cleared_file(b)).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// fade-chat.js writeCleared: compact, through a .tmp file.
fn write_cleared(b: &Brain, map: &Map<String, Value>) {
    write_through_tmp(&cleared_file(b), &serde_json::to_string(map).unwrap_or_default());
}

/// `fs.writeFileSync(f + '.tmp', text); fs.renameSync(f + '.tmp', f)` (fade-chat.js, pins.js).
fn write_through_tmp(f: &Path, text: &str) {
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = PathBuf::from(format!("{}.tmp", f.display()));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, f);
    }
}

pub fn clear(b: &Brain, c: &Call) -> Reply {
    let body = body(c);
    let named = ["sessionId", "id", "session"].iter().find_map(|k| body.get(*k).filter(|v| js::truthy(Some(v))));
    let id = safe_id(&named.map(|v| js::string(Some(v))).unwrap_or_else(|| "main".into()));
    let for_good = body.get("forGood") == Some(&Value::Bool(true));
    if for_good && !c.local {
        return Reply::err(403, "Only on this replicant matrix itself.");
    }
    if for_good && named.is_none() {
        return Reply::err(400, "Delete it for good needs the chat named: send { \"sessionId\": \"main\", \"forGood\": true }.");
    }
    if chats::is_guest_id(&id) {
        return Reply::err(400, "A guest chat isn't saved. Start a new one instead.");
    }
    // clearChat
    if id.is_empty() {
        return Reply::err(409, "Which chat? Send its id as sessionId, like { \"sessionId\": \"main\" }.");
    }
    if chat_busy(b, &id, true) {
        return Reply::err(409, "Bob is still on this chat. Wait until he has finished, or press Stop.");
    }
    if !for_good {
        let mut m = read_cleared(b);
        m.insert(id.clone(), js::num(now()));
        write_cleared(b, &m);
    } else {
        for f in chats::chat_files(b, &id) {
            let _ = std::fs::remove_file(f);
        }
        drop_messages(b, &id, None);
        let mut m = read_cleared(b);
        if m.shift_remove(&id).is_some() {
            write_cleared(b, &m);
        }
    }
    crate::logbook::log(&b.cfg(), "chat", &format!("chat {id}: {} (Clear chat, your click)", if for_good { "deleted for good" } else { "cleared from view" }));
    broadcast(b, json!({ "type": "chat-cleared", "sessionId": id }));
    Reply::ok(json!({ "ok": true, "forGood": for_good }))
}

/// POST /api/chats/delete { ids }: whole chats, picked in the chat list, go to the Recycle Bin (the Trash on Mac and
/// Linux) in one go. Lightsmith's own: Bob only clears the open chat. A chat with a job running or waiting stays.
/// { deleted: [id], failed: [{ id, error }] }.
pub fn delete_chats(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Chats can only be deleted on the computer they are on.");
    }
    let cfg = b.cfg();
    crate::vault::note(&cfg);
    if crate::vault::shut(&cfg) {
        return Reply::err(401, chats::LOCKED);
    }
    let body = body(c);
    let mut ids: Vec<String> = Vec::new();
    for v in body.get("ids").and_then(Value::as_array).into_iter().flatten() {
        // Only an id exactly as the list gives it: never another chat's by way of the letters safe_id drops.
        let Some(id) = v.as_str().filter(|s| !s.is_empty() && safe_id(s) == *s) else { return Reply::err(400, "One of those isn't a chat.") };
        if !ids.iter().any(|x| x == id) {
            ids.push(id.to_string());
        }
    }
    if ids.is_empty() {
        return Reply::err(400, "Which chats? Send their ids, like { \"ids\": [\"main\"] }.");
    }
    let mut failed = Vec::new();
    let mut go = Vec::new();
    for id in ids {
        let why = if chats::is_guest_id(&id) {
            "An incognito chat isn't saved."
        } else if chat_busy(b, &id, true) {
            "It is still working. Wait for it to finish, or stop it first."
        } else {
            go.push(id);
            continue;
        };
        failed.push(json!({ "id": id, "error": why }));
    }
    // All the files in one call: on Windows each call starts PowerShell once.
    let files: Vec<PathBuf> = go.iter().flat_map(|id| chats::chat_files(b, id)).collect();
    crate::recycle::recycle(b, &cfg, &files, Some(&[chats::session_dir(b)]));
    let mut deleted = Vec::new();
    let mut cleared = read_cleared(b);
    let mut cleared_changed = false;
    for id in go {
        if !chats::chat_files(b, &id).is_empty() {
            failed.push(json!({ "id": id, "error": "Its files could not be moved to the Recycle Bin." }));
            continue;
        }
        drop_messages(b, &id, None);
        cleared_changed |= cleared.shift_remove(&id).is_some();
        deleted.push(id);
    }
    if cleared_changed {
        write_cleared(b, &cleared);
    }
    if !deleted.is_empty() {
        crate::logbook::log(&cfg, "chat", &format!("{} deleted, to the Recycle Bin (your click): {}", if deleted.len() == 1 { "1 chat".into() } else { format!("{} chats", deleted.len()) }, deleted.join(", ")));
        broadcast(b, json!({ "type": "chats-deleted", "ids": deleted }));
    }
    Reply::ok(json!({ "deleted": deleted, "failed": failed }))
}

/// fade-chat.js fadeOf: (on, minutes, mode is delete).
fn fade_of(cfg: &Value) -> (bool, f64, bool) {
    let f = cfg.get("fadeChat").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
    let n = js::round(js::number(f.get("minutes")));
    let minutes = if n.is_finite() { n.clamp(1.0, 60.0 * 24.0 * 365.0) } else { 60.0 };
    (f.get("on") == Some(&Value::Bool(true)), minutes, f.get("mode").and_then(Value::as_str) == Some("delete"))
}

/// fade-chat.js turnsOf: your message and everything after it up to your next one, with its newest time.
fn turns_of(msgs: Vec<Value>) -> Vec<(Vec<Value>, f64)> {
    let mut turns: Vec<(Vec<Value>, f64)> = Vec::new();
    for m in msgs {
        if role(&m) == "user" || turns.is_empty() {
            turns.push((vec![], 0.0));
        }
        let t = turns.last_mut().unwrap();
        let at = js::number(m.get("at"));
        t.1 = t.1.max(if at.is_nan() { 0.0 } else { at });
        t.0.push(m);
    }
    turns
}

fn add_id(gone: &mut Vec<Value>, m: &Value) {
    if let Some(id) = m.get("id").filter(|v| js::truthy(Some(v))) {
        if !gone.contains(id) {
            gone.push(id.clone());
        }
    }
}

/// fade-chat.js dropOldTurns: turns older than `before` leave the chat; it never starts mid-turn. The ids that went.
fn drop_old_turns(msgs: &mut Vec<Value>, before: f64) -> Vec<Value> {
    let mut gone = Vec::new();
    let mut keep = Vec::new();
    for (t, at) in turns_of(std::mem::take(msgs)) {
        if at != 0.0 && at < before {
            t.iter().for_each(|m| add_id(&mut gone, m));
        } else {
            keep.extend(t);
        }
    }
    while keep.first().is_some_and(|m| role(m) != "user") {
        let m = keep.remove(0);
        add_id(&mut gone, &m);
    }
    *msgs = keep;
    gone
}

/// fade-chat.js sweepChat: one chat's sweep in delete mode. How many messages went.
pub fn sweep_chat(b: &Brain, cfg: &Value, id: &str, at_now: f64) -> usize {
    let (on, minutes, delete) = fade_of(cfg);
    if !on || !delete {
        return 0;
    }
    let before = at_now - minutes * 60e3;
    let mut msgs = read_session(b, id);
    let mut gone = drop_old_turns(&mut msgs, before);
    // Node saves only when an id went (a turn with no ids that went changes only the chat it holds in memory).
    if !gone.is_empty() {
        save_session(b, cfg, id, &mut msgs);
    }
    // The older part: one message each, so it goes by its own time.
    let older = chats::read_older(b, id).unwrap_or_default();
    if !older.is_empty() {
        let old = |m: &Value| {
            let t = js::number(m.get("at"));
            t != 0.0 && !t.is_nan() && t < before
        };
        let keep: Vec<Value> = older.iter().filter(|m| !old(m)).cloned().collect();
        for m in older.iter().filter(|m| old(m)) {
            add_id(&mut gone, m);
        }
        if keep.len() != older.len() {
            let f = chats::older_file(b, id);
            if keep.is_empty() {
                let _ = std::fs::remove_file(&f);
                let _ = std::fs::remove_file(chats::summary_file(b, id));
            } else {
                let _ = crate::vault::save_keeping(&f, &serde_json::to_string(&keep).unwrap_or_default());
            }
        }
    }
    if !gone.is_empty() {
        drop_messages(b, id, Some(&gone));
    }
    gone.len()
}

/// fade-chat.js sweepAll, as server.js runs it every minute: every saved chat Bob isn't working in. A
/// `chat-faded` event goes out when anything went.
pub fn sweep_all(b: &Brain, at_now: f64) -> usize {
    let cfg = b.cfg();
    let (on, _, delete) = fade_of(&cfg);
    if !on || !delete || crate::js::truthy(cfg.get("profileNow")) || !b.may_answer() {
        return 0;
    }
    let mut n = 0;
    for id in chats::chat_ids(b) {
        if b.agent.get().is_some_and(|d| d.chat_has(&id, Some(&[]))) {
            continue;
        }
        n += sweep_chat(b, &cfg, &id, at_now);
    }
    if n > 0 {
        broadcast(b, json!({ "type": "chat-faded" }));
    }
    n
}

// ---- POST /api/pins (pins.js) --------------------------------------------------------------------------------------

fn write_pins(b: &Brain, id: &str, list: &[Value]) {
    let f = chats::pins_file(b, id);
    if list.is_empty() {
        let _ = std::fs::remove_file(f);
        return;
    }
    let _ = crate::saving::save_file(&f, &crate::saving::spaced(&Value::Array(list.to_vec()), 1));
}

pub fn pins(b: &Brain, c: &Call) -> Reply {
    let body = body(c);
    let id = safe_id(&match body.get("sessionId") {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::string(Some(v)),
    });
    let cfg = b.cfg();
    if cfg.get("pinMessages") != Some(&Value::Bool(true)) {
        return Reply::err(409, "Pin messages is off. Switch it on in Settings, How Bob works, 💬 Chat extras.");
    }
    if id.is_empty() || chats::is_guest_id(&id) {
        return Reply::err(400, "Nothing is kept from a guest chat, pins included.");
    }
    let msg_id = str_or(&body, "id", "");
    let mut list = chats::read_pins(&chats::pins_file(b, &id));
    if body.get("pin") == Some(&Value::Bool(false)) {
        list.retain(|p| p.get("id").and_then(Value::as_str) != Some(msg_id.as_str()));
        write_pins(b, &id, &list);
        return Reply::ok(json!({ "pins": list }));
    }
    if list.iter().any(|p| p.get("id").and_then(Value::as_str) == Some(msg_id.as_str())) {
        return Reply::ok(json!({ "pins": list }));
    }
    if list.len() >= MAX_PINS {
        return Reply::err(400, &format!("A chat can have {MAX_PINS} pins. Unpin one first."));
    }
    let msgs = read_session(b, &id);
    let Some(m) = msgs.iter().find(|x| x.get("id").and_then(Value::as_str) == Some(msg_id.as_str()) && (role(x) == "user" || role(x) == "assistant")) else {
        return Reply::err(400, "That message isn't in this chat's saved part any more.");
    };
    let text = js::trim(&said(m)).to_string();
    if text.is_empty() {
        return Reply::err(400, "That message has no words to keep.");
    }
    let at = m.get("at").filter(|v| js::truthy(Some(v))).cloned().unwrap_or_else(|| js::num(now()));
    list.push(json!({ "id": m["id"], "role": m["role"], "at": at, "text": js::slice(&text, PIN_CHARS) }));
    let key = |p: &Value| {
        let n = js::number(p.get("at"));
        if js::truthy(p.get("at")) && !n.is_nan() {
            n
        } else {
            0.0
        }
    };
    list.sort_by(|a, z| key(a).partial_cmp(&key(z)).unwrap_or(std::cmp::Ordering::Equal));
    write_pins(b, &id, &list);
    Reply::ok(json!({ "pins": list }))
}

// ---- Topics (topics.js) and POST /api/pin (housekeeping.js) --------------------------------------------------------

fn topics_file(b: &Brain) -> PathBuf {
    crate::people::own_dir(&b.home.data_dir).join("topics.json")
}

/// topics.js load: { topics, cursors } (anything else in the file is not kept when it is saved again).
pub(crate) fn load_topics(b: &Brain) -> (Vec<Value>, Map<String, Value>) {
    let d = chats::read_plain_json(&topics_file(b)).unwrap_or(Value::Null);
    let topics = d.get("topics").and_then(Value::as_array).cloned().unwrap_or_default();
    let cursors = d.get("cursors").filter(|c| c.is_object() || c.is_array()).map(|c| c.as_object().cloned().unwrap_or_default()).unwrap_or_default();
    (topics, cursors)
}

/// topics.js save: the first 400, compact, through a .part file.
pub(crate) fn save_topics(b: &Brain, topics: &[Value], cursors: &Map<String, Value>) {
    let f = topics_file(b);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let v = json!({ "topics": topics.iter().take(MAX_TOPICS).collect::<Vec<_>>(), "cursors": cursors });
    let part = PathBuf::from(format!("{}.part", f.display()));
    if std::fs::write(&part, crate::saving::compact(&v)).is_ok() {
        let _ = std::fs::rename(&part, &f);
    }
}

fn spans_mut(t: &mut Value) -> &mut Vec<Value> {
    if !t.get("spans").is_some_and(Value::is_array) {
        t["spans"] = json!([]);
    }
    t["spans"].as_array_mut().unwrap()
}

pub(crate) fn msg_ids(s: &Value) -> Vec<Value> {
    s.get("msgIds").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// `[...new Set(list)]`: the first of each value (an object is never the same as another).
pub(crate) fn unique(list: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for v in list {
        if v.is_object() || v.is_array() || !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// topics.js addSpan.
pub(crate) fn add_span(t: &mut Value, session: &Value, ids: &[Value]) {
    let spans = spans_mut(t);
    let i = match spans.iter().position(|s| s.get("session") == Some(session)) {
        Some(i) => i,
        None => {
            spans.push(json!({ "session": session, "msgIds": [] }));
            spans.len() - 1
        }
    };
    let mut all = msg_ids(&spans[i]);
    all.extend(ids.iter().cloned());
    let all = unique(all);
    let cut = all.len().saturating_sub(500);
    spans[i]["msgIds"] = Value::Array(all[cut..].to_vec());
}

/// `t.spans = (t.spans || []).filter((s) => s.msgIds.length)`.
pub(crate) fn drop_empty_spans(t: &mut Value) {
    spans_mut(t).retain(|s| !msg_ids(s).is_empty());
}

/// topics.js dropMessages: a chat's messages out of every topic (all of them, and its cursor, with no ids).
pub(crate) fn drop_messages(b: &Brain, session: &str, ids: Option<&[Value]>) {
    let (mut topics, mut cursors) = load_topics(b);
    for t in topics.iter_mut() {
        if let Some(spans) = t.get_mut("spans").and_then(Value::as_array_mut) {
            for s in spans.iter_mut() {
                if s.get("session").and_then(Value::as_str) == Some(session) {
                    let left: Vec<Value> = match ids {
                        Some(ids) => msg_ids(s).into_iter().filter(|m| !ids.contains(m)).collect(),
                        None => vec![],
                    };
                    s["msgIds"] = Value::Array(left);
                }
            }
        }
        drop_empty_spans(t);
    }
    if ids.is_none() {
        cursors.shift_remove(session);
    }
    save_topics(b, &topics, &cursors);
}

/// topics.js change: one topic changed and saved; the answer is the topic without its meaning vector.
pub(crate) fn change(b: &Brain, id: &str, f: impl FnOnce(&mut Value)) -> Result<Value, String> {
    let (mut topics, cursors) = load_topics(b);
    let Some(t) = topics.iter_mut().find(|x| x.get("id").and_then(Value::as_str) == Some(id)) else { return Err("No such topic.".into()) };
    f(t);
    let mut out = t.clone();
    save_topics(b, &topics, &cursors);
    if let Some(o) = out.as_object_mut() {
        o.shift_remove("vec");
    }
    Ok(out)
}

fn merge(b: &Brain, from: &str, into: &str) -> Result<Value, String> {
    if from == into {
        return Err("Pick two different topics.".into());
    }
    let (mut topics, cursors) = load_topics(b);
    let find = |id: &str, t: &[Value]| t.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(id));
    let (Some(ai), Some(bi)) = (find(from, &topics), find(into, &topics)) else { return Err("No such topic.".into()) };
    let a = topics[ai].clone();
    let t = &mut topics[bi];
    for s in a.get("spans").and_then(Value::as_array).cloned().unwrap_or_default() {
        add_span(t, s.get("session").unwrap_or(&Value::Null), &msg_ids(&s));
    }
    let list = |v: &Value, k: &str| v.get(k).filter(|x| js::truthy(Some(x))).and_then(Value::as_array).cloned().unwrap_or_default();
    let joined = |k: &str, n: usize, t: &Value| {
        let mut all = list(t, k);
        all.extend(list(&a, k));
        unique(all).into_iter().take(n).collect::<Vec<_>>()
    };
    t["pics"] = Value::Array(joined("pics", 40, t));
    t["open"] = Value::Array(joined("open", 10, t));
    let a_note = js::string_or_empty(a.get("note"));
    let b_note = js::string_or_empty(t.get("note"));
    if js::truthy(a.get("note")) && !b_note.contains(a_note.as_str()) {
        t["note"] = json!(js::slice(&format!("{}{a_note}", if js::truthy(t.get("note")) { format!("{b_note}\n\n") } else { String::new() }), MAX_NOTE));
    }
    let seen = |v: &Value| if js::truthy(v.get("lastSeen")) { js::number(v.get("lastSeen")) } else { 0.0 };
    t["lastSeen"] = js::num(seen(&a).max(seen(t)));
    if !js::truthy(t.get("pinned")) {
        match a.get("pinned") {
            Some(p) => t["pinned"] = p.clone(),
            None => {
                t.as_object_mut().unwrap().shift_remove("pinned");
            }
        }
    }
    let mut aliases = list(t, "aliases");
    aliases.push(a.get("name").cloned().unwrap_or(Value::Null));
    aliases.extend(list(&a, "aliases"));
    t["aliases"] = Value::Array(unique(aliases).into_iter().take(20).collect());
    t["vec"] = Value::Null;
    let into_id = t["id"].clone();
    topics.remove(ai);
    save_topics(b, &topics, &cursors);
    Ok(into_id)
}

fn move_message(b: &Brain, session: &str, msg_id: &str, to: &str) -> Result<Value, String> {
    let (mut topics, cursors) = load_topics(b);
    let Some(ti) = topics.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(to)) else { return Err("No such topic.".into()) };
    for t in topics.iter_mut() {
        if let Some(spans) = t.get_mut("spans").and_then(Value::as_array_mut) {
            for s in spans.iter_mut().filter(|s| s.get("session").and_then(Value::as_str) == Some(session)) {
                s["msgIds"] = Value::Array(msg_ids(s).into_iter().filter(|m| m.as_str() != Some(msg_id)).collect());
            }
        }
    }
    for t in topics.iter_mut() {
        drop_empty_spans(t);
    }
    add_span(&mut topics[ti], &json!(session), &[json!(msg_id)]);
    save_topics(b, &topics, &cursors);
    Ok(json!(true))
}

/// housekeeping.js state and pin: housekeeping.json holds pins, kept, lastScan, lastAsk and lastRun.
fn hk_pin(b: &Brain, kind: &str, id: &str, on: bool) -> Result<Value, String> {
    if kind != "chats" && kind != "pictures" {
        return Err("Only chats and pictures can be pinned.".into());
    }
    let file = b.home.data_dir.join("housekeeping.json");
    let s = chats::read_plain_json(&file).unwrap_or(Value::Null);
    let mut pins = json!({ "chats": [], "pictures": [] });
    for (k, v) in s.get("pins").and_then(Value::as_object).cloned().unwrap_or_default() {
        pins[k] = v;
    }
    let num_or_0 = |k: &str| s.get(k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!(0));
    let kept = s.get("kept").filter(|v| js::truthy(Some(v))).cloned().unwrap_or_else(|| json!({}));
    let mut list = unique(pins[kind].as_array().cloned().unwrap_or_default());
    if on {
        if !list.contains(&json!(id)) {
            list.push(json!(id));
        }
    } else {
        list.retain(|x| x.as_str() != Some(id));
    }
    let cut = list.len().saturating_sub(2000);
    pins[kind] = Value::Array(list[cut..].to_vec());
    let st = json!({ "pins": pins, "kept": kept, "lastScan": num_or_0("lastScan"), "lastAsk": num_or_0("lastAsk"), "lastRun": num_or_0("lastRun") });
    let _ = crate::saving::save_json(&file, &st, 1);
    // A pinned chat or picture leaves the items the last scan found (housekeeping.rs).
    if on {
        b.keeper.items.lock().unwrap().retain(|i| !(i.get("kind").and_then(Value::as_str) == Some(kind) && i.get("ref").and_then(Value::as_str) == Some(id)));
    }
    Ok(st["pins"][kind].clone())
}

/// tidy-routes.js: POST /api/topics/* and /api/pin, on this computer only. A topic that isn't there is 409.
pub fn topics_post(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Tidying and topics can only be changed on this replicant matrix itself.");
    }
    let body = body(c);
    let id = str_or(&body, "id", "");
    let units = crate::config::tables()["units"].as_array().cloned().unwrap_or_default();
    let r: Result<Value, String> = match c.path.as_str() {
        "/api/pin" => hk_pin(b, &js_str(body.get("kind")), &js_str(body.get("id")), body.get("pinned") == Some(&Value::Bool(true))).map(|p| json!({ "pins": p })),
        "/api/topics/rename" => change(b, &id, |t| {
            let name = body.get("name").filter(|v| !v.is_null());
            if name.is_some() && !clip(name, 80).is_empty() {
                t["name"] = json!(clip(name, 80));
            }
            if body.get("project").is_some_and(|v| !v.is_null()) {
                t["project"] = json!(clip(body.get("project"), 60));
            }
            t["vec"] = Value::Null;
        }),
        "/api/topics/edit" => change(b, &id, |t| {
            if let Some(n) = body.get("note").filter(|v| !v.is_null()) {
                t["note"] = json!(js::slice(&js::string(Some(n)), MAX_NOTE));
            }
            if body.get("summary").is_some_and(|v| !v.is_null()) {
                t["summary"] = json!(clip(body.get("summary"), 160));
            }
            if let Some(open) = body.get("open").and_then(Value::as_array) {
                t["open"] = Value::Array(open.iter().map(|o| clip(Some(o), 200)).filter(|o| !o.is_empty()).take(10).map(Value::String).collect());
            }
            t["edited"] = json!(true);
            t.as_object_mut().unwrap().shift_remove("suggested");
        }),
        "/api/topics/pin" => change(b, &id, |t| t["pinned"] = json!(body.get("pinned") == Some(&Value::Bool(true)))),
        "/api/topics/fade" => {
            let after = body.get("after").filter(|a| js::truthy(Some(a))).filter(|a| a.get("unit").is_some_and(|u| units.contains(u)));
            let n = after.map(|a| js::number(a.get("n"))).unwrap_or(f64::NAN);
            change(b, &id, |t| {
                t["fade"] = match after {
                    Some(a) if n > 0.0 => json!({ "n": js::num(js::round(n)), "unit": a["unit"] }),
                    _ => Value::Null,
                }
            })
        }
        "/api/topics/merge" => merge(b, &id, &str_or(&body, "into", "")).map(|into| {
            crate::logbook::log(&b.cfg(), "topics", &format!("merged a topic into {}", js::string(Some(&into))));
            json!({ "id": into })
        }),
        "/api/topics/move" => move_message(b, &str_or(&body, "session", ""), &str_or(&body, "msgId", ""), &str_or(&body, "to", "")).map(|ok| json!({ "ok": ok })),
        "/api/topics/accept" => change(b, &id, |t| {
            if let Some(s) = t.get("suggested").filter(|s| js::truthy(Some(s))).cloned() {
                for k in ["note", "summary"] {
                    if let Some(v) = s.get(k).filter(|v| js::truthy(Some(v))) {
                        t[k] = v.clone();
                    }
                }
                t.as_object_mut().unwrap().shift_remove("suggested");
            }
        }),
        "/api/topics/forget" => crate::housekeeping::forget(b, &id, body.get("mode") == Some(&json!("all")), body.get("pictures") == Some(&Value::Bool(true))),
        _ => return Reply::err(404, "not found"),
    };
    reply(r, 409)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_mode_drops_whole_old_turns_and_never_starts_mid_turn() {
        let mut m = vec![
            json!({ "role": "assistant", "content": "hello", "id": "a0", "at": 5 }),
            json!({ "role": "user", "content": "q1", "id": "u1", "at": 10 }),
            json!({ "role": "assistant", "content": "a1", "id": "a1", "at": 20 }),
            json!({ "role": "user", "content": "q2", "id": "u2", "at": 30 }),
            json!({ "role": "assistant", "content": "a2", "id": "a2", "at": 100 }),
            json!({ "role": "user", "content": "no time" }),
        ];
        let gone = drop_old_turns(&mut m, 50.0);
        assert_eq!(gone, vec![json!("a0"), json!("u1"), json!("a1")]);
        assert_eq!(m.len(), 3);
        assert_eq!(m[0]["id"], "u2");
    }

    #[test]
    fn the_sweep_deletes_old_turns_from_both_parts_and_from_topics() {
        let root = std::env::temp_dir().join(format!("ls-fade-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bob = root.join("inn").join("bob");
        let sessions = bob.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        std::fs::write(bob.join("settings.json"), r#"{"fadeChat":{"on":true,"minutes":60,"mode":"delete"}}"#).unwrap();
        let now = 10_000_000_000.0;
        let old = now - 2.0 * 3600e3;
        let new = now - 60e3;
        std::fs::write(sessions.join("a.json"), json!([{ "role": "user", "content": "q1", "id": "u1", "at": old }, { "role": "assistant", "content": "a1", "id": "a1", "at": old }, { "role": "user", "content": "q2", "id": "u2", "at": new }, { "role": "assistant", "content": "a2", "id": "a2", "at": new }]).to_string()).unwrap();
        std::fs::write(sessions.join("a.older.json"), json!([{ "role": "user", "content": "o", "id": "o1", "at": old }]).to_string()).unwrap();
        std::fs::write(sessions.join("a.summary.json"), r#"{"summary":"s"}"#).unwrap();
        std::fs::write(sessions.join("b.json"), json!([{ "role": "user", "content": "kept", "id": "u9", "at": new }]).to_string()).unwrap();
        std::fs::write(bob.join("topics.json"), json!({ "topics": [{ "id": "t", "spans": [{ "session": "a", "msgIds": ["u1", "u2", "o1"] }] }], "cursors": { "a": 2 } }).to_string()).unwrap();
        let mut m = crate::Machine::test();
        m.time_zone = "UTC".into();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), m);
        assert_eq!(sweep_all(&b, now), 3);
        let a: Value = serde_json::from_str(&std::fs::read_to_string(sessions.join("a.json")).unwrap()).unwrap();
        assert_eq!(a.as_array().unwrap().iter().map(|m| m["id"].clone()).collect::<Vec<_>>(), vec![json!("u2"), json!("a2")]);
        assert!(!sessions.join("a.older.json").exists() && !sessions.join("a.summary.json").exists());
        let t: Value = serde_json::from_str(&std::fs::read_to_string(bob.join("topics.json")).unwrap()).unwrap();
        assert_eq!(t, json!({ "topics": [{ "id": "t", "spans": [{ "session": "a", "msgIds": ["u2"] }] }], "cursors": { "a": 2 } }));
        assert_eq!(sweep_all(&b, now), 0, "a second sweep finds nothing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleted_chats_leave_with_all_their_files_and_the_others_stay() {
        let root = std::env::temp_dir().join(format!("ls-delete-chats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bob = root.join("inn").join("bob");
        let sessions = bob.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        let msgs = json!([{ "role": "user", "content": "secret plan", "id": "u1", "at": 5 }]).to_string();
        for f in ["a.json", "a.older.json", "a.summary.json", "a.pins.json", "b.json", "ab.json"] {
            std::fs::write(sessions.join(f), &msgs).unwrap();
        }
        std::fs::write(bob.join("sessions-cleared.json"), r#"{"a":5,"ab":6}"#).unwrap();
        std::fs::write(bob.join("topics.json"), json!({ "topics": [{ "id": "t", "spans": [{ "session": "a", "msgIds": ["u1"] }, { "session": "ab", "msgIds": ["u1"] }] }], "cursors": { "a": 1, "ab": 1 } }).to_string()).unwrap();
        let mut m = crate::Machine::test();
        m.time_zone = "UTC".into();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), m);
        let post = |v: Value| delete_chats(&b, &Call::post("/api/chats/delete", v));

        assert_eq!(post(json!({})).status, 400);
        assert_eq!(post(json!({ "ids": ["../a"] })).status, 400, "an id that isn't exactly a chat's deletes nothing");
        assert_eq!(post(json!({ "ids": ["b", 7] })).status, 400);
        let mut far = Call::post("/api/chats/delete", json!({ "ids": ["a"] }));
        far.local = false;
        assert_eq!(delete_chats(&b, &far).status, 403);
        assert!(sessions.join("a.json").exists() && sessions.join("b.json").exists());

        let r = post(json!({ "ids": ["a", "b", "a", "guest-x1"] }));
        assert_eq!(r.status, 200);
        assert_eq!(chats::chat_ids(&b), vec!["ab".to_string()]);
        assert_eq!(std::fs::read_dir(&sessions).unwrap().count(), 1, "the older part, the summary and the pins go too");
        // In a test the files go to the trash folder in the data folder, whole.
        fn holds(d: &Path, text: &str) -> usize {
            std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { holds(&e.path(), text) } else { usize::from(std::fs::read_to_string(e.path()).is_ok_and(|t| t == text)) }).sum()
        }
        assert_eq!(holds(&root, &msgs), 6, "nothing is lost: five in the trash, one still a chat");
        assert_eq!(read_cleared(&b).keys().collect::<Vec<_>>(), vec!["ab"]);
        let t: Value = serde_json::from_str(&std::fs::read_to_string(bob.join("topics.json")).unwrap()).unwrap();
        assert_eq!(t, json!({ "topics": [{ "id": "t", "spans": [{ "session": "ab", "msgIds": ["u1"] }] }], "cursors": { "ab": 1 } }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clip_squashes_and_cuts() {
        assert_eq!(clip(Some(&json!("  a \n b  ")), 80), "a b");
        assert_eq!(clip(Some(&json!(12)), 1), "1");
        assert_eq!(clip(None, 5), "");
    }
}
