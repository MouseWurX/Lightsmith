//! Who is at the computer: the lock screen over the whole window while the passcode lock is closed, Switch user in the
//! rail, and the look that notices either changed (the lock can close by itself after a while without use).
use lightsmith_shell::Ctx;
use lightsmith_ui::panels::Request;
use lightsmith_ui::people::{LockScreen, SwitchUser};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Whose replies these are (Ctx::spawn's page).
pub const ID: &str = "door";
/// How often a window with the passcode lock on asks whether it is still open.
const LOOK: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Door {
    /// GET /api/everyday/profiles.
    who: Value,
    shut: Option<LockScreen>,
    switch: Option<SwitchUser>,
    lock_now: bool,
    looked: Option<Instant>,
    /// Something to say once the lock screen is gone (a reset set the encrypted chats aside).
    said: Option<String>,
}

/// Asks who is in. A shut lock answers too, and the window then shows its lock screen.
pub fn look(cx: &Ctx) { cx.spawn(ID, "who", |b| b.get("/api/everyday/profiles").and_then(|v| if v.get("current").is_some() { Ok(v) } else { Err("no answer".into()) })); }

fn run(cx: &Ctx, out: Vec<Request>) {
    for r in out {
        cx.spawn(ID, r.what.clone(), move |b| if r.method == "GET" { b.get(&r.route) } else { b.post(&r.route, &r.body) });
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }

impl Door {
    pub fn is_shut(&self) -> bool { self.shut.is_some() }

    pub fn set_shut(&mut self, shut: bool) {
        self.shut = shut.then(LockScreen::default);
        self.switch = None;
        self.who = Value::Null;
    }

    /// An answer. True when someone else is in now, so the pages must start new.
    pub fn answer(&mut self, tag: &str, r: Result<Value, String>, cx: &Ctx) -> bool {
        if tag == "who" {
            let Ok(v) = r else { return false };
            let other = !self.who.is_null() && self.who["current"] != v["current"];
            self.who = v;
            return other;
        }
        let r = r.map(|v| (200, v));
        if let Some(l) = self.shut.as_mut() {
            l.answer(tag, r);
            if l.after.is_some() { self.said = l.after.take(); }
            return false;
        }
        let Some(s) = self.switch.as_mut() else { return false };
        s.answer(tag, r);
        let switched = s.switched.take();
        if s.closed { self.switch = None; }
        match switched {
            // No view: the lock closed, for the owner's passcode. The next call to the brain says so.
            Some(Value::Null) => { look(cx); false }
            Some(v) => { self.who = v; true }
            None => false,
        }
    }

    /// The rail's words for who is in, when people share this computer or it has a passcode lock.
    pub fn entry(&self) -> Option<String> {
        if self.who["on"] == json!(true) {
            let name = if self.who["current"] == json!("main") { text(&self.who, "ownerName") } else { text(&self.who, "currentName") };
            return Some(name.to_string());
        }
        (self.who["lockOn"] == json!(true)).then(|| "Lock now".into())
    }
    fn people(&self) -> bool { self.who["on"] == json!(true) }
    pub fn entry_icon(&self) -> &'static str { if self.people() { "user" } else { "lock" } }
    pub fn entry_help(&self) -> &'static str { if self.people() { "Switch user" } else { "Ask for the passcode again" } }

    pub fn press(&mut self) { if self.people() { self.switch = Some(SwitchUser::open(self.who.clone())); } else { self.lock_now = true; } }

    pub fn show(&mut self, ctx: &egui::Context, cx: &Ctx) {
        if self.said.as_deref().is_some_and(|t| lightsmith_ui::people::notice(ctx, "Passcode reset", t)) { self.said = None; }
        if std::mem::take(&mut self.lock_now) { cx.spawn(ID, "locked", |b| b.post("/api/lock/now", &json!({})).and_then(|_| b.get("/api/everyday/profiles"))); }
        if let Some(s) = self.switch.as_mut() {
            s.show(ctx);
            run(cx, std::mem::take(&mut s.out));
            if s.closed { self.switch = None; }
        }
        if self.who["lockOn"] == json!(true) {
            if self.looked.is_none_or(|t| t.elapsed() >= LOOK) { self.looked = Some(Instant::now()); look(cx); }
            ctx.request_repaint_after(LOOK);
        }
    }

    pub fn lock_screen(&mut self, ui: &mut egui::Ui, cx: &Ctx) {
        let Some(l) = self.shut.as_mut() else { return };
        l.show(ui);
        run(cx, std::mem::take(&mut l.out));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(current: &str, lock: bool) -> Value { json!({ "on": true, "ownerName": "Pat", "current": current, "currentName": "Sam", "lockOn": lock, "list": [] }) }

    #[test]
    fn the_pages_start_new_only_when_someone_else_is_in() {
        let (cx, _rx) = Ctx::new(lightsmith_shell::Brain::new(1), || {});
        let mut d = Door::default();
        assert!(d.entry().is_none());
        assert!(!d.answer("who", Ok(who("main", false)), &cx), "the first look");
        assert_eq!(d.entry().as_deref(), Some("Pat"));
        assert!(!d.answer("who", Err("busy".into()), &cx));
        assert!(!d.answer("who", Ok(who("main", false)), &cx));
        assert!(d.answer("who", Ok(who("aaaaaaaaaaaa", false)), &cx), "switched somewhere else");
        assert_eq!(d.entry().as_deref(), Some("Sam"));
        d.press();
        assert!(d.answer("switch", Ok(json!({ "ok": true, "view": who("main", false) })), &cx));
        assert!(d.switch.is_none());
        d.press();
        assert!(!d.answer("switch", Ok(json!({ "lock": true })), &cx), "the lock screen comes instead");
        d.set_shut(true);
        assert!(d.is_shut() && d.entry().is_none());
    }

    #[test]
    fn with_only_a_passcode_lock_the_rail_offers_to_close_it() {
        let (cx, _rx) = Ctx::new(lightsmith_shell::Brain::new(1), || {});
        let mut d = Door::default();
        d.answer("who", Ok(json!({ "on": false, "current": "main", "lockOn": true })), &cx);
        assert_eq!((d.entry().as_deref(), d.entry_icon()), (Some("Lock now"), "lock"));
    }
}
