//! Game Macros (view "game-macros"): your own spoken macros, wiggle (anti-AFK) and auto-run, for any game.
//!
//! Split out of TACCO so they stand apart from the game's telemetry: this page never reads the game, never connects
//! to its telemetry and never sends game actions. It only presses keys, and only when you say a macro or turn Wiggle
//! or Auto-run on. Everything is off by default. It reuses TACCO's key presser ([`macros::Hands`]), push-to-talk
//! listener ([`listen::Listener`], scope [`Scope::Macros`], with [`listen::NoGame`]) and voice for replies.
//!
//! Settings live in <home>/plugin-data/game-macros/settings.json. On first start, macros typed into TACCO before the
//! split are copied from <home>/plugin-data/star-citizen/settings.json.
use super::copilot::command::Scope;
use super::copilot::{card, captured, data_dir, key_label, keys, listen, macros, mining, muted, pad, voice};
use crate::spec::PageSpec;
use lightsmith_shell::{Ctx, Page};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, setting_row, strong, switch, Kind, Status};
use egui::{RichText, Ui};
use std::path::PathBuf;

/// The push-to-talk key unless you pick another. Mouse button 4, so it doesn't clash with TACCO's mouse button 5.
pub const DEFAULT_PTT: &str = "mouse4";

pub struct GameMacrosView {
    spec: PageSpec,
    data_dir: Option<PathBuf>,
    speaker: Option<voice::Speaker>,
    hands: Option<macros::Hands>,
    listener: Option<listen::Listener>,
    voice_on: bool,
    ptt: String,
    ptt_capture: bool,
    macros_text: String,
    macro_errors: Vec<String>,
}

impl GameMacrosView {
    pub fn new(spec: PageSpec) -> Self {
        GameMacrosView {
            data_dir: data_dir(&spec),
            spec,
            speaker: None,
            hands: None,
            listener: None,
            voice_on: false,
            ptt: DEFAULT_PTT.to_string(),
            ptt_capture: false,
            macros_text: String::new(),
            macro_errors: Vec::new(),
        }
    }

    fn settings_file(&self) -> Option<PathBuf> { self.data_dir.as_ref().map(|d| d.join("settings.json")) }

    fn load_settings(&mut self) {
        let read = |f: PathBuf| std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        match self.settings_file().and_then(read) {
            Some(v) => {
                let text = |k: &str| v.get(k).and_then(serde_json::Value::as_str).map(str::to_string);
                if let Some(c) = v.get("voice").and_then(serde_json::Value::as_bool) { self.voice_on = c; }
                if let Some(k) = text("push_to_talk").filter(|k| keys::parse(k).is_some()) { self.ptt = k; }
                if let Some(m) = text("macros") { self.macros_text = m; }
            }
            None => {
                // First start: bring over the macros typed into TACCO before the split.
                let old = self.data_dir.as_ref().and_then(|d| d.parent()).map(|p| p.join("star-citizen").join("settings.json")).and_then(read);
                if let Some(m) = old.as_ref().and_then(|v| v.get("macros")).and_then(serde_json::Value::as_str) {
                    self.macros_text = m.to_string();
                    self.save_settings();
                }
            }
        }
    }

    fn save_settings(&self) {
        let Some(f) = self.settings_file() else { return };
        let v = serde_json::json!({ "voice": self.voice_on, "push_to_talk": self.ptt.trim(), "macros": self.macros_text });
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(f, v.to_string());
    }

    fn say_fn(&self) -> macros::Say {
        let line = self.speaker.as_ref().map(voice::Speaker::sender);
        Box::new(move |text: &str| {
            if let Some(l) = &line {
                let _ = l.send(super::copilot::callouts::Callout { t: 0, rule: "command".into(), key: format!("command:{text}"), text: text.to_string(), priority: 6 });
            }
        })
    }

    fn reparse(&mut self) {
        let (m, errors) = macros::parse_macros(&self.macros_text);
        self.macro_errors = errors;
        if let Some(l) = &self.listener {
            if let Ok(mut s) = l.setup.lock() { s.macros = m; }
        }
    }

    fn start_listening(&mut self, cx: &Ctx) {
        let (Some(hands), Some(key)) = (&self.hands, keys::parse(&self.ptt)) else { return };
        let say = self.say_fn();
        let (m, _) = macros::parse_macros(&self.macros_text);
        self.listener = Some(listen::Listener::start(
            keys::System,
            listen::SystemEars::new(voice::Where::new(cx.brain.base.clone())),
            listen::NoGame,
            hands.sender(),
            move |t| say(t),
            cx.waker(),
            listen::Setup { key, macros: m, mining: mining::Table::default(), scope: Scope::Macros },
        ));
    }

    fn voice_card(&mut self, ui: &mut Ui, cx: &Ctx) {
        let ready = cfg!(windows);
        card(ui, |ui| {
            if setting_row(ui, "Voice",
                "Hold the push-to-talk key, say a macro's phrase, \"wiggle on\", \"auto run on\", \"auto walk on\" or \"stop\", then let go. Uses the speech-to-text set up in Settings, Voice.",
                |ui| ui.add_enabled_ui(ready, |ui| switch(ui, &mut self.voice_on).changed()).inner) {
                self.save_settings();
                if self.voice_on { self.start_listening(cx); } else { self.listener = None; }
            }
            if self.ptt_capture {
                match ui.input(|i| captured(&i.events)) {
                    Some(Some(k)) => {
                        self.ptt = k;
                        self.ptt_capture = false;
                        self.save_settings();
                        if let (Some(l), Some(k)) = (&self.listener, keys::parse(&self.ptt)) {
                            if let Ok(mut s) = l.setup.lock() { s.key = k; }
                        }
                    }
                    Some(None) => self.ptt_capture = false,
                    None => ui.ctx().request_repaint(),
                }
            }
            let capturing = self.ptt_capture;
            let shown = key_label(&self.ptt);
            setting_row(ui, "Push-to-talk button",
                "Hold it to speak, then let go. Any key or mouse button except left and right click; mouse button 4 unless you change it, so it doesn't clash with TACCO.",
                |ui| {
                    if capturing {
                        if button(ui, Kind::Secondary, Some("close"), "Cancel").clicked() { self.ptt_capture = false; }
                        ui.label(RichText::new("Press a key or mouse button").size(BODY).color(widgets::theme(ui).text));
                    } else {
                        if button(ui, Kind::Secondary, None, "Change").clicked() { self.ptt_capture = true; }
                        ui.label(RichText::new(&shown).size(BODY).color(widgets::theme(ui).text));
                    }
                });
            pad(ui, |ui| {
                if !ready { muted(ui, keys::UNAVAILABLE); }
                if let Some(l) = &self.listener {
                    let h = l.heard();
                    if h.listening { badge(ui, Status::Busy, "Listening"); } else { badge(ui, Status::Ok, &format!("Ready. Hold {} to speak.", self.ptt.trim())); }
                    if let Some(w) = &h.words { muted(ui, &format!("Heard \"{w}\". {}", h.result.clone().unwrap_or_default())); }
                    if let Some(p) = &h.problem { badge(ui, Status::Warn, "Not heard"); muted(ui, p); }
                }
            });
        });
    }

    fn keys_card(&mut self, ui: &mut Ui) {
        let ready = cfg!(windows);
        let st = self.hands.as_ref().map(macros::Hands::state).unwrap_or_default();
        card(ui, |ui| {
            let mut wiggle = st.wiggle;
            if setting_row(ui, "Wiggle",
                "Taps strafe left then right about once a minute, so the game doesn't log you out while you are away. Off by default. Say \"wiggle on\" or \"wiggle off\".",
                |ui| ui.add_enabled_ui(ready, |ui| switch(ui, &mut wiggle).changed()).inner) {
                if let Some(h) = &self.hands { h.send(macros::Job::Wiggle(wiggle)); }
            }
            let mut running = st.auto_run.is_some();
            if setting_row(ui, "Auto-run",
                "Holds forward and sprint to cross long distances; pressing back yourself stops it. Off by default. Say \"auto run on\", \"auto walk on\" (no sprint) or \"stop\".",
                |ui| ui.add_enabled_ui(ready, |ui| switch(ui, &mut running).changed()).inner) {
                if let Some(h) = &self.hands { h.send(macros::Job::AutoRun(running.then_some(true))); }
            }
            pad(ui, |ui| {
                let t = widgets::theme(ui);
                if let Some(b) = &st.busy { badge(ui, Status::Busy, b); }
                if let Some(p) = &st.problem { badge(ui, Status::Warn, "A key press failed"); muted(ui, p); }
                ui.add_space(SPACE[1]);
                ui.label(strong("Macros", SUBTITLE).color(t.text));
                muted(ui, "One per line, \"phrase: steps\". Steps: press KEY, hold KEY MS, down KEY, up KEY, wait MS. Saying the phrase runs it. Example: open up: press f, wait 300, hold w 2000");
                if ui.add(egui::TextEdit::multiline(&mut self.macros_text).desired_rows(4).desired_width(f32::INFINITY).hint_text("open up: press f, wait 300, hold w 2000")).lost_focus() {
                    self.reparse();
                    self.save_settings();
                }
                if !self.macro_errors.is_empty() {
                    badge(ui, Status::Warn, &format!("{} lines skipped", self.macro_errors.len()));
                    for e in self.macro_errors.iter().take(5) { muted(ui, e); }
                }
            });
        });
    }
}

impl Page for GameMacrosView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }
    fn start(&mut self, cx: &mut Ctx) {
        self.load_settings();
        self.speaker = Some(voice::Speaker::start(voice::System::new(voice::Where::new(cx.brain.base.clone())), cx.waker()));
        let say = self.say_fn();
        // No speed reading: this page never reads the game, so the speed limiter isn't here.
        self.hands = Some(macros::Hands::start(keys::System, || None, say, cx.waker(), macros::Limiter::default()));
        self.reparse();
        if self.voice_on { self.start_listening(cx); }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        egui::ScrollArea::vertical().id_salt("game-macros").auto_shrink([false, false]).show(ui, |ui| {
            let t = widgets::theme(ui);
            ui.add_space(SPACE[3]);
            ui.label(strong(self.spec.title, TITLE).color(t.text));
            ui.add_space(SPACE[0]);
            ui.label(RichText::new("Your own spoken macros, wiggle and auto-run. It presses keys only when you say a macro or turn Wiggle or Auto-run on. It never reads the game or its telemetry, and everything stays on this computer.").size(BODY).color(t.muted));
            ui.add_space(SPACE[3]);
            self.voice_card(ui, cx);
            ui.add_space(SPACE[2]);
            self.keys_card(ui);
            ui.add_space(SPACE[3]);
            ui.label(RichText::new("Game Macros is an independent tool, not endorsed or supported by any game's publisher.").size(CAPTION).color(t.muted));
            ui.add_space(SPACE[3]);
        });
    }
}
