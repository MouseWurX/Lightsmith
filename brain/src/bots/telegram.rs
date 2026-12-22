// Telegram (telegram.js; Settings, Connectors, Telegram). Off unless switched on.
//
// The person makes their own bot with Telegram's @BotFather and pastes its token, kept in the locked store. Lightsmith
// asks Telegram for new messages itself, one long request at a time, so no port is opened on this computer.
//
// Only one Telegram account can talk to it: the one that sends the six-digit code shown in Settings within 15 minutes
// (five wrong codes throw it away), or the user ID or @username typed there. Everyone else is ignored without an
// answer. Messages go into a "telegram" chat, like typing them in the app; two more switches, both off, send pictures
// there and let OK cards be answered there. The tools check their own hard limits either way.

use super::{ahead_line, card_text, chunks, form, same, six_digits, Host, Reply};
use crate::js;
use crate::outside::Cut;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const TOKEN_ENV: &str = "BOB_TELEGRAM_TOKEN";
pub const SESSION: &str = "telegram";
pub const PAIR_MINUTES: i64 = 15;
pub const MAX_MISSES: u32 = 5;
/// Fixed here, so a settings file can't send chats anywhere else.
const API: &str = "https://api.telegram.org";
const MAX_TEXT: usize = 4000; // Telegram's limit is 4096
const MAX_PHOTO: u64 = 10 * 1024 * 1024;
const POLL: u64 = 50;
const OUT: &str = "telegram-out";
const PAIRED: &str = "Paired. Lightsmith now answers you here, and only you. Send anything you would type in the app. /stop stops this chat's work.";

/// telegram.js TOKEN_RX: /^\d{5,15}:[A-Za-z0-9_-]{30,60}$/.
pub fn token_ok(t: &str) -> bool {
    let Some((id, rest)) = t.split_once(':') else { return false };
    (5..=15).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit()) && (30..=60).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// telegram.js cleanUsername.
pub fn clean_username(v: Option<&Value>) -> String {
    let s = js::string_or_empty(v);
    let t = js::trim(&s);
    let t = t.strip_prefix('@').unwrap_or(t);
    let ok = (5..=32).contains(&t.len()) && t.starts_with(|c: char| c.is_ascii_alphabetic()) && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    if ok {
        t.to_lowercase()
    } else {
        String::new()
    }
}

/// "Your Telegram account" typed in Settings (ownerPatch): a user ID, or a @username that pairs by its first message
/// and is then kept by its ID.
pub fn owner_patch(v: &str) -> Option<Value> {
    let t = js::trim(v);
    if (5..=15).contains(&t.len()) && t.bytes().all(|c| c.is_ascii_digit()) {
        let n: i64 = t.parse().ok()?;
        return Some(json!({ "ownerId": n, "chatId": n, "ownerName": format!("user {t}"), "ownerUser": null }));
    }
    let u = clean_username(Some(&json!(t)));
    (!u.is_empty()).then(|| json!({ "ownerId": null, "chatId": null, "ownerName": null, "ownerUser": u }))
}

/// "/start 123456", "123456" or "pair 123456" (codeIn).
fn code_in(text: &str) -> Option<&str> {
    let t = js::trim(text);
    let first = t.split_whitespace().next()?;
    let t = if first.eq_ignore_ascii_case("/start") || first.eq_ignore_ascii_case("pair") { t[first.len()..].trim_start() } else { t };
    (t.len() == 6 && t.bytes().all(|c| c.is_ascii_digit())).then_some(t)
}

#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub enabled: bool,
    pub owner: Option<i64>,
    pub owner_name: String,
    pub owner_user: String,
    pub approve: bool,
    pub pictures: bool,
    chat: Option<i64>,
}

fn id_of(v: Option<&Value>) -> Option<i64> {
    js::int_of(v).filter(|n| *n != 0.0 && n.abs() <= 9_007_199_254_740_991.0).map(|n| n as i64)
}

pub fn settings(cfg: &Value) -> Settings {
    let t = cfg.get("telegram").cloned().unwrap_or(Value::Null);
    Settings {
        enabled: t["enabled"] == true,
        owner: id_of(t.get("ownerId")),
        owner_name: js::slice(&js::string_or_empty(t.get("ownerName")), 80),
        owner_user: clean_username(t.get("ownerUser")),
        approve: t["approve"] == true,
        pictures: t["pictures"] == true,
        chat: id_of(t.get("chatId")),
    }
}

#[derive(Default)]
struct State {
    running: bool,
    /// Which start the running loop belongs to: an older one ends by itself.
    turn: u64,
    offset: i64,
    ctrl: Option<Arc<Cut>>,
    replies: HashMap<String, Reply>,
    pair: Option<(String, i64)>,
    pair_locked: bool,
    misses: u32,
    status: String,
    bot: String,
    waits_said: HashSet<String>,
}

pub struct Telegram {
    host: Arc<dyn Host>,
    st: Mutex<State>,
}

impl Telegram {
    pub fn new(host: Arc<dyn Host>) -> Arc<Telegram> {
        Arc::new(Telegram { host, st: Mutex::new(State { status: "off".into(), ..State::default() }) })
    }

    fn token(&self) -> String {
        let t = js::trim(&self.host.token(TOKEN_ENV)).to_string();
        if token_ok(&t) {
            t
        } else {
            String::new()
        }
    }

    fn settings(&self) -> Settings {
        settings(&self.host.cfg())
    }

    fn log(&self, t: &str) {
        self.host.log("telegram", t);
    }

    fn running(&self) -> bool {
        self.st.lock().unwrap().running
    }

    /// Starts or stops the connection to match the settings. Safe to call any time; nothing connects unless the app
    /// started the bots.
    pub fn sync(self: &Arc<Self>) {
        let s = self.settings();
        if s.enabled && !self.token().is_empty() {
            let mut st = self.st.lock().unwrap();
            if !st.running {
                st.status = "starting".into();
                if self.host.live() {
                    st.running = true;
                    st.turn += 1;
                    let (me, turn) = (self.clone(), st.turn);
                    drop(st);
                    self.host.spawn("telegram", Box::new(move || me.run(turn)));
                }
            }
        } else {
            self.stop(if s.enabled { "no token" } else { "off" });
        }
        let now = self.host.now();
        let fresh = {
            let st = self.st.lock().unwrap();
            s.enabled && s.owner.is_none() && !st.pair_locked && st.pair.as_ref().is_none_or(|p| p.1 < now)
        };
        if fresh {
            self.new_code();
        }
        if !s.enabled || s.owner.is_some() {
            self.st.lock().unwrap().pair = None;
        }
    }

    pub fn stop(&self, why: &str) {
        let cut = {
            let mut st = self.st.lock().unwrap();
            st.running = false;
            st.status = why.into();
            st.ctrl.take()
        };
        if let Some(c) = cut {
            c.cut();
        }
    }

    pub fn new_code(&self) {
        let code = six_digits(self.host.as_ref());
        let mut st = self.st.lock().unwrap();
        st.pair_locked = false;
        st.misses = 0;
        st.pair = Some((code, self.host.now() + PAIR_MINUTES * 60_000));
    }

    pub fn drop_code(&self) {
        self.st.lock().unwrap().pair = None;
    }

    fn call(&self, method: &str, body: &Value, cut: Option<Arc<Cut>>) -> Result<Value, String> {
        let wait = 30 + body["timeout"].as_u64().unwrap_or(0);
        self.ask(method, "application/json", body.to_string().as_bytes(), wait, cut)
    }

    /// The token is part of the address, so an error never repeats the address, only Telegram's own words.
    fn ask(&self, method: &str, kind: &str, body: &[u8], seconds: u64, cut: Option<Arc<Cut>>) -> Result<Value, String> {
        let token = self.token();
        if token.is_empty() {
            return Err("no bot token is saved".into());
        }
        let (code, bytes) = self.host.web("POST", &format!("{API}/bot{token}/{method}"), &[("content-type".into(), kind.into())], body, Duration::from_secs(seconds), &cut.unwrap_or_else(Cut::new))?;
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if v["ok"] != true {
            let why = v["description"].as_str().map(str::to_string).unwrap_or_else(|| format!("Telegram said {code}"));
            return Err(js::slice(&why.replace(&token, "..."), 200));
        }
        Ok(v["result"].clone())
    }

    fn mine(&self, turn: u64) -> bool {
        let st = self.st.lock().unwrap();
        st.running && st.turn == turn
    }

    fn run(self: Arc<Self>, turn: u64) {
        match self.call("getMe", &json!({}), None) {
            Ok(me) => self.st.lock().unwrap().bot = me["username"].as_str().map(|u| format!("@{u}")).unwrap_or_default(),
            Err(e) => self.log(&format!("couldn't reach Telegram: {e}")),
        }
        let mut backoff = 5;
        while self.mine(turn) {
            let cut = Cut::new();
            let offset = {
                let mut st = self.st.lock().unwrap();
                st.ctrl = Some(cut.clone());
                st.offset
            };
            match self.call("getUpdates", &json!({ "offset": offset, "timeout": POLL, "allowed_updates": ["message", "callback_query"] }), Some(cut)) {
                Ok(ups) => {
                    if !self.mine(turn) {
                        return;
                    }
                    self.st.lock().unwrap().status = "on".into();
                    backoff = 5;
                    for u in ups.as_array().into_iter().flatten() {
                        {
                            let mut st = self.st.lock().unwrap();
                            st.offset = st.offset.max(u["update_id"].as_i64().unwrap_or(0) + 1);
                        }
                        self.handle(u);
                    }
                }
                Err(e) => {
                    if !self.mine(turn) {
                        return;
                    }
                    self.st.lock().unwrap().status = "retrying".into();
                    self.log(&format!("Telegram didn't answer ({e}); trying again in {backoff} s"));
                    // A stop is seen within a second.
                    for _ in 0..backoff {
                        if !self.host.pause(Duration::from_secs(1)) || !self.mine(turn) {
                            return;
                        }
                    }
                    backoff = (backoff * 2).min(300);
                }
            }
        }
    }

    /// One update. Only the owner's private chat counts; everyone else gets silence.
    pub fn handle(self: &Arc<Self>, u: &Value) {
        let s = self.settings();
        if u["callback_query"].is_object() {
            return self.button(&u["callback_query"], &s);
        }
        let m = &u["message"];
        let from = &m["from"];
        let Some(who) = from["id"].as_i64() else { return };
        if m["chat"]["type"] != "private" || from["is_bot"] == true {
            return;
        }
        let text = js::trim(m["text"].as_str().or(m["caption"].as_str()).unwrap_or("")).to_string();
        let Some(owner) = s.owner else {
            let by_name = !s.owner_user.is_empty() && from["username"].as_str().is_some_and(|n| n.to_lowercase() == s.owner_user);
            if !by_name && !self.code_is_right(&text) {
                return;
            }
            let name = [from["first_name"].as_str(), from["last_name"].as_str()].into_iter().flatten().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" ");
            let name = if name.is_empty() { from["username"].as_str().map(|u| format!("@{u}")).unwrap_or_else(|| "you".into()) } else { name };
            let name = js::slice(&name, 80);
            if let Err(e) = self.host.save("telegram", &json!({ "ownerId": who, "ownerName": name, "chatId": m["chat"]["id"] })) {
                return self.log(&format!("couldn't keep the pairing: {e}"));
            }
            self.drop_code();
            self.log(if by_name { "paired with the account whose username is set in Settings" } else { "paired with a Telegram account" });
            self.host.emit(json!({ "type": "telegram", "paired": true, "name": name }));
            return self.say(PAIRED, None);
        };
        if who != owner {
            return;
        }
        if text.is_empty() {
            return self.say("Only text can be read here for now.", None);
        }
        let first = text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if first == "/start" {
            return self.say("Connected. Send anything you would type in the app. /stop stops this chat's work.", None);
        }
        if first == "/stop" {
            let n = self.host.stop_jobs(SESSION);
            return self.say(&stopped_line(n), None);
        }
        let r = self.host.chat(SESSION, &js::slice(&text, 8000));
        self.log("a message from Telegram");
        if let Some(e) = r.error {
            self.say(&e, None);
        } else if r.job.is_some() && r.ahead > 0 {
            self.say(&ahead_line(r.ahead), None);
        }
    }

    /// The pairing code, tried once per message; after five wrong tries it is thrown away until New code is pressed.
    fn code_is_right(&self, text: &str) -> bool {
        let now = self.host.now();
        let mut st = self.st.lock().unwrap();
        let Some((code, until)) = st.pair.clone() else { return false };
        if until < now || text.is_empty() {
            return false;
        }
        if code_in(text).is_some_and(|c| same(c, &code)) {
            return true;
        }
        st.misses += 1;
        if st.misses >= MAX_MISSES {
            st.pair = None;
            st.pair_locked = true;
            drop(st);
            self.log("pairing code thrown away after 5 wrong tries; press New code to pair");
        }
        false
    }

    /// Allow or Deny on an OK card.
    fn button(&self, q: &Value, s: &Settings) {
        if s.owner.is_none() || q["from"]["id"].as_i64() != s.owner {
            return; // not the owner: no answer at all
        }
        let answer = |t: &str| {
            let _ = self.call("answerCallbackQuery", &json!({ "callback_query_id": q["id"], "text": t }), None);
        };
        let Some((id, allow)) = card_press(q["data"].as_str().unwrap_or("")) else { return answer("") };
        if !s.approve {
            return answer("Answering OK cards on Telegram is off. Answer it in the app.");
        }
        let done = self.host.approve(id, allow);
        self.log(&format!("OK card {} on Telegram{}", if allow { "allowed" } else { "denied" }, if done { "" } else { " (already answered)" }));
        answer(if !done {
            "Already answered"
        } else if allow {
            "Allowed"
        } else {
            "Denied"
        });
        if q["message"]["message_id"].is_i64() {
            let _ = self.call("editMessageReplyMarkup", &json!({ "chat_id": q["message"]["chat"]["id"], "message_id": q["message"]["message_id"], "reply_markup": { "inline_keyboard": [] } }), None);
        }
    }

    fn say(self: &Arc<Self>, text: &str, keys: Option<Value>) {
        let (me, text) = (self.clone(), text.to_string());
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                let Some(chat) = me.settings().chat.filter(|_| me.running()) else { return };
                let pieces = chunks(&text, MAX_TEXT);
                let last = pieces.len().saturating_sub(1);
                for (i, p) in pieces.iter().enumerate() {
                    let mut b = json!({ "chat_id": chat, "text": p });
                    if let Some(k) = keys.as_ref().filter(|_| i == last) {
                        b["reply_markup"] = k.clone();
                    }
                    if let Err(e) = me.call("sendMessage", &b, None) {
                        me.log(&format!("couldn't send to Telegram: {e}"));
                    }
                }
            }),
        );
    }

    fn photo(self: &Arc<Self>, file: &str) {
        let path = std::path::PathBuf::from(file);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ok = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_PHOTO) && [".png", ".jpg", ".jpeg", ".webp"].iter().any(|x| name.to_lowercase().ends_with(x));
        if !ok {
            return self.say(&format!("Made a picture: {name}. It's on the Files page."), None);
        }
        let me = self.clone();
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                let Some(chat) = me.settings().chat.filter(|_| me.running()) else { return };
                let Ok(bytes) = std::fs::read(&path) else { return };
                let (kind, body) = form(me.host.as_ref(), &[("chat_id", None, chat.to_string().as_bytes()), ("photo", Some(&name), &bytes)]);
                if let Err(e) = me.ask("sendPhoto", &kind, &body, 120, None) {
                    me.log(&format!("couldn't send the picture: {e}"));
                }
            }),
        );
    }

    /// Every event the app's window gets passes through here; only the Telegram chat's are used.
    pub fn watch(self: &Arc<Self>, ev: &Value) {
        if ev["sessionId"] != SESSION || !self.running() {
            return;
        }
        let id = ev["turnId"].as_str().unwrap_or("-").to_string();
        let text = ev["text"].as_str().unwrap_or("");
        let with = |f: &mut dyn FnMut(&mut Reply)| f(self.st.lock().unwrap().replies.entry(id.clone()).or_default());
        match ev["type"].as_str().unwrap_or("") {
            "token" => with(&mut |r| r.token(ev)),
            "final" => with(&mut |r| r.picked(ev)),
            "edited" => {
                let done = self.st.lock().unwrap().replies.get_mut(&id).is_some_and(|r| r.edit(ev["before"].as_str().unwrap_or(""), text));
                if !done {
                    self.say(&format!("An earlier message was corrected. It now says:\n{text}"), None);
                }
            }
            "busy-note" | "announce" => self.say(text, None),
            "waiting-line" => {
                if self.st.lock().unwrap().waits_said.insert(js::string(ev.get("id"))) {
                    self.say(text, None);
                }
            }
            "error" => self.say(&format!("That didn't work: {}", js::slice(if text.is_empty() { "something went wrong" } else { text }, 500)), None),
            "image" => {
                let on = self.settings().pictures;
                match ev["file"].as_str().filter(|f| on && !f.is_empty()) {
                    Some(f) => self.photo(f),
                    None => with(&mut |r| r.add(if on { "(Made a picture. It's on the Files page.)" } else { "(Made a picture. It's on the Files page. Turn on \"Send pictures\" for Telegram in Settings to get them here.)" })),
                }
            }
            "video" | "audio" => with(&mut |r| r.add("(Made it. It's on the Files page.)")),
            "approval" => {
                let (words, many) = card_text(ev);
                if !self.settings().approve {
                    return self.say(&format!("This needs your OK, in the app: {words}"), None);
                }
                let more = if many { "\n\nTo pick single steps, answer it in the app." } else { "" };
                let id = js::string(ev.get("id"));
                let keys = json!({ "inline_keyboard": [[{ "text": if many { "Allow the rest of this job" } else { "Allow" }, "callback_data": format!("ok:{id}:1") }, { "text": "Deny", "callback_data": format!("ok:{id}:0") }]] });
                self.say(&format!("This needs your OK: {words}{more}"), Some(keys));
            }
            "done" => {
                let t = self.st.lock().unwrap().replies.remove(&id).map(|r| r.whole()).unwrap_or_default();
                if !t.is_empty() {
                    self.say(&t, None);
                }
            }
            _ => {}
        }
    }

    /// telegramView.
    pub fn view(&self) -> Value {
        let s = self.settings();
        let found = !self.token().is_empty();
        let now = self.host.now();
        let st = self.st.lock().unwrap();
        let pair = st.pair.as_ref().filter(|p| s.enabled && s.owner.is_none() && p.1 > now);
        json!({
            "enabled": s.enabled, "paired": s.owner.is_some(), "pairLocked": st.pair_locked, "ownerName": s.owner_name, "ownerUser": s.owner_user,
            "approve": s.approve, "pictures": s.pictures, "tokenEnv": TOKEN_ENV, "tokenFound": found, "status": st.status, "botName": st.bot,
            "pairCode": pair.map_or("", |p| p.0.as_str()), "pairUntil": pair.map(|p| js::iso_time(p.1 as f64)).unwrap_or_default(),
        })
    }
}

pub fn stopped_line(n: usize) -> String {
    match n {
        0 => "Nothing of yours is running.".into(),
        1 => "Stopped that job.".into(),
        n => format!("Stopped {n} jobs."),
    }
}

/// "ok:<card id>:1" on a card's button: the card and whether it is allowed.
pub fn card_press(data: &str) -> Option<(&str, bool)> {
    let (id, yes) = data.strip_prefix("ok:")?.split_once(':')?;
    let ok = id.len() == 36 && id.bytes().all(|c| c == b'-' || c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    (ok && (yes == "0" || yes == "1")).then_some((id, yes == "1"))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Fake;
    use super::*;

    const TOKEN: &str = "123456:abcdefghijABCDEFGHIJabcdefghijABCDE";

    fn msg(from: i64, text: &str) -> Value {
        json!({ "update_id": 1, "message": { "chat": { "id": from, "type": "private" }, "from": { "id": from, "first_name": "Pat", "username": "Pat_Lee" }, "text": text } })
    }

    fn bot(cfg: Value) -> (Arc<Telegram>, Arc<Fake>) {
        let h = Fake::new(json!({ "telegram": cfg }), &[(TOKEN_ENV, TOKEN)]);
        let t = Telegram::new(h.clone());
        t.sync();
        (t, h)
    }

    fn said(h: &Fake) -> Vec<String> {
        h.take_asked().into_iter().filter(|a| a.url.ends_with("/sendMessage")).map(|a| a.body["text"].as_str().unwrap_or("").to_string()).collect()
    }

    #[test]
    fn only_the_right_code_pairs_and_five_wrong_ones_throw_it_away() {
        let (t, h) = bot(json!({ "enabled": true }));
        let code = t.view()["pairCode"].as_str().unwrap().to_string();
        assert_eq!(code.len(), 6);
        t.handle(&msg(777, "hello"));
        assert!(said(&h).is_empty(), "a stranger hears nothing");
        t.handle(&msg(42, &format!("/start {code}")));
        assert_eq!(h.cfg()["telegram"]["ownerId"], 42);
        assert!(said(&h)[0].starts_with("Paired."));
        assert_eq!((t.view()["paired"].clone(), t.view()["pairCode"].clone()), (json!(true), json!("")));
        t.handle(&msg(777, "do something"));
        assert!(h.chats().is_empty() && said(&h).is_empty(), "only the paired account counts");
        t.handle(&msg(42, "what's the weather"));
        assert_eq!(h.chats(), [("telegram".to_string(), "what's the weather".to_string())]);

        let (t, h) = bot(json!({ "enabled": true }));
        let code = t.view()["pairCode"].as_str().unwrap().to_string();
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..5 {
            t.handle(&msg(9, wrong));
        }
        t.handle(&msg(9, &code));
        assert!(h.cfg()["telegram"].get("ownerId").is_none());
        assert_eq!((t.view()["pairLocked"].clone(), t.view()["pairCode"].clone()), (json!(true), json!("")));
        t.sync();
        assert_eq!(t.view()["pairCode"], "", "it stays locked until New code");
        t.new_code();
        assert_eq!(t.view()["pairCode"].as_str().unwrap().len(), 6);
    }

    #[test]
    fn a_code_runs_out_and_a_username_pairs_by_its_first_message() {
        let (t, h) = bot(json!({ "enabled": true }));
        let code = t.view()["pairCode"].as_str().unwrap().to_string();
        h.later(16 * 60_000);
        t.handle(&msg(42, &code));
        assert!(h.cfg()["telegram"].get("ownerId").is_none());
        let (t, h) = bot(json!({ "enabled": true, "ownerUser": "pat_lee" }));
        t.handle(&msg(42, "hi"));
        assert_eq!(h.cfg()["telegram"]["ownerId"], 42);
    }

    #[test]
    fn a_reply_goes_back_once_it_is_done() {
        let (t, h) = bot(json!({ "enabled": true, "ownerId": 42, "chatId": 42 }));
        let ev = |v: Value| t.watch(&v);
        ev(json!({ "type": "token", "sessionId": "main", "turnId": "a", "text": "not for Telegram" }));
        ev(json!({ "type": "token", "sessionId": "telegram", "turnId": "a", "text": "It is" }));
        ev(json!({ "type": "token", "sessionId": "telegram", "turnId": "a", "text": " 4." }));
        ev(json!({ "type": "final", "sessionId": "telegram", "turnId": "a", "text": "It is 4." }));
        ev(json!({ "type": "image", "sessionId": "telegram", "turnId": "a", "file": "/x/cat.png" }));
        assert!(said(&h).is_empty());
        ev(json!({ "type": "done", "sessionId": "telegram", "turnId": "a" }));
        let s = said(&h);
        assert_eq!(s.len(), 1);
        assert!(s[0].starts_with("It is 4.\n(Made a picture."), "{s:?}");
    }

    #[test]
    fn cards_are_answered_there_only_with_the_switch_on_and_only_by_the_owner() {
        let id = "0b1c2d3e-0000-4000-8000-000000000001";
        let press = |from: i64| json!({ "callback_query": { "id": "q", "from": { "id": from }, "data": format!("ok:{id}:1"), "message": { "message_id": 5, "chat": { "id": from } } } });
        let card = json!({ "type": "approval", "sessionId": "telegram", "turnId": "a", "id": id, "text": "Delete a file", "command": "rm x" });
        let (t, h) = bot(json!({ "enabled": true, "ownerId": 42, "chatId": 42 }));
        t.watch(&card);
        assert!(said(&h)[0].starts_with("This needs your OK, in the app: Delete a file"));
        t.handle(&press(42));
        assert!(h.approved().is_empty());
        let (t, h) = bot(json!({ "enabled": true, "ownerId": 42, "chatId": 42, "approve": true }));
        t.watch(&card);
        let a = h.take_asked().pop().unwrap();
        assert_eq!(a.body["reply_markup"]["inline_keyboard"][0][0]["callback_data"], format!("ok:{id}:1"));
        t.handle(&press(777));
        assert!(h.approved().is_empty(), "someone else's press does nothing");
        t.handle(&press(42));
        assert_eq!(h.approved(), [(id.to_string(), true)]);
    }

    #[test]
    fn the_token_never_shows_in_an_error_or_the_view() {
        let (t, h) = bot(json!({ "enabled": true, "ownerId": 42, "chatId": 42 }));
        h.answer(400, json!({ "ok": false, "description": format!("bad request for bot{TOKEN}") }));
        t.handle(&msg(42, "/start"));
        assert!(!h.logged().contains(TOKEN) && h.logged().contains("bad request"), "{}", h.logged());
        assert!(!t.view().to_string().contains(TOKEN));
    }

    #[test]
    fn typed_accounts_and_codes_are_read_as_written() {
        assert_eq!(owner_patch(" 12345678 ").unwrap()["ownerId"], 12345678);
        assert_eq!(owner_patch("@Some_Body").unwrap()["ownerUser"], "some_body");
        assert!(owner_patch("1abc").is_none() && owner_patch("").is_none());
        assert_eq!((code_in("/start 123456"), code_in("PAIR 123456"), code_in(" 123456 ")), (Some("123456"), Some("123456"), Some("123456")));
        assert!(code_in("12345").is_none() && code_in("call 123456").is_none());
        assert!(card_press("ok:xyz:1").is_none());
    }
}
