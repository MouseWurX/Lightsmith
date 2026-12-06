//! The window-wide switches the window itself carries out (parity workstream 6): notifications, the tray, the global
//! shortcut and launch at startup. Read aloud and the wake word live on the chat page, which owns the voice.
//!
//! Where each switch is kept:
//! - Notifications ("bob-alerts") and Launch at startup ("autostart"): Lightsmith's own prefs.json, shared with the
//!   settings page (`Ctx::prefs`). Launch at startup is read back from the system at every start.
//! - Keep running in the tray ("tray"), Tray badge ("trayDot"): the brain's GET /api/settings.
//! - Global shortcut ("globalAsk.on", "globalAsk.key"): the brain's GET /api/harness.
//!
//! Settings saving one of the brain's keys (`Ctx::saved`) makes the window read it again.
pub mod alerts;
pub mod hotkey;
pub mod startup;
pub mod tray;

use lightsmith_shell::{Ctx, LocalPrefs, Reply};
use serde_json::{json, Value};
use std::sync::Arc;

/// What the brain says about the switches the window carries out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    pub tray: bool,
    pub badge: bool,
    /// The global shortcut's key, when it is on.
    pub shortcut: Option<String>,
}

impl Wanted {
    /// From GET /api/settings: the tray is on unless switched off (Bob's default), the badge off unless switched on.
    pub fn read_settings(&mut self, v: &Value) {
        self.tray = v.get("tray").and_then(|t| t.as_bool()) != Some(false);
        self.badge = v.get("trayDot").and_then(|t| t.as_bool()) == Some(true);
    }
    /// From GET /api/harness: globalAsk { on, key }.
    pub fn read_harness(&mut self, v: &Value) {
        let g = v.get("globalAsk");
        let on = g.and_then(|g| g.get("on")).and_then(|o| o.as_bool()) == Some(true);
        let key = g.and_then(|g| g.get("key")).and_then(|k| k.as_str()).filter(|k| !k.is_empty()).unwrap_or("CommandOrControl+Shift+Space");
        self.shortcut = on.then(|| key.to_string());
    }
}

/// Which brain reads a saved setting calls for.
pub fn rereads(saved: &[String]) -> (bool, bool) {
    (saved.iter().any(|k| k == "tray" || k == "trayDot"), saved.iter().any(|k| k.starts_with("globalAsk.")))
}

pub struct Desktop {
    prefs: LocalPrefs,
    wake: tray::Wake,
    pub wanted: Wanted,
    /// The brain answered at least once (until then the tray waits, unless the program started hidden).
    known: bool,
    tray: Option<tray::Tray>,
    shortcut: Option<hotkey::Shortcut>,
    shortcut_failed: Option<String>,
    autostart: Option<bool>,
    /// An approval card is waiting (the tray badge).
    waiting: bool,
    pub hidden: bool,
    /// Started with --hidden (Launch at startup): hide once the tray is up.
    start_hidden: bool,
    /// The last problem worth showing under the brain's status in the rail.
    pub note: Option<String>,
}

impl Desktop {
    pub fn new(prefs: LocalPrefs, wake: impl Fn() + Send + Sync + 'static, start_hidden: bool) -> Self {
        Desktop { prefs, wake: Arc::new(wake), wanted: Wanted { tray: true, ..Default::default() }, known: false, tray: None, shortcut: None,
            shortcut_failed: None, autostart: None, waiting: false, hidden: false, start_hidden, note: None }
    }

    /// At start: the system's own answer for Launch at startup, and the brain's switches.
    pub fn start(&mut self, cx: &mut Ctx) {
        match startup::is_on() {
            Ok(on) => { self.autostart = Some(on); let _ = self.prefs.set("autostart", json!(on)); }
            Err(e) => self.note = Some(e),
        }
        self.read(cx, true, true);
    }

    fn read(&self, cx: &mut Ctx, settings: bool, harness: bool) {
        if settings { cx.spawn("app", "desk:settings", |b| b.get("/api/settings")); }
        if harness { cx.spawn("app", "desk:harness", |b| b.get("/api/harness")); }
    }

    /// The brain is back (it may have restarted with other values).
    pub fn connected(&mut self, cx: &mut Ctx) { self.read(cx, true, true); }

    /// Answers to `read`. True when the reply was one of ours.
    pub fn on_reply(&mut self, r: &Reply) -> bool {
        match (r.tag.as_str(), &r.result) {
            ("desk:settings", Ok(v)) => { self.wanted.read_settings(v); self.known = true; true }
            ("desk:harness", Ok(v)) => { self.wanted.read_harness(v); true }
            ("desk:settings" | "desk:harness", Err(_)) => true,
            _ => false,
        }
    }

    /// Every brain event: notifications and the tray badge.
    pub fn on_event(&mut self, ev: &Value, window_active: bool) {
        match ev.get("type").and_then(|t| t.as_str()) {
            Some("approval") => self.waiting = true,
            Some("approval-result") | Some("done") => self.waiting = false,
            _ => {}
        }
        if alerts::wanted(self.prefs.on("bob-alerts", false), window_active && !self.hidden) {
            if let Some((title, text)) = alerts::alert_for(ev) { alerts::show(title, text); }
        }
    }

    /// The window's close button: hide into the tray while it is up, else close.
    pub fn close_requested(&mut self, ctx: &egui::Context) -> bool {
        if self.tray.is_none() { return true; }
        self.hide(ctx);
        false
    }

    fn hide(&mut self, ctx: &egui::Context) { self.hidden = true; ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false)); }

    pub fn show(&mut self, ctx: &egui::Context) {
        self.hidden = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Once a frame. Returns true when you chose Quit in the tray.
    pub fn frame(&mut self, ctx: &egui::Context, cx: &mut Ctx) -> bool {
        let (settings, harness) = rereads(&cx.saved);
        if settings || harness { self.read(cx, settings, harness); }
        self.launch_at_startup();
        // The tray: up while wanted (or while starting hidden, before the brain has said).
        let want_tray = if self.known { self.wanted.tray } else { self.start_hidden };
        if want_tray && self.tray.is_none() {
            let w = self.wake.clone();
            match tray::Tray::start(w, self.wanted.badge && self.waiting) {
                Ok(t) => self.tray = Some(t),
                Err(e) => { self.note = Some(e); self.wanted.tray = false; self.known = true; }
            }
        } else if !want_tray && self.tray.is_some() {
            self.tray = None;
            if self.hidden { self.show(ctx); }
        }
        if self.start_hidden {
            if self.tray.is_some() { self.hide(ctx); }
            if self.tray.is_some() || self.known { self.start_hidden = false; }
        }
        let mut quit = false;
        if let Some(t) = self.tray.as_mut() {
            t.set_badge(self.wanted.badge && self.waiting);
            for a in t.take() {
                match a { tray::TrayAct::Show => self.show(ctx), tray::TrayAct::Quit => quit = true }
            }
        }
        self.global_shortcut(cx);
        quit
    }

    fn launch_at_startup(&mut self) {
        let Some(want) = self.prefs.get("autostart").and_then(|v| v.as_bool()) else { return };
        if self.autostart == Some(want) { return; }
        match startup::set(want) {
            Ok(()) => { self.autostart = Some(want); self.note = None; }
            Err(e) => {
                self.note = Some(format!("Launch at startup: {}", e));
                // Settings shows what the system really has.
                let now = startup::is_on().unwrap_or(false);
                self.autostart = Some(now);
                let _ = self.prefs.set("autostart", json!(now));
            }
        }
    }

    fn global_shortcut(&mut self, cx: &mut Ctx) {
        let want = self.wanted.shortcut.clone();
        if want.is_some() && self.shortcut.is_none() && self.shortcut_failed.is_none() {
            match hotkey::Shortcut::new(self.wake.clone()) { Ok(s) => self.shortcut = Some(s), Err(e) => { self.note = Some(e.clone()); self.shortcut_failed = Some(e); } }
        }
        let Some(s) = self.shortcut.as_mut() else { return };
        if let Err(e) = s.set(want.as_deref()) { self.note = Some(e); self.wanted.shortcut = None; }
        if s.pressed() {
            let port = cx.brain.base.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(7777);
            if let Err(e) = s.open_ask_box(port) { self.note = Some(e); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brain_says_which_switches_are_on() {
        let mut w = Wanted::default();
        w.read_settings(&json!({}));
        assert!(w.tray && !w.badge, "the tray is on unless switched off; the badge off unless switched on");
        w.read_settings(&json!({ "tray": false, "trayDot": true }));
        assert!(!w.tray && w.badge);
        w.read_harness(&json!({ "globalAsk": { "on": false, "key": "Alt+Shift+B" } }));
        assert_eq!(w.shortcut, None);
        w.read_harness(&json!({ "globalAsk": { "on": true, "key": "Alt+Shift+B" } }));
        assert_eq!(w.shortcut.as_deref(), Some("Alt+Shift+B"));
        w.read_harness(&json!({ "globalAsk": { "on": true } }));
        assert_eq!(w.shortcut.as_deref(), Some("CommandOrControl+Shift+Space"));
    }

    #[test]
    fn saving_a_brain_switch_reads_it_again() {
        assert_eq!(rereads(&["trayDot".into()]), (true, false));
        assert_eq!(rereads(&["globalAsk.key".into()]), (false, true));
        assert_eq!(rereads(&["bob-alerts".into(), "theme".into()]), (false, false));
    }

    #[test]
    fn notifications_follow_their_switch_and_the_badge_follows_waiting_cards() {
        let prefs = LocalPrefs::open(None);
        let mut d = Desktop::new(prefs.clone(), || {}, false);
        d.on_event(&json!({ "type": "approval", "id": "a", "text": "Run" }), true);
        assert!(d.waiting);
        d.on_event(&json!({ "type": "approval-result", "id": "a" }), true);
        assert!(!d.waiting);
        d.on_event(&json!({ "type": "approval", "id": "b", "text": "Run" }), true);
        d.on_event(&json!({ "type": "done", "sessionId": "main" }), true);
        assert!(!d.waiting);
        assert!(!prefs.on("bob-alerts", false), "notifications are off until turned on");
    }
}
