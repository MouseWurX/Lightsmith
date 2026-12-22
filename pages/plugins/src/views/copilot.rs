//! TACCO, the Star Citizen co-pilot (view "sc-copilot"): spoken callouts from the game's telemetry.
//!
//! The game (Windows) runs a local telemetry server once a line in its user.cfg turns it on. Reading it changes
//! nothing in the game; only Voice commands press keys (speed limiter, target cycling) or send game actions, and they
//! are off until you turn them on. Macros, wiggle and auto-run live in the Game Macros plugin (`gamemacros.rs`), which
//! never reads the game.
//! - `feed`: the readings ([`feed::Telemetry`]), frames, and the [`feed::Replay`] of a recording in JSON lines.
//! - `live`: finding the game's server in Game.log, reading its gRPC stream, and recording sessions for replay.
//! - `callouts`: layer 1, rules with cooldowns, hysteresis, a quiet start and de-duplication, on the CPU.
//! - `speak`: numbers and units in words.
//! - `user_cfg`: adding and undoing the telemetry lines in the game's user.cfg.
//! - `voice`: callouts and replies spoken through the brain's voice.
//! - `listen`, `command`: push-to-talk, speech-to-text, and the words that make a command.
//! - `macros`, `keys`: keypresses (the speed limiter and target cycling here; macros, wiggle and auto-run for Game
//!   Macros) and key names.
//! - `mining`: what a mining scan's RS number means (ore and rock count), typed or said.
//! - `strings`, `zipread`: the StarStrings customizer, built on the game's own text from Data.p4k.
//!
//! Everything is off by default. Tests use recorded or made-up frames, never the real game.
//!
//! Some ideas (cooldowns, quiet start, de-duplication, speakable numbers, fake telemetry and replay for tests) are
//! adapted from ShipBit's open-source voice-assistant core, https://github.com/ShipBit/wingman-ai (GPL-3.0). The code
//! here is our own.
use crate::spec::PageSpec;
use lightsmith_shell::{Ctx, Page};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, badge, setting_row, strong, switch, Kind, Status};
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod callouts;
pub mod command;
pub mod dash;
pub mod feed;
pub mod keys;
pub mod listen;
pub mod live;
pub mod macros;
pub mod mining;
pub mod screen;
pub mod speak;
pub mod strings;
pub mod target;
pub mod user_cfg;
pub mod voice;
pub mod zipread;

use callouts::{Callout, Callouts, Rule, Settings};
use feed::{Feed, Replay, Telemetry};

/// Callouts kept in the log.
const LOG_LINES: usize = 200;
/// Largest recording read, in bytes (an hour at 20 updates a second is well under this).
const MAX_RECORDING: u64 = 256 * 1024 * 1024;

/// What the playback thread tells the page.
#[derive(Debug)]
pub enum Msg {
    Loaded { frames: usize, errors: Vec<String> },
    Update { t: u64, state: Box<Telemetry>, said: Vec<Callout>, quiet: bool },
    Failed(String),
    Done { stopped: bool },
    /// The live reader's connection changed.
    Live(live::Link),
    /// The live session was recorded here.
    Recorded(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
enum Playback { Idle, Loading, Playing, Finished, Stopped, Failed(String) }

/// A replay or live session running on its own thread. Dropping it stops the thread.
struct Run { stop: Arc<AtomicBool>, rx: Receiver<Msg>, live: bool }

impl Drop for Run {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

pub struct CopilotView {
    spec: PageSpec,
    rules: Vec<Rule>,
    settings: Settings,
    rule_errors: Vec<String>,
    /// The Callouts switch, shared with the playback thread. Off by default.
    speak: Arc<AtomicBool>,
    callouts_on: bool,
    path: String,
    run: Option<Run>,
    playback: Playback,
    frames: usize,
    bad_lines: Vec<String>,
    state: Telemetry,
    t: u64,
    quiet: bool,
    log: VecDeque<Callout>,
    cfg_note: Option<(Status, String)>,
    names: live::decode::Names,
    /// The live connection while reading the game.
    link: Option<live::Link>,
    /// The game's install folder (holding LIVE, PTU, ...).
    game_dir: String,
    /// The telemetry passphrase you pasted from the game's Options (game 5.0 and later). Empty: the one TACCO wrote
    /// into user.cfg is used.
    passphrase: String,
    /// Shown while the passphrase field shows the text instead of dots.
    passphrase_shown: bool,
    /// Record live sessions for replay. Off by default.
    record: bool,
    /// This plugin's own data folder, kept across updates: <home>/plugin-data/<id>. None in tests.
    data_dir: Option<PathBuf>,
    /// Reads callouts aloud while Callouts is on.
    speaker: Option<voice::Speaker>,
    /// Keypresses: macros, wiggle, auto-run, the speed limiter.
    hands: Option<macros::Hands>,
    /// Listens for voice commands while Voice commands is on.
    listener: Option<listen::Listener>,
    /// Voice commands switch. Off by default.
    commands_on: bool,
    /// Push-to-talk key, by name.
    ptt: String,
    /// Waiting for you to press the new push-to-talk key or button.
    ptt_capture: bool,
    limiter_up: String,
    limiter_down: String,
    /// The game's cycle-target keys.
    cycle_hostile: String,
    cycle_friendly: String,
    cycle_attacker: String,
    /// Your macros, one per line.
    /// Macros typed into TACCO before they moved to Game Macros, kept in settings.json so Game Macros can take them
    /// over; not used here.
    old_macros: String,
    /// The ship's speed now, written by the reading thread.
    speed_now: Arc<std::sync::Mutex<Option<f64>>>,
    commands_note: Option<(Status, String)>,
    /// Where speech (reading aloud and hearing commands) runs: this computer's Lightsmith, or another's.
    speech_at: Option<voice::Where>,
    /// Another computer for speech, as typed; empty for this one.
    speech_host: String,
    speech_note: Option<String>,
    /// RS numbers per ore: the plugin's, with newer ones from StarStrings laid over them.
    mining: mining::Table,
    rs_text: String,
    rs_answer: Option<String>,
    /// The StarStrings customizer: the channel it builds for and the areas picked.
    strings_channel: String,
    picks: strings::Picks,
    strings_job: Option<Receiver<Result<StringsDone, String>>>,
    strings_busy: &'static str,
    strings_note: Option<(Status, String)>,
    /// The second-screen dashboard: what it shows, its server while on, where it shows ("off", "monitor", "home",
    /// or "device:<name>@<tailscale address>"), the Tailscale devices to pick from, and this computer's Tailscale name.
    board: Arc<dash::Board>,
    dash: Option<dash::Server>,
    dash_screen: String,
    devices: Vec<dash::Device>,
    ts_name: Option<String>,
    dash_note: Option<(Status, String)>,
}

/// What a StarStrings job came back with.
enum StringsDone { Installed(strings::Report), Restored(String) }

/// The push-to-talk key unless you pick another: the side button most mice have, which the game leaves unbound.
pub const DEFAULT_PTT: &str = "mouse5";

impl CopilotView {
    pub fn new(spec: PageSpec) -> Self {
        let (rules, settings, rule_errors) = callouts::load(&spec.data);
        CopilotView {
            rules,
            settings,
            rule_errors,
            speak: Arc::new(AtomicBool::new(false)),
            callouts_on: false,
            path: String::new(),
            run: None,
            playback: Playback::Idle,
            frames: 0,
            bad_lines: Vec::new(),
            state: Telemetry::default(),
            t: 0,
            quiet: false,
            log: VecDeque::new(),
            cfg_note: None,
            names: live::decode::Names::from_data(&spec.data),
            link: None,
            game_dir: live::discover::DEFAULT_GAME_DIR.to_string(),
            passphrase: String::new(),
            passphrase_shown: false,
            record: false,
            data_dir: data_dir(&spec),
            speaker: None,
            hands: None,
            listener: None,
            commands_on: false,
            ptt: DEFAULT_PTT.to_string(),
            ptt_capture: false,
            limiter_up: "mwheel_up".to_string(),
            limiter_down: "mwheel_down".to_string(),
            cycle_hostile: "5".to_string(),
            cycle_friendly: "6".to_string(),
            cycle_attacker: "4".to_string(),
            old_macros: String::new(),
            speed_now: Arc::new(std::sync::Mutex::new(None)),
            commands_note: None,
            speech_at: None,
            speech_host: String::new(),
            speech_note: None,
            mining: mining::Table::from_data(&spec.data),
            rs_text: String::new(),
            rs_answer: None,
            strings_channel: "LIVE".to_string(),
            picks: strings::Picks::default(),
            strings_job: None,
            strings_busy: "",
            strings_note: None,
            board: dash::Board::new(),
            dash: None,
            dash_screen: "off".to_string(),
            devices: Vec::new(),
            ts_name: None,
            dash_note: None,
            spec,
        }
    }

    /// Answers an RS number as if typed in the mining card (also used for pictures of the page).
    pub fn ask_rs(&mut self, text: &str) {
        self.rs_text = text.to_string();
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        self.rs_answer = digits.parse::<u32>().ok().filter(|n| *n > 0).map(|n| self.mining.say(n));
    }

    fn settings_file(&self) -> Option<PathBuf> { self.data_dir.as_ref().map(|d| d.join("settings.json")) }

    fn load_settings(&mut self) {
        let Some(v) = self.settings_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return };
        if let Some(d) = v.get("game_dir").and_then(serde_json::Value::as_str).filter(|d| !d.trim().is_empty()) { self.game_dir = d.to_string(); }
        if let Some(r) = v.get("record").and_then(serde_json::Value::as_bool) { self.record = r; }
        if let Some(c) = v.get("callouts").and_then(serde_json::Value::as_bool) {
            self.callouts_on = c;
            self.speak.store(c, Ordering::Relaxed);
        }
        let text = |k: &str| v.get(k).and_then(serde_json::Value::as_str).map(str::to_string);
        if let Some(c) = v.get("commands").and_then(serde_json::Value::as_bool) { self.commands_on = c; }
        if let Some(k) = text("push_to_talk").filter(|k| keys::parse(k).is_some()) { self.ptt = k; }
        if let Some(k) = text("limiter_up").filter(|k| keys::parse(k).is_some()) { self.limiter_up = k; }
        if let Some(k) = text("limiter_down").filter(|k| keys::parse(k).is_some()) { self.limiter_down = k; }
        if let Some(k) = text("cycle_hostile").filter(|k| keys::parse(k).is_some()) { self.cycle_hostile = k; }
        if let Some(k) = text("cycle_friendly").filter(|k| keys::parse(k).is_some()) { self.cycle_friendly = k; }
        if let Some(k) = text("cycle_attacker").filter(|k| keys::parse(k).is_some()) { self.cycle_attacker = k; }
        if let Some(m) = text("macros") { self.old_macros = m; }
        if let Some(p) = text("telemetry_passphrase") { self.passphrase = p; }
        if let Some(h) = text("speech_on") { self.speech_host = h; }
        if let Some(c) = text("strings_channel").filter(|c| live::discover::CHANNELS.contains(&c.as_str())) { self.strings_channel = c; }
        if let Some(off) = v.get("strings_off") { self.picks = strings::Picks::from_json(off); }
        if let Some(d) = text("dashboard_screen") { self.dash_screen = d; }
    }

    fn save_settings(&self) {
        let Some(f) = self.settings_file() else { return };
        let v = serde_json::json!({
            "game_dir": self.game_dir.trim(), "record": self.record, "callouts": self.callouts_on, "commands": self.commands_on,
            "push_to_talk": self.ptt.trim(), "limiter_up": self.limiter_up.trim(), "limiter_down": self.limiter_down.trim(),
            "cycle_hostile": self.cycle_hostile.trim(), "cycle_friendly": self.cycle_friendly.trim(), "cycle_attacker": self.cycle_attacker.trim(), "macros": self.old_macros, "speech_on": self.speech_host.trim(),
            "telemetry_passphrase": self.passphrase.trim(),
            "strings_channel": self.strings_channel, "strings_off": self.picks.to_json(), "dashboard_screen": self.dash_screen,
        });
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(f, v.to_string());
    }

    fn recordings_dir(&self) -> Option<PathBuf> { self.data_dir.as_ref().map(|d| d.join("recordings")) }

    fn game_path(&self) -> PathBuf { PathBuf::from(self.game_dir.trim().trim_matches('"')) }

    /// The passphrase you pasted, if any.
    fn pasted_passphrase(&self) -> Option<String> { Some(self.passphrase.trim().to_string()).filter(|p| !p.is_empty()) }

    /// user.cfg files that TACCO turned telemetry on in before game 5.0 have no passphrase: add one, so the game and
    /// TACCO agree on it after the next game start. Nothing else in the file changes.
    fn add_missing_passphrase(&mut self) {
        if !cfg!(windows) || self.pasted_passphrase().is_some() { return; }
        let mut added = false;
        for f in user_cfg::channel_files(&self.game_path()) {
            if std::fs::read_to_string(&f).is_ok_and(|t| user_cfg::needs_passphrase(&t)) {
                match user_cfg::turn_on_with(&f, self.commands_on) {
                    Ok(c) => added |= c,
                    Err(e) => { self.cfg_note = Some((Status::Bad, format!("{}: {e}", f.display()))); return; }
                }
            }
        }
        if added {
            self.cfg_note = Some((Status::Warn, "Star Citizen 5.0 asks for a telemetry passphrase: TACCO added one to user.cfg. Restart the game once to use it.".into()));
        }
    }

    fn start_live(&mut self, cx: &Ctx) {
        self.add_missing_passphrase();
        let passphrase = self.pasted_passphrase();
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let engine = Callouts::new(self.rules.clone(), self.settings);
        let record_to = if self.record { self.recordings_dir().map(|d| live::next_recording(&d)) } else { None };
        let (speak, halt, wake, names, source) = (self.speak.clone(), stop.clone(), cx.waker(), self.names.clone(), live::Source::Game(self.game_path()));
        let voice = self.voice_line();
        let speed = self.speed_now.clone();
        let board = Some(self.board.clone());
        std::thread::spawn(move || {
            live::run(live::Run { source, passphrase, names, record_to, speak: &speak, voice, speed: Some(speed), board, stop: &halt, tx: &tx, wake: &wake }, engine);
        });
        self.run = Some(Run { stop, rx, live: true });
        self.link = Some(live::Link::Connecting(String::new()));
        self.playback = Playback::Idle;
        self.state = Telemetry::default();
        self.t = 0;
        self.quiet = false;
    }

    fn start_replay(&mut self, cx: &Ctx) {
        let path = PathBuf::from(self.path.trim().trim_matches('"'));
        self.link = None;
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let engine = Callouts::new(self.rules.clone(), self.settings);
        let (speak, halt, wake) = (self.speak.clone(), stop.clone(), cx.waker());
        let voice = self.voice_line();
        std::thread::spawn(move || {
            let sent = match read_recording(&path) {
                Ok(text) => {
                    let mut replay = Replay::parse(&text);
                    let _ = tx.send(Msg::Loaded { frames: replay.len(), errors: std::mem::take(&mut replay.errors) });
                    wake();
                    play(&mut replay, engine, &speak, voice.as_ref(), &halt, &tx, &wake)
                }
                Err(e) => tx.send(Msg::Failed(e)).is_ok(),
            };
            if sent { wake(); }
        });
        self.run = Some(Run { stop, rx, live: false });
        self.playback = Playback::Loading;
        self.state = Telemetry::default();
        self.frames = 0;
        self.bad_lines.clear();
        self.t = 0;
        self.quiet = false;
    }

    /// Takes in what the playback thread sent since the last frame.
    fn drain(&mut self) {
        let Some(run) = &self.run else { return };
        let mut finished = false;
        loop {
            match run.rx.try_recv() {
                Ok(Msg::Loaded { frames, errors }) => {
                    self.frames = frames;
                    self.bad_lines = errors;
                    self.playback = Playback::Playing;
                }
                Ok(Msg::Update { t, state, said, quiet }) => {
                    self.t = t;
                    self.state = *state;
                    self.quiet = quiet;
                    for c in said {
                        self.log.push_front(c);
                    }
                    self.log.truncate(LOG_LINES);
                }
                Ok(Msg::Failed(e)) => {
                    self.playback = Playback::Failed(e);
                    finished = true;
                }
                Ok(Msg::Done { stopped }) => {
                    if !run.live { self.playback = if stopped { Playback::Stopped } else { Playback::Finished }; }
                    finished = true;
                }
                Ok(Msg::Live(l)) => self.link = Some(l),
                Ok(Msg::Recorded(p)) => self.path = p.display().to_string(),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.run = None;
            self.link = None;
            if matches!(self.playback, Playback::Loading | Playback::Playing) {
                self.playback = Playback::Stopped;
            }
        }
    }

    fn live_card(&mut self, ui: &mut Ui, cx: &Ctx) {
        let live = self.run.as_ref().is_some_and(|r| r.live);
        let replaying = self.run.as_ref().is_some_and(|r| !r.live);
        card(ui, |ui| {
            let (s, word) = match &self.link {
                None => (Status::Off, "Off"),
                Some(live::Link::Waiting(_)) => (Status::Busy, "Waiting for the game"),
                Some(live::Link::Connecting(_)) => (Status::Busy, "Connecting"),
                Some(live::Link::Connected(_)) => (Status::Ok, "Connected"),
                Some(live::Link::Lost(_)) => (Status::Warn, "Reconnecting"),
            };
            setting_row(ui, "Read the game",
                "Reads the running game's telemetry on this computer and starts again by itself when you restart the game. Needs telemetry turned on in user.cfg (below).",
                |ui| {
                    if live {
                        if button(ui, Kind::Secondary, Some("close"), "Stop").clicked() {
                            if let Some(r) = &self.run { r.stop.store(true, Ordering::Relaxed); }
                        }
                    } else if ui.add_enabled_ui(!replaying, |ui| button(ui, Kind::Primary, Some("next"), "Start")).inner.clicked() {
                        self.save_settings();
                        self.start_live(cx);
                    }
                });
            pad(ui, |ui| {
                badge(ui, s, word);
                match &self.link {
                    Some(live::Link::Waiting(why) | live::Link::Lost(why)) => muted(ui, why),
                    Some(live::Link::Connected(a)) => muted(ui, &format!("Reading telemetry from {a}.")),
                    _ => {}
                }
                if replaying { muted(ui, "Stop the replay to read the game."); }
                ui.add_space(SPACE[1]);
                ui.label(RichText::new("Game folder").size(SMALL).color(widgets::theme(ui).muted));
                ui.add_enabled_ui(!live, |ui| {
                    if ui.add(egui::TextEdit::singleline(&mut self.game_dir).hint_text(live::discover::DEFAULT_GAME_DIR).desired_width(f32::INFINITY)).lost_focus() {
                        self.save_settings();
                    }
                });
                ui.add_space(SPACE[1]);
                ui.label(RichText::new("Passphrase").size(SMALL).color(widgets::theme(ui).muted));
                ui.add_enabled_ui(!live, |ui| {
                    ui.horizontal(|ui| {
                        let field = egui::TextEdit::singleline(&mut self.passphrase).password(!self.passphrase_shown)
                            .hint_text("Made for you in user.cfg").desired_width(ui.available_width() - 80.0);
                        if ui.add(field).lost_focus() { self.save_settings(); }
                        let word = if self.passphrase_shown { "Hide" } else { "Show" };
                        if button(ui, Kind::Secondary, None, word).clicked() { self.passphrase_shown = !self.passphrase_shown; }
                    });
                });
                muted(ui, "Star Citizen 5.0 and later ask for it. Left empty, TACCO reads the one the game set (Options, Comms, FOIP, VR & Head Tracking, Game Telemetry Passphrase; keep Local Services Access on Local) from its profile while the game runs, then user.cfg. Paste one here only if that fails. It stays on this computer.");
            });
            let can_record = self.data_dir.is_some();
            if setting_row(ui, "Record sessions",
                "Keeps each live session as a recording you can replay below, in Lightsmith's folder for this plugin. Readings only: no sound, no screen, no keys.",
                |ui| ui.add_enabled_ui(can_record && !live, |ui| switch(ui, &mut self.record).changed()).inner) {
                self.save_settings();
            }
        });
    }

    fn user_cfg_card(&mut self, ui: &mut Ui) {
        let ready = cfg!(windows);
        card(ui, |ui| {
            setting_row(ui, "Turn on telemetry in the game's user.cfg",
                "Adds the telemetry lines to user.cfg in each channel folder of the game (LIVE, PTU and so on), with a passphrase made for TACCO unless you set your own, keeping a backup; Undo takes them out again. Game actions stay off, and the option that opens telemetry to your network is never added. Restart the game afterwards.",
                |ui| ui.add_enabled_ui(ready, |ui| {
                    if button(ui, Kind::Secondary, None, "Undo").clicked() { self.cfg_note = Some(cfg_all(&self.game_path(), false)); }
                    if button(ui, Kind::Primary, None, "Turn on").clicked() { self.save_settings(); self.cfg_note = Some(cfg_all(&self.game_path(), true)); }
                }));
            pad(ui, |ui| {
                if !ready {
                    muted(ui, "Not available on this system: the game and its user.cfg are on Windows.");
                }
                if let Some((s, note)) = &self.cfg_note { badge(ui, *s, note); }
            });
        });
    }

    /// Where the reading thread sends callouts to be spoken. They go straight from that thread, so they are heard
    /// while the game has the screen and this page isn't drawn.
    fn voice_line(&self) -> Option<Sender<Callout>> { self.speaker.as_ref().map(voice::Speaker::sender) }

    /// Speaks a reply to a command, whatever the Callouts switch says.
    fn say_fn(&self) -> macros::Say {
        let line = self.voice_line();
        Box::new(move |text: &str| {
            if let Some(l) = &line {
                let _ = l.send(Callout { t: 0, rule: "command".into(), key: format!("command:{text}"), text: text.to_string(), priority: 6 });
            }
        })
    }

    fn binds(&self) -> macros::Binds {
        let mut b = macros::Binds::default();
        if let Some(k) = keys::parse(&self.limiter_up) { b.limiter_up = k; }
        if let Some(k) = keys::parse(&self.limiter_down) { b.limiter_down = k; }
        if let Some(k) = keys::parse(&self.cycle_hostile) { b.cycle_hostile = k; }
        if let Some(k) = keys::parse(&self.cycle_friendly) { b.cycle_friendly = k; }
        if let Some(k) = keys::parse(&self.cycle_attacker) { b.cycle_attacker = k; }
        b
    }

    /// Tells a running listener about a new push-to-talk key.
    fn set_ptt(&self) {
        if let (Some(l), Some(k)) = (&self.listener, keys::parse(&self.ptt)) {
            if let Ok(mut s) = l.setup.lock() { s.key = k; }
        }
    }

    fn apply_binds(&self) {
        if let Some(h) = &self.hands { h.send(macros::Job::Binds(self.binds())); }
    }

    fn start_listening(&mut self, cx: &Ctx) {
        let (Some(hands), Some(key)) = (&self.hands, keys::parse(&self.ptt)) else { return };
        let say = self.say_fn();
        self.listener = Some(listen::Listener::start(
            keys::System,
            listen::SystemEars::new(self.speech_at.clone().unwrap_or_else(|| voice::Where::new(cx.brain.base.clone()))),
            listen::SystemGame { game_dir: self.game_path(), passphrase: self.pasted_passphrase() },
            hands.sender(),
            move |t| say(t),
            cx.waker(),
            listen::Setup { key, macros: Vec::new(), mining: self.mining.clone(), scope: command::Scope::Tacco },
        ));
    }

    /// Game actions need their line in user.cfg: on with Voice commands, off without. Only files that already have
    /// our telemetry block are changed.
    fn game_actions(&mut self, on: bool) {
        if !cfg!(windows) { return; }
        let mut changed = false;
        for f in user_cfg::channel_files(&self.game_path()) {
            let has_ours = std::fs::read_to_string(&f).is_ok_and(|t| user_cfg::is_on(&t));
            if !has_ours { continue; }
            match user_cfg::turn_on_with(&f, on) {
                Ok(c) => changed |= c,
                Err(e) => { self.commands_note = Some((Status::Bad, format!("{}: {e}", f.display()))); return; }
            }
        }
        self.commands_note = if changed {
            Some((Status::Ok, format!("Game actions turned {} in user.cfg. Restart the game to use them.", if on { "on" } else { "off" })))
        } else if on && !user_cfg::channel_files(&self.game_path()).iter().any(|f| std::fs::read_to_string(f).is_ok_and(|t| user_cfg::is_on(&t))) {
            Some((Status::Warn, "Turn on telemetry in user.cfg (at the bottom of this page) so the game takes commands.".into()))
        } else { None };
    }

    fn commands_card(&mut self, ui: &mut Ui, cx: &Ctx) {
        let ready = cfg!(windows);
        card(ui, |ui| {
            let changed = setting_row(ui, "Voice commands",
                "Hold the push-to-talk key, say a command, let go. Modes (\"mining mode\", \"nav mode\"), \"engage quantum\", \"gear up\", \"lights on\", \"set speed 150\", \"limiter quarter\", \"next hostile\", \"stop\". Macros, wiggle and auto-run are in the Game Macros plugin. Uses the speech-to-text set up in Settings, Voice.",
                |ui| ui.add_enabled_ui(ready, |ui| switch(ui, &mut self.commands_on).changed()).inner);
            if changed {
                self.save_settings();
                let on = self.commands_on;
                self.game_actions(on);
                if on { self.start_listening(cx); } else { self.listener = None; }
            }
            if self.ptt_capture {
                match ui.input(|i| captured(&i.events)) {
                    Some(Some(k)) => { self.ptt = k; self.ptt_capture = false; self.save_settings(); self.set_ptt(); }
                    Some(None) => self.ptt_capture = false,
                    None => ui.ctx().request_repaint(),
                }
            }
            let capturing = self.ptt_capture;
            let shown = key_label(&self.ptt);
            setting_row(ui, "Push-to-talk button",
                "Hold it to speak a command, then let go. Any key or mouse button except left and right click; mouse button 5 unless you change it.",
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
                if let Some((s, n)) = &self.commands_note { badge(ui, *s, n); }
                if let Some(l) = &self.listener {
                    let h = l.heard();
                    if h.listening { badge(ui, Status::Busy, "Listening"); } else { badge(ui, Status::Ok, &format!("Ready. Hold {} to speak.", self.ptt.trim())); }
                    if let Some(w) = &h.words { muted(ui, &format!("Heard \"{w}\". {}", h.result.clone().unwrap_or_default())); }
                    if let Some(p) = &h.problem { badge(ui, Status::Warn, "Not heard"); muted(ui, p); }
                }
                ui.add_space(SPACE[1]);
                let t = widgets::theme(ui);
                let key_field = |ui: &mut Ui, label: &str, value: &mut String| -> bool {
                    ui.label(RichText::new(label).size(SMALL).color(t.muted));
                    let r = ui.add(egui::TextEdit::singleline(value).desired_width(160.0));
                    if keys::parse(value).is_none() { ui.label(RichText::new("Not a key name this knows, such as w, lshift, f1, mouse5 or mwheel_up.").size(SMALL).color(t.muted)); }
                    r.lost_focus() && keys::parse(value).is_some()
                };
                egui::Grid::new("sc-copilot-keys").num_columns(2).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                    if key_field(ui, "Speed limiter up", &mut self.limiter_up) { self.save_settings(); self.apply_binds(); }
                    ui.end_row();
                    if key_field(ui, "Speed limiter down", &mut self.limiter_down) { self.save_settings(); self.apply_binds(); }
                    ui.end_row();
                    if key_field(ui, "Cycle hostiles", &mut self.cycle_hostile) { self.save_settings(); self.apply_binds(); }
                    ui.end_row();
                    if key_field(ui, "Cycle friendlies", &mut self.cycle_friendly) { self.save_settings(); self.apply_binds(); }
                    ui.end_row();
                    if key_field(ui, "Cycle attackers", &mut self.cycle_attacker) { self.save_settings(); self.apply_binds(); }
                    ui.end_row();
                });
            });
        });
    }

    /// The newest RS numbers StarStrings brought, laid over the plugin's own.
    fn load_mining(&mut self) {
        let saved = self.strings_paths().and_then(|p| std::fs::read_to_string(p.mining()).ok()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        if let Some(v) = saved {
            self.mining = mining::Table::from_data(&self.spec.data).overlay(&mining::Table::from_data(&serde_json::json!({ "mining": v })));
        }
        if let Some(l) = &self.listener {
            if let Ok(mut s) = l.setup.lock() { s.mining = self.mining.clone(); }
        }
    }

    fn mining_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            let build = if self.mining.build.is_empty() { String::new() } else { format!(" Numbers from game build {}.", self.mining.build) };
            setting_row(ui, "Mining scan numbers",
                &format!("Type the RS number a scan ping shows, or say \"RS\" and the number with Voice commands, and TACCO names the ore and how many rocks: 6340 is two Quantainium rocks. A ping is one ore's number times its rocks.{build}"),
                |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.rs_text).hint_text("6340").desired_width(120.0));
                    if r.changed() { let t = self.rs_text.clone(); self.ask_rs(&t); }
                });
            pad(ui, |ui| {
                match &self.rs_answer {
                    Some(a) => { ui.label(RichText::new(a).size(BODY).color(widgets::theme(ui).text)); }
                    None if self.mining.ores.is_empty() => muted(ui, "No ore numbers in this plugin version."),
                    None => {}
                }
            });
        });
    }

    fn strings_paths(&self) -> Option<strings::Paths> {
        self.data_dir.as_ref().map(|d| strings::Paths::new(&self.game_path(), &self.strings_channel, d))
    }

    /// Builds and installs (or restores) on its own thread: the download and the game's archive take a few seconds.
    fn start_strings(&mut self, cx: &Ctx, install: bool) {
        let Some(paths) = self.strings_paths() else { return };
        let (tx, rx) = channel();
        let (channel_name, picks, wake) = (self.strings_channel.clone(), self.picks.clone(), cx.waker());
        std::thread::spawn(move || {
            let r = if install { strings::install(&paths, &channel_name, &picks, &crate::store::Net).map(StringsDone::Installed) } else { strings::restore(&paths).map(StringsDone::Restored) };
            let _ = tx.send(r);
            wake();
        });
        self.strings_job = Some(rx);
        self.strings_busy = if install { "Building the game text" } else { "Restoring the game's own text" };
    }

    fn drain_strings(&mut self) {
        let Some(rx) = &self.strings_job else { return };
        let done = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The job stopped without a word.".into()),
        };
        self.strings_job = None;
        self.strings_note = Some(match done {
            Ok(StringsDone::Installed(r)) => {
                if r.mining.is_some() { self.load_mining(); }
                (if r.warn { Status::Warn } else { Status::Ok }, r.summary)
            }
            Ok(StringsDone::Restored(s)) => (Status::Ok, s),
            Err(e) => (Status::Bad, e),
        });
    }

    fn strings_card(&mut self, ui: &mut Ui, cx: &Ctx) {
        let ready = cfg!(windows) && self.data_dir.is_some();
        let busy = self.strings_job.is_some();
        let installed = self.strings_paths().and_then(|p| p.installed());
        card(ui, |ui| {
            setting_row(ui, "StarStrings game text",
                "MrKraken's community text for Star Citizen: blueprint pools and reputation on contracts, component and missile tags, RS values on ores, and more. TACCO downloads the latest release, lays the parts you pick over your game build's own text so nothing goes blank after a patch, and builds it again by itself when the game updates. Restore puts the game's own text back.",
                |ui| ui.add_enabled_ui(ready && !busy, |ui| {
                    if installed.is_some() && button(ui, Kind::Secondary, None, "Restore").clicked() { self.start_strings(cx, false); }
                    if button(ui, Kind::Primary, None, if installed.is_some() { "Build again" } else { "Install" }).clicked() { self.save_settings(); self.start_strings(cx, true); }
                }));
            let mut changed = false;
            for (i, (_, name, what)) in strings::AREAS.iter().enumerate() {
                let mut on = self.picks.on(i);
                if setting_row(ui, name, what, |ui| ui.add_enabled_ui(!busy, |ui| switch(ui, &mut on).changed()).inner) {
                    self.picks.0[i] = on;
                    changed = true;
                }
            }
            if changed { self.save_settings(); }
            pad(ui, |ui| {
                let t = widgets::theme(ui);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Game channel").size(SMALL).color(t.muted));
                    let before = self.strings_channel.clone();
                    ui.add_enabled_ui(!busy, |ui| {
                        egui::ComboBox::from_id_salt("sc-strings-channel").selected_text(self.strings_channel.clone()).width(140.0).show_ui(ui, |ui| {
                            for c in live::discover::CHANNELS { ui.selectable_value(&mut self.strings_channel, c.to_string(), *c); }
                        });
                    });
                    if self.strings_channel != before { self.save_settings(); self.strings_note = None; }
                });
                if !cfg!(windows) { muted(ui, "Not available on this system: the game is on Windows."); }
                if busy { badge(ui, Status::Busy, self.strings_busy); }
                else if let Some((s, n)) = &self.strings_note { badge(ui, *s, if *s == Status::Bad { "Couldn't" } else if *s == Status::Warn { "Installed, see below" } else { "Done" }); muted(ui, n); }
                else if let Some(i) = &installed { badge(ui, Status::Ok, &format!("Installed for game build {}", i.game.label())); if changed { muted(ui, "Press Build again to use your new picks."); } }
                else { badge(ui, Status::Off, "Not installed"); }
                ui.add_space(SPACE[1]);
                muted(ui, "StarStrings is by MrKraken (github.com/MrKraken/StarStrings), downloaded from its releases each time, not part of this plugin. It is a community project, not endorsed by Cloud Imperium, who own the game's text.");
            });
        });
    }

    /// Who may open the dashboard for a "Dashboard screen" choice.
    fn dash_allow(&self) -> dash::Allow {
        match self.dash_screen.as_str() {
            "home" => dash::Allow::HomeNetwork,
            d if d.starts_with("device:") => d.rsplit_once('@').and_then(|(_, ip)| ip.parse().ok()).map_or(dash::Allow::Here, dash::Allow::Device),
            _ => dash::Allow::Here,
        }
    }

    /// Starts, moves or stops the dashboard for the current choice; on "monitor" it opens on the second monitor.
    fn apply_dash(&mut self) {
        if self.dash_screen == "off" {
            self.dash = None;
            self.dash_note = None;
            return;
        }
        if let Some(d) = &self.dash {
            d.set_allow(self.dash_allow());
        } else {
            let game = listen::SystemGame { game_dir: self.game_path(), passphrase: self.pasted_passphrase() };
            match dash::Server::start(self.board.clone(), game, self.dash_allow()) {
                Ok(d) => self.dash = Some(d),
                Err(e) => { self.dash_note = Some((Status::Bad, format!("The dashboard couldn't start: {e}"))); return; }
            }
        }
        self.dash_note = None;
        if self.dash_screen == "monitor" { self.open_on_monitor(); }
    }

    fn open_on_monitor(&mut self) {
        let Some(d) = &self.dash else { return };
        let url = format!("http://127.0.0.1:{}/", d.port);
        self.dash_note = match dash::second_monitor() {
            None => Some((Status::Warn, format!("No second monitor found. Open {url} in a browser on this computer, or pick a device below."))),
            Some(rect) => {
                let profile = self.data_dir.clone().unwrap_or_else(std::env::temp_dir).join("dashboard-window");
                dash::open_on(&url, rect, &profile).err().map(|e| (Status::Warn, e))
            }
        };
    }

    fn refresh_devices(&mut self) {
        match dash::read_tailscale() {
            Ok(j) => { let (me, d) = dash::tailscale_devices(&j); self.ts_name = me; self.devices = d; }
            Err(e) => { self.devices.clear(); self.dash_note = Some((Status::Warn, e)); }
        }
    }

    fn dash_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            let label = |c: &str| match c {
                "off" => "Off".to_string(),
                "monitor" => "This computer's second monitor".to_string(),
                "home" => "Any device on my home network".to_string(),
                d => d.strip_prefix("device:").and_then(|d| d.rsplit_once('@')).map(|(n, _)| format!("{n} (Tailscale)")).unwrap_or_else(|| d.to_string()),
            };
            let mut choices: Vec<String> = ["off", "monitor"].iter().map(|s| s.to_string()).collect();
            choices.extend(self.devices.iter().map(|d| format!("device:{}@{}", d.name, d.ip)));
            if self.dash_screen.starts_with("device:") && !choices.contains(&self.dash_screen) { choices.push(self.dash_screen.clone()); }
            choices.push("home".into());
            let mut picked = self.dash_screen.clone();
            setting_row(ui, "Dashboard screen",
                "Shows TACCO's live readings, callouts and action buttons on a second screen: this computer's second monitor, or a device you pick from your Tailscale network, such as a Legion Go or a tablet. Only that device can open it; nothing is reachable from the internet. Off by default, because the readings leave this computer when a device is picked.",
                |ui| {
                    egui::ComboBox::from_id_salt("sc-dash-screen").selected_text(label(&picked)).width(260.0).show_ui(ui, |ui| {
                        for c in &choices { ui.selectable_value(&mut picked, c.clone(), label(c)); }
                    });
                });
            if picked != self.dash_screen {
                self.dash_screen = picked;
                self.save_settings();
                self.apply_dash();
            }
            pad(ui, |ui| {
                if button(ui, Kind::Ghost, None, "Find my Tailscale devices").clicked() { self.refresh_devices(); }
                if let Some((s, n)) = &self.dash_note { badge(ui, *s, n); }
                if let Some(d) = &self.dash {
                    let here = format!("http://127.0.0.1:{}/", d.port);
                    if self.dash_screen == "monitor" {
                        badge(ui, Status::Ok, "On this computer's second monitor");
                        if button(ui, Kind::Secondary, None, "Open it again").clicked() { self.open_on_monitor(); }
                        muted(ui, &format!("Or open {here} in any browser here."));
                    } else {
                        let host = self.ts_name.clone().unwrap_or_else(|| "this computer's name".into());
                        badge(ui, Status::Ok, "Ready");
                        muted(ui, &format!("On the device, open http://{host}:{}/ in its browser, then type this pairing code once:", d.port));
                        ui.label(RichText::new(&d.code).monospace().size(SUBTITLE).color(widgets::theme(ui).text));
                        muted(ui, "Buttons send a game action only when you tap them, the same actions voice commands use; turn on Voice commands so the game accepts them. Plain web traffic on a home network isn't encrypted; Tailscale encrypts it.");
                    }
                }
            });
        });
    }

    fn callouts_card(&mut self, ui: &mut Ui) {
        let n = self.rules.len();
        card(ui, |ui| {
            let changed = setting_row(ui, "Callouts",
                &format!("Spoken warnings such as \"Shields front down\", \"Gear still down\" or \"Leaving armistice zone\" from {n} rules, in the voice set up in Settings, Voice. Each has a cooldown, and nothing is said for the first seconds in a new ship."),
                |ui| switch(ui, &mut self.callouts_on).changed());
            if changed {
                self.speak.store(self.callouts_on, Ordering::Relaxed);
                self.save_settings();
            }
            if let Some(p) = self.speaker.as_ref().and_then(voice::Speaker::problem) {
                pad(ui, |ui| { badge(ui, Status::Warn, "Not speaking"); muted(ui, &p); });
            }
            setting_row(ui, "Speech on another computer",
                "Reads callouts aloud and hears voice commands with Lightsmith on another computer of yours, such as a laptop, so the gaming computer keeps its graphics card and processor for the game. Type its address and port (192.168.1.20:3000 or laptop:3000); leave it empty to use this computer. Only computers on your own network are used. Telemetry, callout rules and keypresses always stay on this computer.",
                |_| {});
            pad(ui, |ui| {
                if ui.add(egui::TextEdit::singleline(&mut self.speech_host).hint_text("This computer").desired_width(240.0)).lost_focus() {
                    if let Some(at) = &self.speech_at {
                        match at.set(&self.speech_host) {
                            Ok(()) => { self.speech_note = None; self.save_settings(); }
                            Err(e) => self.speech_note = Some(e),
                        }
                    }
                }
                if let Some(n) = &self.speech_note { badge(ui, Status::Warn, n); }
            });
            if !self.rule_errors.is_empty() {
                pad(ui, |ui| {
                    badge(ui, Status::Warn, &format!("{} rules in the plugin's page file were skipped", self.rule_errors.len()));
                    for e in self.rule_errors.iter().take(5) { muted(ui, e); }
                });
            }
        });
    }

    fn replay_card(&mut self, ui: &mut Ui, cx: &Ctx) {
        let running = self.run.is_some();
        let live = self.run.as_ref().is_some_and(|r| r.live);
        card(ui, |ui| {
            setting_row(ui, "Replay a recorded session",
                "Plays a recording (JSON lines, one frame per line) through the callouts at real speed. Works on every system.",
                |ui| {
                    if running && !live {
                        if button(ui, Kind::Secondary, Some("close"), "Stop").clicked() {
                            if let Some(r) = &self.run { r.stop.store(true, Ordering::Relaxed); }
                        }
                    } else if !live && button(ui, Kind::Primary, Some("next"), "Play").clicked() && !self.path.trim().is_empty() {
                        self.start_replay(cx);
                    }
                    let latest = self.recordings_dir().and_then(|d| live::recordings(&d).into_iter().next());
                    if let (false, Some(p)) = (running, latest) {
                        if button(ui, Kind::Ghost, None, "Latest recording").clicked() { self.path = p.display().to_string(); }
                    }
                });
            pad(ui, |ui| {
                ui.add_enabled_ui(!running, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.path).hint_text("Path to a recording (.jsonl)").desired_width(f32::INFINITY));
                });
                ui.add_space(SPACE[1]);
                let at = clock(self.t);
                match &self.playback {
                    Playback::Idle => { badge(ui, Status::Off, "No replay"); }
                    Playback::Loading => { badge(ui, Status::Busy, "Reading the recording"); }
                    Playback::Playing => { badge(ui, Status::Busy, &format!("Playing, {at} ({} frames)", self.frames)); }
                    Playback::Finished => { badge(ui, Status::Ok, &format!("Finished at {at} ({} frames)", self.frames)); }
                    Playback::Stopped => { badge(ui, Status::Off, &format!("Stopped at {at}")); }
                    Playback::Failed(e) => { badge(ui, Status::Bad, "Couldn't play"); muted(ui, e); }
                }
                if self.quiet && running { muted(ui, "Quiet start: callouts begin a few seconds after you take a new ship."); }
                if !self.bad_lines.is_empty() {
                    badge(ui, Status::Warn, &format!("{} lines were skipped", self.bad_lines.len()));
                    for e in self.bad_lines.iter().take(3) { muted(ui, e); }
                }
            });
        });
    }

    fn readings_card(&self, ui: &mut Ui) {
        let s = &self.state;
        card(ui, |ui| {
            pad(ui, |ui| {
                ui.label(strong("Readings", SUBTITLE).color(widgets::theme(ui).text));
                ui.add_space(SPACE[1]);
                let shields = [("all", s.shield), ("front", s.shield_front), ("rear", s.shield_rear), ("left", s.shield_left), ("right", s.shield_right), ("top", s.shield_top), ("bottom", s.shield_bottom)]
                    .iter().filter_map(|(n, v)| v.map(|v| format!("{n} {v:.0}"))).collect::<Vec<_>>().join(", ");
                let rows: [(&str, String); 18] = [
                    ("Ship", s.ship.clone().unwrap_or_else(none)),
                    ("Hull", pct(s.hull)),
                    ("Shields", if shields.is_empty() { none() } else { format!("{shields} (percent)") }),
                    ("Power", onoff(s.power, "On", "Off")),
                    ("Warning lights", s.warnings.as_ref().map(|w| if w.is_empty() { "None".into() } else { w.join(", ") }).unwrap_or_else(none)),
                    ("Speed", s.speed.map(|v| format!("{v:.0} m/s")).unwrap_or_else(none)),
                    ("Height above ground", s.radar_altitude.map(|v| format!("{v:.0} m")).unwrap_or_else(none)),
                    ("Climb rate", s.vertical_speed.map(|v| format!("{v:+.0} m/s")).unwrap_or_else(none)),
                    ("Heading", s.heading.map(|v| format!("{v:03.0}°")).unwrap_or_else(none)),
                    ("Zone", match (s.armistice, s.comms) {
                        (None, None) => none(),
                        (a, c) => [a.map(|a| if a { "armistice" } else { "outside armistice" }), c.map(|c| if c { "comms in range" } else { "comms out of range" })]
                            .into_iter().flatten().collect::<Vec<_>>().join(", "),
                    }),
                    ("Hydrogen fuel", pct(s.hydrogen)),
                    ("Quantum fuel", pct(s.quantum)),
                    ("Landing gear", onoff(s.gear_down, "Down", "Up")),
                    ("Health", pct(s.health)),
                    ("Oxygen", pct(s.oxygen)),
                    ("Temperature around you", s.temperature.map(|v| format!("{v:.0} °C")).unwrap_or_else(none)),
                    ("Weapons", match (s.weapons_armed, s.ammo, s.missiles) {
                        (None, None, None) => none(),
                        (a, ammo, m) => [a.map(|a| if a { "armed".to_string() } else { "safe".to_string() }), ammo.map(|v| format!("ammunition {v:.0} %")), m.map(|v| format!("{v:.0} missiles"))]
                            .into_iter().flatten().collect::<Vec<_>>().join(", "),
                    }),
                    ("Countermeasures", match (s.decoys, s.noise) {
                        (None, None) => none(),
                        (d, n) => [d.map(|v| format!("{v:.0} decoys")), n.map(|v| format!("{v:.0} noise"))].into_iter().flatten().collect::<Vec<_>>().join(", "),
                    }),
                ];
                let t = widgets::theme(ui);
                egui::Grid::new("sc-copilot-readings").num_columns(2).spacing([SPACE[4], SPACE[1]]).show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(RichText::new(k).size(SMALL).color(t.muted));
                        ui.label(RichText::new(v).size(BODY).color(t.text));
                        ui.end_row();
                    }
                });
            });
        });
    }

    fn log_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            pad(ui, |ui| {
                let t = widgets::theme(ui);
                ui.horizontal(|ui| {
                    ui.label(strong("Callout log", SUBTITLE).color(t.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.log.is_empty() && button(ui, Kind::Ghost, Some("broom"), "Clear").clicked() { self.log.clear(); }
                    });
                });
                ui.add_space(SPACE[1]);
                if self.log.is_empty() {
                    muted(ui, if self.callouts_on { "No callouts yet." } else { "No callouts yet. Turn on Callouts above to hear from the rules." });
                }
                for c in &self.log {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(clock(c.t)).size(SMALL).color(t.muted).monospace());
                        ui.label(RichText::new(&c.text).size(BODY).color(t.text));
                    });
                }
            });
        });
    }
}

impl Page for CopilotView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }
    fn start(&mut self, cx: &mut Ctx) {
        self.load_settings();
        let at = voice::Where::new(cx.brain.base.clone());
        if let Err(e) = at.set(&self.speech_host) { self.speech_note = Some(e); }
        self.speaker = Some(voice::Speaker::start(voice::System::new(at.clone()), cx.waker()));
        self.speech_at = Some(at);
        if self.dash_screen != "off" {
            if self.dash_screen != "monitor" { self.refresh_devices(); }
            self.apply_dash();
        }
        let speed = self.speed_now.clone();
        let say = self.say_fn();
        self.hands = Some(macros::Hands::start(keys::System, move || speed.lock().ok().and_then(|s| *s), say, cx.waker(), macros::Limiter::default()));
        self.apply_binds();
        self.load_mining();
        if self.commands_on { self.start_listening(cx); }
        // The game updated since TACCO built its text: build again for the new build, by itself.
        if let Some(paths) = self.strings_paths() {
            if strings::needs_rebuild(&paths) { self.start_strings(cx, true); }
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        self.drain();
        self.drain_strings();
        egui::ScrollArea::vertical().id_salt("sc-copilot").auto_shrink([false, false]).show(ui, |ui| {
            let t = widgets::theme(ui);
            ui.add_space(SPACE[3]);
            ui.label(strong(self.spec.title, TITLE).color(t.text));
            ui.add_space(SPACE[0]);
            ui.label(RichText::new("Callouts from Star Citizen's telemetry, worked out on your computer with no model. It presses keys or sends game actions only for Voice commands, which are off until you turn them on. Macros, wiggle and auto-run are in the Game Macros plugin, which never reads the game.").size(BODY).color(t.muted));
            ui.add_space(SPACE[3]);
            self.live_card(ui, cx);
            ui.add_space(SPACE[2]);
            self.callouts_card(ui);
            ui.add_space(SPACE[2]);
            self.dash_card(ui);
            ui.add_space(SPACE[2]);
            self.commands_card(ui, cx);
            ui.add_space(SPACE[2]);
            self.mining_card(ui);
            ui.add_space(SPACE[2]);
            self.strings_card(ui, cx);
            ui.add_space(SPACE[2]);
            self.replay_card(ui, cx);
            ui.add_space(SPACE[2]);
            self.readings_card(ui);
            ui.add_space(SPACE[2]);
            self.log_card(ui);
            ui.add_space(SPACE[2]);
            self.user_cfg_card(ui);
            ui.add_space(SPACE[3]);
            ui.label(RichText::new("Some ideas are adapted from ShipBit's open-source voice-assistant core (GPL-3.0). The telemetry layout follows Cloud Imperium's Star Citizen SDK for game 5.0 (facts only, none of its code), and may change with any patch. TACCO is an independent fan tool, neither endorsed nor supported by Roberts Space Industries or Cloud Imperium Games.").size(CAPTION).color(t.muted));
            ui.add_space(SPACE[3]);
        });
    }
}

/// The push-to-talk key from what you just pressed: Some(Some(name)) for a key or mouse button 3 to 5, Some(None) for
/// Escape (cancel), None while nothing usable was pressed. Left and right click are ignored: the game needs them.
pub fn captured(events: &[egui::Event]) -> Option<Option<String>> {
    for e in events {
        match e {
            egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => return Some(None),
            egui::Event::Key { key, pressed: true, .. } => {
                let name = key.name().to_ascii_lowercase();
                if keys::parse(&name).is_some() { return Some(Some(name)); }
            }
            egui::Event::PointerButton { button, pressed: true, .. } => match button {
                egui::PointerButton::Middle => return Some(Some("mouse3".into())),
                egui::PointerButton::Extra1 => return Some(Some("mouse4".into())),
                egui::PointerButton::Extra2 => return Some(Some("mouse5".into())),
                _ => {}
            },
            _ => {}
        }
    }
    None
}

/// A key name as people say it: "mouse5" -> "Mouse button 5", "f" -> "F", "lshift" -> "LSHIFT".
pub fn key_label(name: &str) -> String {
    let n = name.trim();
    match n.strip_prefix("mouse") {
        Some(b) if b.parse::<u8>().is_ok() => format!("Mouse button {b}"),
        _ => n.to_ascii_uppercase(),
    }
}

/// Plays a feed through the engine at the pace of its timestamps. Returns false if the page went away.
/// Callouts also go to `voice`, to be spoken.
pub fn play(feed: &mut dyn Feed, mut engine: Callouts, speak: &AtomicBool, voice: Option<&Sender<Callout>>, stop: &AtomicBool, tx: &Sender<Msg>, wake: &dyn Fn()) -> bool {
    let start = Instant::now();
    let mut first: Option<u64> = None;
    let mut state = Telemetry::default();
    while let Some(f) = feed.next_frame() {
        let due = Duration::from_millis(f.t - *first.get_or_insert(f.t));
        loop {
            if stop.load(Ordering::Relaxed) {
                return tx.send(Msg::Done { stopped: true }).is_ok();
            }
            let now = start.elapsed();
            if now >= due { break; }
            std::thread::sleep((due - now).min(Duration::from_millis(50)));
        }
        state.merge(&f.set);
        let said = engine.step(f.t, &state, speak.load(Ordering::Relaxed));
        if let Some(v) = voice { for c in &said { let _ = v.send(c.clone()); } }
        let quiet = engine.quiet(f.t);
        if tx.send(Msg::Update { t: f.t, state: Box::new(state.clone()), said, quiet }).is_err() {
            return false;
        }
        wake();
    }
    tx.send(Msg::Done { stopped: false }).is_ok()
}

fn read_recording(path: &Path) -> Result<String, String> {
    if path.as_os_str().is_empty() {
        return Err("Type the path of a recording first.".into());
    }
    let md = std::fs::metadata(path).map_err(|e| format!("The recording couldn't be opened ({e})."))?;
    if !md.is_file() {
        return Err("That path isn't a file.".into());
    }
    if md.len() > MAX_RECORDING {
        return Err("The recording is larger than 256 MB.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("The recording couldn't be read ({e})."))?;
    String::from_utf8(bytes).map_err(|_| "The recording isn't plain text (UTF-8).".into())
}

/// This plugin's data folder, which an update leaves alone: <home>/plugin-data/<plugin id>, beside <home>/plugins.
pub(crate) fn data_dir(spec: &PageSpec) -> Option<PathBuf> {
    if spec.dir.as_os_str().is_empty() { return None; }
    let home = spec.dir.parent()?.parent()?;
    Some(home.join("plugin-data").join(&spec.plugin))
}

/// Turns telemetry on or off in every channel's user.cfg under the game folder.
fn cfg_all(game_dir: &Path, on: bool) -> (Status, String) {
    let files = user_cfg::channel_files(game_dir);
    if files.is_empty() {
        return (Status::Bad, format!("No game channel folder (LIVE, PTU, ...) in {}. Check the game folder above.", game_dir.display()));
    }
    let mut changed = false;
    for f in &files {
        let r = if on { user_cfg::turn_on(f) } else { user_cfg::turn_off(f) };
        match r {
            Ok(c) => changed |= c,
            Err(e) => return (Status::Bad, format!("{}: {e}", f.display())),
        }
    }
    cfg_result(Ok(changed), on)
}

fn cfg_result(r: Result<bool, String>, on: bool) -> (Status, String) {
    match (r, on) {
        (Ok(true), true) => (Status::Ok, "Telemetry lines added. Restart the game to use them.".into()),
        (Ok(false), true) => (Status::Ok, "The telemetry lines were already there.".into()),
        (Ok(true), false) => (Status::Ok, "Telemetry lines taken out.".into()),
        (Ok(false), false) => (Status::Off, "There were no telemetry lines to take out.".into()),
        (Err(e), _) => (Status::Bad, e),
    }
}

/// Minutes and seconds of a session: 72500 -> "1:12".
fn clock(ms: u64) -> String { format!("{}:{:02}", ms / 60_000, ms / 1000 % 60) }

fn none() -> String { "\u{2014}".to_string() }
fn pct(v: Option<f64>) -> String { v.map(|v| format!("{v:.0} %")).unwrap_or_else(none) }
fn onoff(v: Option<bool>, yes: &str, no: &str) -> String { v.map(|b| if b { yes } else { no }.to_string()).unwrap_or_else(none) }

pub(crate) fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let t = widgets::theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(SPACE[1] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

pub(crate) fn pad(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new().inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[1] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

pub(crate) fn muted(ui: &mut Ui, text: &str) {
    let t = widgets::theme(ui);
    ui.label(RichText::new(text).size(SMALL).color(t.muted));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_replay_plays_through_the_engine_in_order() {
        let text = [
            "{\"t\":0,\"ship\":\"Cutlass Black\",\"hull\":100,\"shield_front\":100,\"gear_down\":false}",
            "{\"t\":5,\"gear_down\":true}",
            "{\"t\":10,\"hull\":20}",
            "{\"t\":15,\"shield_front\":0}",
        ]
        .join("\n");
        let mut replay = Replay::parse(&text);
        let (rules, _, _) = callouts::load(&serde_json::Value::Null);
        let (tx, rx) = channel();
        let (speak, stop) = (AtomicBool::new(true), AtomicBool::new(false));
        assert!(play(&mut replay, Callouts::new(rules, Settings { quiet_ms: 6, dedup_ms: 5_000 }), &speak, None, &stop, &tx, &|| {}));
        let mut said = Vec::new();
        let mut last = None;
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Update { said: s, state, .. } => {
                    said.extend(s.into_iter().map(|c| c.text));
                    last = Some(state);
                }
                Msg::Done { stopped } => assert!(!stopped),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(said, ["Hull twenty percent", "Shields front down"], "gear went down during the quiet start");
        let last = last.unwrap();
        assert_eq!((last.hull, last.shield_front, last.gear_down), (Some(20.0), Some(0.0), Some(true)));
    }

    #[test]
    fn a_stopped_replay_says_so() {
        let mut replay = Replay::parse("{\"t\":0}\n{\"t\":60000}");
        let (tx, rx) = channel();
        let stop = AtomicBool::new(true);
        assert!(play(&mut replay, Callouts::new(vec![], Settings::default()), &AtomicBool::new(false), None, &stop, &tx, &|| {}));
        assert!(matches!(rx.try_recv(), Ok(Msg::Done { stopped: true })));
    }

    #[test]
    fn the_push_to_talk_key_is_set_by_pressing_it() {
        use egui::{Event, Key as K, Modifiers, PointerButton, Pos2};
        let key = |k: K| Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let click = |b: PointerButton| Event::PointerButton { pos: Pos2::ZERO, button: b, pressed: true, modifiers: Modifiers::NONE };
        assert_eq!(captured(&[click(PointerButton::Primary), click(PointerButton::Extra2)]), Some(Some("mouse5".into())), "left click is skipped");
        assert_eq!(captured(&[key(K::F)]), Some(Some("f".into())));
        assert_eq!(captured(&[key(K::F13)]), Some(Some("f13".into())));
        assert_eq!(captured(&[key(K::ArrowUp)]), Some(Some("up".into())));
        assert_eq!(captured(&[key(K::Escape)]), Some(None));
        assert_eq!(captured(&[click(PointerButton::Secondary)]), None);
        assert_eq!(key_label("mouse5"), "Mouse button 5");
        assert_eq!(key_label("f"), "F");
    }

    #[test]
    fn clock_reads_minutes_and_seconds() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(72_500), "1:12");
        assert_eq!(clock(3_600_000), "60:00");
    }

    #[test]
    fn the_page_is_off_by_default_and_names_nothing_it_shouldnt() {
        let spec = PageSpec {
            plugin: "sc".into(), plugin_name: "Star Citizen".into(), id: "sc", title: "Co-pilot", icon: "gamepad",
            view: "sc-copilot".into(), dir: PathBuf::new(), data: serde_json::Value::Null,
        };
        let v = CopilotView::new(spec);
        assert!(!v.callouts_on && !v.speak.load(Ordering::Relaxed));
        assert!(v.run.is_none() && v.log.is_empty());
        assert!((v.id(), v.title(), v.icon(), v.removable()) == ("sc", "Co-pilot", "gamepad", true));
        // User-visible text in this view must not use the other project's product name.
        let src = include_str!("copilot.rs");
        let forbidden = ["Wing", "man"].concat();
        let shown: Vec<&str> = src.lines().filter(|l| !l.trim_start().starts_with("//")).filter(|l| l.contains(&forbidden)).collect();
        assert!(shown.is_empty(), "{shown:?}");
    }
}
