// A made-up app for the bots' tests: settings in memory, every request kept instead of sent, every queue run at once
// (work for later waits until the test moves the clock on), no network and no computer.

use super::{socket, Host, Sent, Work};
use crate::outside::Cut;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Asked {
    pub method: String,
    pub url: String,
    /// The JSON body, or the raw text of a form.
    pub body: Value,
}

#[derive(Default)]
struct Inner {
    cfg: Value,
    tokens: Vec<(String, String)>,
    now: i64,
    asked: Vec<Asked>,
    answers: VecDeque<(u16, Value)>,
    chats: Vec<(String, String)>,
    guests: Vec<(String, String, Value)>,
    open: Vec<String>,
    approved: Vec<(String, bool)>,
    log: String,
    events: Vec<Value>,
    later: Vec<(i64, Work)>,
    n: u8,
}

pub struct Fake {
    i: Mutex<Inner>,
    pub made: Mutex<Vec<String>>,
    pub live: std::sync::atomic::AtomicBool,
}

impl Fake {
    pub fn new(cfg: Value, tokens: &[(&str, &str)]) -> Arc<Fake> {
        Arc::new(Fake {
            i: Mutex::new(Inner { cfg, tokens: tokens.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), now: 1_800_000_000_000, ..Inner::default() }),
            made: Default::default(),
            live: true.into(),
        })
    }
    pub fn take_asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.i.lock().unwrap().asked)
    }
    /// The next request's answer (otherwise {"ok":true,"result":{},"id":"1"}).
    pub fn answer(&self, code: u16, v: Value) {
        self.i.lock().unwrap().answers.push_back((code, v));
    }
    pub fn chats(&self) -> Vec<(String, String)> {
        self.i.lock().unwrap().chats.clone()
    }
    pub fn guests(&self) -> Vec<(String, String, Value)> {
        self.i.lock().unwrap().guests.clone()
    }
    #[allow(dead_code)]
    pub fn finish(&self, id: &str) {
        self.i.lock().unwrap().open.retain(|j| j != id);
    }
    pub fn approved(&self) -> Vec<(String, bool)> {
        self.i.lock().unwrap().approved.clone()
    }
    pub fn logged(&self) -> String {
        self.i.lock().unwrap().log.clone()
    }
    #[allow(dead_code)]
    pub fn events(&self) -> Vec<Value> {
        self.i.lock().unwrap().events.clone()
    }
    pub fn now_ms(&self) -> i64 {
        self.i.lock().unwrap().now
    }
    /// The clock moves on, and work that was waiting for that time runs.
    pub fn later(&self, ms: i64) {
        let due: Vec<Work> = {
            let mut i = self.i.lock().unwrap();
            i.now += ms;
            let now = i.now;
            let (due, keep) = std::mem::take(&mut i.later).into_iter().partition(|w: &(i64, Work)| w.0 <= now);
            i.later = keep;
            due.into_iter().map(|w| w.1).collect()
        };
        due.into_iter().for_each(|f| f());
    }
}

impl Host for Fake {
    fn cfg(&self) -> Value {
        self.i.lock().unwrap().cfg.clone()
    }
    fn token(&self, name: &str) -> String {
        self.i.lock().unwrap().tokens.iter().find(|t| t.0 == name).map(|t| t.1.clone()).unwrap_or_default()
    }
    fn save_token(&self, name: &str, value: &str) -> Result<(), String> {
        let mut i = self.i.lock().unwrap();
        i.tokens.retain(|t| t.0 != name);
        i.tokens.push((name.into(), value.into()));
        Ok(())
    }
    fn save(&self, key: &str, patch: &Value) -> Result<(), String> {
        let mut i = self.i.lock().unwrap();
        if !i.cfg[key].is_object() {
            i.cfg[key] = json!({});
        }
        for (k, v) in patch.as_object().unwrap() {
            let o = i.cfg[key].as_object_mut().unwrap();
            if v.is_null() {
                o.shift_remove(k);
            } else {
                o.insert(k.clone(), v.clone());
            }
        }
        Ok(())
    }
    fn chat(&self, session: &str, text: &str) -> Sent {
        self.i.lock().unwrap().chats.push((session.into(), text.into()));
        Sent { job: Some("j".into()), ..Sent::default() }
    }
    fn guest(&self, session: &str, text: &str, guest: &Value) -> Sent {
        let mut i = self.i.lock().unwrap();
        i.guests.push((session.into(), text.into(), guest.clone()));
        let id = format!("job{}", i.guests.len());
        i.open.push(id.clone());
        Sent { job: Some(id), ..Sent::default() }
    }
    fn stop_jobs(&self, _: &str) -> usize {
        0
    }
    fn job_open(&self, id: &str) -> bool {
        self.i.lock().unwrap().open.iter().any(|j| j == id)
    }
    fn approve(&self, id: &str, allow: bool) -> bool {
        self.i.lock().unwrap().approved.push((id.into(), allow));
        true
    }
    fn emit(&self, ev: Value) {
        self.i.lock().unwrap().events.push(ev);
    }
    fn log(&self, _: &str, text: &str) {
        let l = &mut self.i.lock().unwrap().log;
        l.push_str(text);
        l.push('\n');
    }
    fn now(&self) -> i64 {
        self.i.lock().unwrap().now
    }
    fn live(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn web(&self, method: &str, url: &str, _: &[(String, String)], body: &[u8], _: Duration, _: &Arc<Cut>) -> Result<(u16, Vec<u8>), String> {
        let mut i = self.i.lock().unwrap();
        let body = serde_json::from_slice(body).unwrap_or_else(|_| json!(String::from_utf8_lossy(body)));
        i.asked.push(Asked { method: method.into(), url: url.into(), body });
        let (code, v) = i.answers.pop_front().unwrap_or((200, json!({ "ok": true, "result": {}, "id": "1" })));
        Ok((code, v.to_string().into_bytes()))
    }
    fn connect(&self, _: &str) -> Result<Box<dyn socket::Socket>, String> {
        Err("no network in a test".into())
    }
    fn pause(&self, _: Duration) -> bool {
        true
    }
    fn queue(&self, _: &'static str, after: Duration, f: Work) {
        if after.is_zero() {
            return f();
        }
        let mut i = self.i.lock().unwrap();
        let at = i.now + after.as_millis() as i64;
        i.later.push((at, f));
    }
    /// A connection's own thread isn't started: tests hand it messages themselves.
    fn spawn(&self, _: &str, _: Work) {}
    fn scrub(&self, text: &str) -> String {
        text.replace("Pat Owner", "the owner")
    }
    fn made_dirs(&self) -> Vec<String> {
        self.made.lock().unwrap().clone()
    }
    fn awake(&self, _: bool) {}
    fn random(&self, n: usize) -> Vec<u8> {
        let mut i = self.i.lock().unwrap();
        (0..n)
            .map(|_| {
                i.n = i.n.wrapping_mul(5).wrapping_add(37);
                i.n
            })
            .collect()
    }
}
