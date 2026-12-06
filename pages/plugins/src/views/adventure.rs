//! Adventure: Bob is the game master of a tabletop role-playing game, and you play a character.
//!
//! The view draws Bob's own state (GET /api/adventure, Bob's `view()`) and the "adventure" events; nothing about the
//! game is decided here. It covers the start card (setting, ready-made story, your character's name and class, how
//! long, difficulty), saved campaigns (Continue, Delete), and the table: the party, the story with the game master's
//! words as they are written, rolls, your hand of cards with optional flair, Say, Ask, Pause, Resume and End.
//! Every call goes through `Ctx::spawn`; the state logic is in plain functions with tests at the bottom.
use crate::spec::PageSpec;
use egui::{CornerRadius, Frame, Margin, Stroke, Ui};
use lightsmith_shell::{Ctx, Page, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, strong, Kind, Status};
use serde_json::{json, Map, Value};

#[path = "kit.rs"]
pub(crate) mod kit;
use kit::{alert, cap, choices, count, field, label_strong, list, muted, n, panel, plain, s, sub, text};

const VIEW: &str = "/api/adventure";
const START: &str = "/api/adventure/start";
const CONTINUE: &str = "/api/adventure/continue";
const DELETE: &str = "/api/adventure/delete";
const ACT: &str = "/api/adventure/act";
const ASK: &str = "/api/adventure/ask";
const SKIP: &str = "/api/adventure/skip";
const PAUSE: &str = "/api/adventure/pause";
const RESUME: &str = "/api/adventure/resume";
const END: &str = "/api/adventure/end";
const FATE: &str = "/api/adventure/fate";
const TAKE_BACK: &str = "/api/adventure/takeback";

/// Settings on the start card (Bob's public/adventure.js SETTINGS).
pub const SETTINGS: &[(&str, &str)] = &[("fantasy", "Classic fantasy"), ("space", "Space"), ("spooky", "Spooky"), ("pick", "Pick for me"), ("own", "Your own")];
/// Classes, with the stats each starts with (src/adventure.js CLASSES).
pub const CLASSES: &[(&str, &str, &str)] = &[
    ("fighter", "Fighter", "Might 5, Wits 2, Charm 2, Luck 3"),
    ("rogue", "Rogue", "Might 2, Wits 4, Charm 3, Luck 3"),
    ("wizard", "Wizard", "Might 1, Wits 5, Charm 2, Luck 4"),
    ("cleric", "Cleric", "Might 3, Wits 3, Charm 4, Luck 2"),
    ("ranger", "Ranger", "Might 3, Wits 4, Charm 1, Luck 4"),
    ("bard", "Bard", "Might 1, Wits 3, Charm 5, Luck 3"),
];
pub const PACES: &[(&str, &str)] = &[("short", "Short, 3 scenes"), ("evening", "Evening, 6 scenes"), ("campaign", "Campaign, saved between sittings")];
pub const DIFFICULTIES: &[&str] = &["easy", "normal", "hard"];
/// The action cards: id, name, the stat it rolls (src/adventure.js CARDS).
pub const CARDS: &[(&str, &str, &str)] = &[
    ("attack", "Attack", "Might"), ("defend", "Defend", "Might"), ("sneak", "Sneak", "Wits"), ("talk", "Talk", "Charm"),
    ("magic", "Magic", "Wits"), ("item", "Use item", "Luck"), ("look", "Look closer", "Wits"), ("help", "Help an ally", "Charm"),
    ("run", "Run", "Luck"), ("other", "Something else", "Luck"),
];

pub fn card_name(id: &str) -> String { CARDS.iter().find(|c| c.0 == id).map(|c| c.1.to_string()).unwrap_or_else(|| cap(id)) }
pub fn card_stat(id: &str) -> &'static str { CARDS.iter().find(|c| c.0 == id).map(|c| c.2).unwrap_or("Luck") }

// ---------- State (no egui) ----------

/// The card you picked from your hand, before it is played.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picked {
    pub card: String,
    /// The choice on its second card (an attack, a spell, a way out); Some("") is the free choice.
    pub pick: Option<String>,
    /// Who an attack aims at.
    pub target: String,
}

/// What the view knows: Bob's view, merged as it comes, plus what the events stream in between.
#[derive(Debug, Default)]
pub struct Adv {
    pub view: Value,
    pub loaded: bool,
    /// Words being written now, by who ("gm", "ask", or a party member's id), in the order they started.
    pub live: Vec<(String, String)>,
    pub roll: Option<String>,
    pub announce: Option<String>,
    /// The last error or notice, shown under the table.
    pub msg: String,
    /// Who is at zero hearts and waiting for your call.
    pub fate: Option<String>,
    /// The path of the call in flight; buttons wait while it runs.
    pub pending: Option<String>,
    pub picked: Option<Picked>,
    pub ask_open: bool,
}

/// Bob's answers and state events are his whole view; later keys win (the same as his page's `{ ...v, ...ev }`).
pub fn merge_view(view: &mut Value, add: &Value) {
    let Some(add) = add.as_object() else { return };
    if !view.is_object() {
        *view = Value::Object(Map::new());
    }
    let m = view.as_object_mut().expect("object");
    for (k, v) in add {
        if k != "type" && k != "ev" {
            m.insert(k.clone(), v.clone());
        }
    }
}

/// The streamed text without the hidden block the game master writes after his words ("<<<" to the end).
pub fn live_text(s: &str) -> &str { s.find("<<<").map(|i| &s[..i]).unwrap_or(s) }

/// The game in play, if any.
pub fn game(view: &Value) -> Option<&Value> { view.get("game").filter(|g| g.is_object()) }

impl Adv {
    /// One event from the brain. Returns true when the view changed and should be drawn again.
    pub fn apply_event(&mut self, ev: &Value) -> bool {
        if s(ev, "type") != "adventure" {
            return false;
        }
        match s(ev, "ev") {
            "state" => {
                merge_view(&mut self.view, ev);
                self.loaded = true;
                self.live.clear();
                self.roll = None;
                self.announce = None;
                self.msg.clear();
                if self.view.get("waitingFor").is_none_or(Value::is_null) {
                    self.picked = None;
                    self.ask_open = false;
                }
                let g = game(&self.view);
                let settled = s(&self.view, "busy").is_empty() && self.view.get("waitingFor").is_none_or(Value::is_null);
                if g.is_none() || (settled && g.is_some_and(|g| s(g, "status") != "playing")) {
                    self.fate = None;
                }
                true
            }
            "token" => {
                let who = s(ev, "who").to_string();
                let piece = s(ev, "text");
                match self.live.iter_mut().find(|(w, _)| *w == who) {
                    Some((_, t)) => t.push_str(piece),
                    None => self.live.push((who, piece.to_string())),
                }
                true
            }
            "roll" => {
                let name = plain(s(ev, "name"));
                let what = plain(s(ev, "text"));
                self.roll = Some(if name.is_empty() { what } else { format!("{name}: {what}") });
                // A foe hit: its hearts change before the next state arrives.
                if let Some(hit) = ev.get("hit").filter(|h| h.is_object()) {
                    let (id, hearts) = (s(hit, "id").to_string(), hit.get("hearts").cloned());
                    if let (false, Some(h)) = (id.is_empty(), hearts) {
                        if let Some(foes) = self.view.get_mut("game").and_then(|g| g.get_mut("foes")).and_then(Value::as_array_mut) {
                            if let Some(f) = foes.iter_mut().find(|f| s(f, "id") == id) {
                                f["hearts"] = h;
                            }
                        }
                    }
                }
                true
            }
            "fate" => { self.fate = Some(plain(s(ev, "name"))); true }
            "standin" => { self.msg = plain(s(ev, "text")); true }
            "announce" => { self.announce = Some(plain(s(ev, "text"))); true }
            _ => false,
        }
    }

    /// The answer to a call. Every adventure route answers with Bob's whole view; an error is shown as it is.
    /// Returns true when the view should be asked for again (after End, as Bob's page does).
    pub fn apply_reply(&mut self, tag: &str, result: Result<Value, String>) -> bool {
        if tag != VIEW {
            self.pending = None;
        }
        match result {
            Ok(v) => {
                merge_view(&mut self.view, &v);
                self.loaded = true;
                self.msg.clear();
                if tag == ACT || tag == START || tag == CONTINUE {
                    self.picked = None;
                }
                tag == END
            }
            Err(e) => {
                self.msg = plain(&e);
                false
            }
        }
    }

    /// Who is writing, as a heading over their words.
    pub fn who_name(&self, who: &str) -> String {
        match who {
            "gm" => "Game master".into(),
            "ask" => "The game master answers".into(),
            _ => game(&self.view)
                .and_then(|g| list(g, "party").iter().find(|c| s(c, "id") == who))
                .map(|c| plain(s(c, "name")))
                .unwrap_or_else(|| "A player".into()),
        }
    }
}

/// The start card's choices.
#[derive(Debug, Clone, PartialEq)]
pub struct StartForm {
    pub setting: String,
    pub setting_text: String,
    pub story: String,
    pub name: String,
    pub cls: String,
    pub pace: String,
    pub difficulty: String,
}

impl Default for StartForm {
    fn default() -> Self {
        StartForm { setting: "fantasy".into(), setting_text: String::new(), story: String::new(), name: String::new(), cls: "fighter".into(), pace: "evening".into(), difficulty: String::new() }
    }
}

/// Whether a ready-made start fits the picked setting ("Pick for me" and "Your own" take any).
pub fn story_fits(setting: &str, start: &Value) -> bool { setting == "pick" || setting == "own" || s(start, "setting") == setting }

impl StartForm {
    /// Picks a setting; a story from another setting is let go.
    pub fn set_setting(&mut self, setting: &str, view: &Value) {
        self.setting = setting.to_string();
        if !self.story.is_empty() && !list(view, "starts").iter().any(|st| s(st, "id") == self.story && story_fits(setting, st)) {
            self.story.clear();
        }
    }
    /// The difficulty Bob remembers from last time, until one is picked here.
    pub fn difficulty_or(&self, view: &Value) -> String {
        if !self.difficulty.is_empty() {
            return self.difficulty.clone();
        }
        let d = view.get("settings").map(|st| s(st, "difficulty")).unwrap_or("");
        if DIFFICULTIES.contains(&d) { d.to_string() } else { "normal".into() }
    }
}

/// The body of POST /api/adventure/start, as Bob's page builds it (public/adventure.js), for you alone at the table:
/// the extras and table rules are the ones Bob remembers from last time.
pub fn start_body(f: &StartForm, view: &Value) -> Value {
    let name = f.name.trim();
    let obj = |k: &str| view.get(k).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
    json!({
        "setting": f.setting,
        "settingText": if f.setting == "own" { f.setting_text.trim() } else { "" },
        "story": f.story,
        "tone": "normal",
        "keepOut": "",
        "pace": f.pace,
        "you": { "name": if name.is_empty() { "Hero" } else { name }, "cls": f.cls, "trait": "", "armour": "some", "look": "", "charId": "" },
        "friends": [],
        "bobs": [],
        "extras": obj("extras"),
        "rules": view.get("settings").and_then(|st| st.get("rules")).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({})),
        "difficulty": f.difficulty_or(view),
    })
}

/// The body of POST /api/adventure/act for a picked card. An attack with no target named aims at the first foe still up.
pub fn act_body(p: &Picked, flair: &str, g: &Value) -> Value {
    let target = if p.card != "attack" {
        String::new()
    } else if !p.target.is_empty() {
        p.target.clone()
    } else {
        list(g, "foes").iter().find(|f| n(f, "hearts", 0) > 0).map(|f| s(f, "name").to_string()).unwrap_or_default()
    };
    json!({ "card": p.card, "pick": p.pick.clone().unwrap_or_default(), "flair": flair.trim(), "target": target })
}

/// The body for saying what you do in your own words; None when there are no words.
pub fn say_body(words: &str) -> Option<Value> {
    let w = words.trim();
    (!w.is_empty()).then(|| json!({ "card": "say", "words": w }))
}

/// The line under the party while someone else works.
pub fn busy_line(view: &Value) -> Option<String> {
    let g = game(view)?;
    match s(view, "busy") {
        "gm" => Some("The game master is thinking.".into()),
        "player" => {
            let turn = n(g, "turn", 0).max(0) as usize;
            let who = list(g, "party").get(turn).map(|c| plain(s(c, "name"))).filter(|x| !x.is_empty()).unwrap_or_else(|| "A player".into());
            Some(format!("{who} is deciding."))
        }
        "prep" => {
            let p = g.get("prep").filter(|p| p.is_object())?;
            let what = plain(s(p, "what"));
            let total = n(p, "total", 0);
            let at = (n(p, "done", 0) + 1).min(total);
            Some(format!("Setting the table: {}{}", if what.is_empty() { "getting ready".into() } else { what }, if total > 0 { format!(" ({at} of {total})") } else { String::new() }))
        }
        _ => None,
    }
}

/// "11+, 50%" for a card, from Bob's odds (`need` over 20 can't hit).
pub fn odds_line(g: &Value, card: &str) -> Option<String> {
    let o = g.get("odds")?.get(card)?;
    let need = n(o, "need", 0);
    let hit = n(o, "hit", 0);
    Some(if need > 20 { format!("no hit, {hit}%") } else { format!("{need}+, {hit}%") })
}

/// Game master text without emoji or Markdown marks (Bob's page renders Markdown; here it is read as plain words).
pub fn story_text(s: &str) -> String {
    let p = plain(live_text(s));
    p.lines().map(|l| l.trim_start_matches('#').trim_start().replace("**", "").replace("__", "")).collect::<Vec<_>>().join("\n")
}

// ---------- The view ----------

/// What a button asks for, done after drawing.
enum Call {
    Get,
    Post(&'static str, Value),
}

#[derive(Default)]
struct Drafts {
    form: StartForm,
    flair: String,
    say: String,
    ask: String,
    delete_ask: String,
    end_ask: bool,
}

pub struct AdventureView {
    spec: PageSpec,
    st: Adv,
    d: Drafts,
}

impl AdventureView {
    pub fn new(spec: PageSpec) -> Self { AdventureView { spec, st: Adv::default(), d: Drafts::default() } }

    fn run(&mut self, c: Call, cx: &mut Ctx) {
        let page = self.spec.id;
        match c {
            Call::Get => cx.spawn(page, VIEW, |b| b.get(VIEW)),
            Call::Post(path, body) => {
                self.st.pending = Some(path.to_string());
                cx.spawn(page, path, move |b| b.post(path, &body));
            }
        }
    }
}

impl Page for AdventureView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }

    fn start(&mut self, cx: &mut Ctx) { self.run(Call::Get, cx); }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        if s(ev, "type") == "quick-connected" {
            // The brain is back (or there at last): ask for the table again.
            self.run(Call::Get, cx);
            return;
        }
        self.st.apply_event(ev);
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        if self.st.apply_reply(&r.tag, r.result) {
            self.run(Call::Get, cx);
        }
        if r.tag == END || r.tag == DELETE {
            self.d.end_ask = false;
            self.d.delete_ask.clear();
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let mut calls = Vec::new();
        let view = std::mem::take(&mut self.st.view);
        egui::ScrollArea::vertical().id_salt(("adventure", self.spec.id)).auto_shrink([false, false]).show(ui, |ui| {
            widgets::heading(ui, self.spec.title);
            if !self.st.loaded {
                if self.st.msg.is_empty() {
                    muted(ui, "Loading the table.");
                } else {
                    alert(ui, &self.st.msg);
                    if widgets::button(ui, Kind::Secondary, None, "Try again").clicked() {
                        self.st.msg.clear();
                        calls.push(Call::Get);
                    }
                }
                return;
            }
            let busy = self.st.pending.is_some();
            match game(&view) {
                Some(g) => table(ui, &view, g, &mut self.st, &mut self.d, busy, &mut calls),
                None => start_card(ui, &view, &mut self.st, &mut self.d, busy, &mut calls),
            }
        });
        self.st.view = view;
        for c in calls {
            self.run(c, cx);
        }
    }
}

// ---------- The start card ----------

fn start_card(ui: &mut Ui, view: &Value, st: &mut Adv, d: &mut Drafts, busy: bool, calls: &mut Vec<Call>) {
    let refusal = plain(s(view, "refusal"));
    if !refusal.is_empty() {
        alert(ui, &refusal);
        ui.add_space(SPACE[1]);
    }
    muted(ui, "Bob runs the table as game master. You play a character, and the app rolls for every action: a d20 plus a stat, 15 or more is a hit, 10 to 14 a hit at a cost, under 10 a miss. Nothing loads until you start a game.");
    ui.add_space(SPACE[2]);

    let f = &mut d.form;
    panel(ui, "Story", |ui| {
        if let Some(id) = choices(ui, SETTINGS.iter().map(|(id, nm)| (*id, nm.to_string())), &f.setting) {
            f.set_setting(&id, view);
        }
        if f.setting == "own" {
            ui.add_space(SPACE[1]);
            field(ui, &mut f.setting_text, "A sunken city, a heist, a haunted train", 1, 300);
        }
        sub(ui, "Tonight's story");
        let starts: Vec<&Value> = list(view, "starts").iter().filter(|st| story_fits(&f.setting, st)).collect();
        let items = std::iter::once(("", "Make one up".to_string())).chain(starts.iter().map(|st| (s(st, "id"), plain(s(st, "name")))));
        if let Some(id) = choices(ui, items, &f.story) {
            f.story = id;
        }
        let hook = starts.iter().find(|st| s(st, "id") == f.story).map(|st| plain(s(st, "hook")));
        muted(ui, hook.as_deref().unwrap_or("The game master makes up a story to fit the setting."));
    });

    panel(ui, "Your character", |ui| {
        sub(ui, "Name");
        field(ui, &mut f.name, "Hero", 1, 40);
        sub(ui, "Class");
        if let Some(id) = choices(ui, CLASSES.iter().map(|(id, nm, _)| (*id, nm.to_string())), &f.cls) {
            f.cls = id;
        }
        if let Some(c) = CLASSES.iter().find(|c| c.0 == f.cls) {
            muted(ui, c.2);
        }
    });

    panel(ui, "How long", |ui| {
        if let Some(id) = choices(ui, PACES.iter().map(|(id, nm)| (*id, nm.to_string())), &f.pace) {
            f.pace = id;
        }
    });

    panel(ui, "Difficulty", |ui| {
        let names = view.get("difficulties");
        let name_of = |id: &str| names.and_then(|m| m.get(id)).map(|x| plain(s(x, "name"))).filter(|x| !x.is_empty()).unwrap_or_else(|| cap(id));
        let picked = f.difficulty_or(view);
        if let Some(id) = choices(ui, DIFFICULTIES.iter().map(|id| (*id, name_of(id))), &picked) {
            f.difficulty = id;
        }
        let what = names.and_then(|m| m.get(picked.as_str())).map(|x| plain(s(x, "what"))).unwrap_or_default();
        if !what.is_empty() {
            muted(ui, &what);
        }
    });

    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(refusal.is_empty() && !busy, |ui| {
            if widgets::button(ui, Kind::Primary, Some("dice"), "Start a new game").clicked() {
                calls.push(Call::Post(START, start_body(f, view)));
            }
        });
        muted(ui, if st.pending.as_deref() == Some(START) { "Loading the game master. The first turn takes longest." } else { "Loads the game master brain. Pause or End lets it go again." });
    });
    if !st.msg.is_empty() {
        ui.add_space(SPACE[1]);
        alert(ui, &st.msg);
    }
    ui.add_space(SPACE[3]);

    let saved = list(view, "saved");
    if !saved.is_empty() {
        panel(ui, "Continue a campaign", |ui| {
            for (i, g) in saved.iter().enumerate() {
                if i > 0 {
                    widgets::divider(ui);
                }
                let id = s(g, "id");
                let party: Vec<String> = list(g, "party").iter().filter_map(Value::as_str).map(plain).collect();
                let mut detail = vec![plain(s(g, "setting")), count(n(g, "scenes", 0), "scene", "scenes")];
                if !party.is_empty() {
                    detail.push(party.join(", "));
                }
                if s(g, "status") == "over" {
                    detail.push("ended".into());
                }
                ui.add_space(SPACE[1]);
                label_strong(ui, &plain(s(g, "title")));
                muted(ui, &detail.join(" \u{b7} "));
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if d.delete_ask == id {
                            text(ui, "Delete this campaign for good?");
                            if widgets::button(ui, Kind::Danger, None, "Delete for good").clicked() {
                                calls.push(Call::Post(DELETE, json!({ "id": id })));
                            }
                            if widgets::button(ui, Kind::Ghost, None, "Keep it").clicked() {
                                d.delete_ask.clear();
                            }
                        } else {
                            ui.add_enabled_ui(refusal.is_empty(), |ui| {
                                if widgets::button(ui, Kind::Primary, None, "Continue").clicked() {
                                    calls.push(Call::Post(CONTINUE, json!({ "id": id })));
                                }
                            });
                            if widgets::button(ui, Kind::Secondary, None, "Delete").clicked() {
                                d.delete_ask = id.to_string();
                            }
                        }
                    });
                });
                ui.add_space(SPACE[1]);
            }
            muted(ui, "Continue starts with a recap of last time from the game master.");
        });
    }
}

// ---------- The table ----------

fn table(ui: &mut Ui, view: &Value, g: &Value, st: &mut Adv, d: &mut Drafts, busy: bool, calls: &mut Vec<Call>) {
    let t = widgets::theme(ui);
    let status = s(g, "status");
    let playing = status == "playing";

    panel(ui, "", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(strong(&plain(s(g, "title")), TITLE).color(t.text));
            match status {
                "playing" => widgets::badge(ui, Status::Ok, "Playing"),
                "paused" => widgets::badge(ui, Status::Off, "Paused"),
                _ => widgets::badge(ui, Status::Off, "Ended"),
            };
        });
        let mut line = vec![plain(s(g, "settingText"))];
        if let Some(sc) = list(g, "scenes").last() {
            line.push(format!("Scene {}: {}", n(sc, "n", 0), plain(s(sc, "title"))));
        }
        line.push(format!("Round {}", n(g, "round", 1)));
        let diff = s(g, "difficulty");
        if !diff.is_empty() && diff != "normal" {
            line.push(view.get("difficulties").and_then(|m| m.get(diff)).map(|x| plain(s(x, "name"))).unwrap_or_else(|| cap(diff)));
        }
        muted(ui, &line.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" \u{b7} "));
        ui.add_space(SPACE[1]);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if playing && widgets::button(ui, Kind::Secondary, Some("hourglass"), "Pause").clicked() {
                    calls.push(Call::Post(PAUSE, json!({})));
                }
                if status == "paused" && widgets::button(ui, Kind::Primary, Some("next"), "Resume").clicked() {
                    calls.push(Call::Post(RESUME, json!({})));
                }
                if status == "over" {
                    if widgets::button(ui, Kind::Secondary, Some("close"), "Close").clicked() {
                        calls.push(Call::Post(END, json!({ "keep": true })));
                    }
                } else if d.end_ask {
                    text(ui, "End the game? The campaign stays saved under Continue.");
                    if widgets::button(ui, Kind::Danger, None, "End game").clicked() {
                        calls.push(Call::Post(END, json!({ "keep": true })));
                    }
                    if widgets::button(ui, Kind::Ghost, None, "Keep playing").clicked() {
                        d.end_ask = false;
                    }
                } else if widgets::button(ui, Kind::Ghost, Some("close"), "End game").clicked() {
                    d.end_ask = true;
                }
            });
        });
    });

    if g.get("prep").is_some_and(Value::is_object) && s(view, "busy") == "prep" {
        ui.horizontal_wrapped(|ui| {
            if let Some(b) = busy_line(view) {
                muted(ui, &b);
            }
            if widgets::button(ui, Kind::Ghost, None, "Skip the rest").clicked() {
                calls.push(Call::Post(SKIP, json!({})));
            }
        });
    }

    seats(ui, g, "party", playing);
    seats(ui, g, "foes", playing);

    panel(ui, "Story", |ui| {
        egui::ScrollArea::vertical().id_salt("adventure-log").max_height(380.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
            for l in list(g, "log") {
                log_line(ui, g, l);
            }
            for (who, words) in &st.live {
                let w = story_text(words);
                if !w.is_empty() {
                    sub(ui, &st.who_name(who));
                    text(ui, &w);
                }
            }
            if let Some(r) = &st.roll {
                sub(ui, "Roll");
                text(ui, r);
            }
            if let Some(a) = &st.announce {
                muted(ui, a);
            }
        });
    });

    if s(view, "busy") != "prep" {
        if let Some(b) = busy_line(view) {
            ui.horizontal(|ui| {
                widgets::badge(ui, Status::Busy, "Working");
                muted(ui, &b);
            });
            ui.add_space(SPACE[1]);
        }
    }

    if let Some(name) = st.fate.clone() {
        panel(ui, &format!("{name} is at zero hearts"), |ui| {
            muted(ui, "Your call.");
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if widgets::button(ui, Kind::Secondary, None, "Go out in style").clicked() {
                        st.fate = None;
                        calls.push(Call::Post(FATE, json!({ "choice": "style" })));
                    }
                    if widgets::button(ui, Kind::Primary, None, "Wake up captured").clicked() {
                        st.fate = None;
                        calls.push(Call::Post(FATE, json!({ "choice": "captured" })));
                    }
                });
            });
        });
    }

    if playing && view.get("takeBack").is_some_and(Value::is_object) {
        panel(ui, "The dice roll in a moment", |ui| {
            muted(ui, "Picked the wrong card?");
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if widgets::button(ui, Kind::Secondary, Some("prev"), "Take that back").clicked() {
                        calls.push(Call::Post(TAKE_BACK, json!({})));
                    }
                    if widgets::button(ui, Kind::Primary, Some("dice"), "Roll now").clicked() {
                        calls.push(Call::Post(TAKE_BACK, json!({ "now": true })));
                    }
                });
            });
        });
    }

    if playing && view.get("waitingFor").is_some_and(|w| !w.is_null()) {
        ui.add_enabled_ui(!busy, |ui| hand(ui, view, g, st, d, calls));
    }

    if !st.msg.is_empty() {
        alert(ui, &st.msg);
    }
}

/// The party or the foes, side by side: name, class, hearts, and whose turn it is.
fn seats(ui: &mut Ui, g: &Value, key: &str, playing: bool) {
    let list = list(g, key);
    if list.is_empty() {
        return;
    }
    let t = widgets::theme(ui);
    let turn = n(g, "turn", -1);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(SPACE[1], SPACE[1]);
        for (i, c) in list.iter().enumerate() {
            let now = key == "party" && playing && i as i64 == turn;
            let hearts = n(c, "hearts", 0);
            let max = n(c, "max", if key == "party" { 5 } else { hearts.max(1) });
            let stroke = if now { Stroke::new(2.0_f32, t.accent) } else { Stroke::new(1.0_f32, t.border) };
            Frame::new().fill(t.surface).stroke(stroke).corner_radius(CornerRadius::same(RADIUS_CONTROL))
                .inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8)).show(ui, |ui| {
                    ui.set_min_width(140.0);
                    ui.vertical(|ui| {
                        label_strong(ui, &plain(s(c, "name")));
                        if key == "party" {
                            let who = match s(c, "who") { "you" => " \u{b7} you", "friend" => " \u{b7} a friend", _ => "" };
                            muted(ui, &format!("{}{who}", plain(s(c, "className"))));
                        }
                        muted(ui, &format!("Hearts {hearts} of {max}"));
                        let out = if key == "party" { c.get("out").is_some_and(|o| o.as_bool() == Some(true)) } else { hearts <= 0 };
                        if now {
                            widgets::badge(ui, Status::Busy, "Turn");
                        } else if out {
                            widgets::badge(ui, Status::Off, if key == "party" { "Out" } else { "Down" });
                        }
                    });
                });
        }
    });
    ui.add_space(SPACE[2]);
}

fn log_line(ui: &mut Ui, g: &Value, l: &Value) {
    match s(l, "who") {
        "gm" => {
            sub(ui, if l.get("recap").is_some_and(|r| r.as_bool() == Some(true)) { "Game master, last time" } else { "Game master" });
            text(ui, &story_text(s(l, "text")));
        }
        "ooc" => {
            sub(ui, &format!("You asked: {}", plain(s(l, "q"))));
            text(ui, &story_text(s(l, "text")));
        }
        "app" => muted(ui, &plain(s(l, "text"))),
        who => {
            let seat = list(g, "party").iter().find(|c| s(c, "id") == s(l, "id"));
            let tag = if s(l, "by") == "net" { ", their own Bob" } else if who == "player" { ", played by the game master" } else if seat.is_some_and(|c| s(c, "who") == "friend") { ", a friend" } else { "" };
            sub(ui, &format!("{}{tag}", plain(s(l, "name"))));
            text(ui, &plain(s(l, "text")));
            let dice = plain(s(l, "dice"));
            if !dice.is_empty() {
                muted(ui, &format!("Roll: {dice}"));
            }
        }
    }
    ui.add_space(SPACE[1]);
}

/// Your hand: the cards, then (for a card with a second choice) that choice, then the flair box and Roll it.
fn hand(ui: &mut Ui, view: &Value, g: &Value, st: &mut Adv, d: &mut Drafts, calls: &mut Vec<Call>) {
    let me = list(g, "party").iter().find(|c| Some(s(c, "id")) == view.get("waitingFor").and_then(Value::as_str));
    let name = me.map(|c| plain(s(c, "name"))).filter(|x| !x.is_empty()).unwrap_or_else(|| "Your".into());
    let second = st.picked.as_ref().and_then(|p| g.get("second").and_then(|x| x.get(&p.card))).filter(|x| x.is_object());

    if let Some(p) = st.picked.clone() {
        if let (Some(sec), None) = (second, &p.pick) {
            panel(ui, &format!("{}: {}", card_name(&p.card), plain(s(sec, "ask"))), |ui| {
                let items: Vec<(String, String)> = list(sec, "choices").iter().filter_map(Value::as_str).map(|c| (c.to_string(), plain(c))).collect();
                if let Some(c) = choices(ui, items.iter().map(|(id, nm)| (id.as_str(), nm.clone())), "") {
                    st.picked.as_mut().expect("picked").pick = Some(c);
                }
                let free = plain(s(sec, "free"));
                if widgets::button(ui, Kind::Secondary, Some("pen"), if free.is_empty() { "Something else" } else { &free }).clicked() {
                    st.picked.as_mut().expect("picked").pick = Some(String::new());
                }
                ui.add_space(SPACE[1]);
                if widgets::button(ui, Kind::Ghost, Some("chevronLeft"), "Back").clicked() {
                    st.picked = None;
                }
            });
            return;
        }
        let title = match p.pick.as_deref() { Some(x) if !x.is_empty() => format!("{} ({})", card_name(&p.card), plain(x)), _ => card_name(&p.card) };
        panel(ui, &title, |ui| {
            let odds = g.get("odds").and_then(|o| o.get(&p.card)).map(|o| plain(s(o, "words"))).filter(|x| !x.is_empty());
            muted(ui, &match odds { Some(w) => format!("Rolls {}: {w}. A good line adds 2.", card_stat(&p.card)), None => format!("Rolls {}.", card_stat(&p.card)) });
            let up: Vec<&Value> = list(g, "foes").iter().filter(|f| n(f, "hearts", 0) > 0).collect();
            if p.card == "attack" && !up.is_empty() {
                sub(ui, "Aim at");
                let aim = if p.target.is_empty() { s(up[0], "name").to_string() } else { p.target.clone() };
                let items: Vec<(String, String)> = up.iter().map(|f| (s(f, "name").to_string(), format!("{}, hearts {}", plain(s(f, "name")), n(f, "hearts", 0)))).collect();
                if let Some(x) = choices(ui, items.iter().map(|(id, nm)| (id.as_str(), nm.clone())), &aim) {
                    st.picked.as_mut().expect("picked").target = x;
                }
            }
            sub(ui, "How does it play out? Optional; a good line earns 2 on the roll.");
            field(ui, &mut d.flair, if p.card == "other" { "Say what you do" } else { "Add some flair" }, 2, 400);
            ui.add_space(SPACE[1]);
            ui.horizontal_wrapped(|ui| {
                let picked = st.picked.clone().unwrap_or_default();
                if widgets::button(ui, Kind::Primary, Some("dice"), "Roll it").clicked() {
                    calls.push(Call::Post(ACT, act_body(&picked, &d.flair, g)));
                    d.flair.clear();
                    st.picked = None;
                }
                if widgets::button(ui, Kind::Secondary, None, "Skip the flair, just roll").clicked() {
                    calls.push(Call::Post(ACT, act_body(&picked, "", g)));
                    st.picked = None;
                }
                if widgets::button(ui, Kind::Ghost, Some("chevronLeft"), "Back").clicked() {
                    st.picked = if second.is_some() { Some(Picked { card: picked.card, ..Default::default() }) } else { None };
                }
            });
        });
        return;
    }

    panel(ui, &format!("{}{} turn", name, if name == "Your" { "" } else { "'s" }), |ui| {
        muted(ui, "Pick a card and the app rolls for you. Cards that don't fit this scene are left out. The number is what the die needs for a hit, and about how likely that is.");
        ui.add_space(SPACE[1]);
        let cards: Vec<String> = list(g, "cards").iter().filter_map(Value::as_str).map(str::to_string).collect();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE[1], SPACE[1]);
            for c in &cards {
                let mut label = format!("{} \u{b7} {}", card_name(c), card_stat(c));
                if let Some(o) = odds_line(g, c) {
                    label.push_str(&format!(" \u{b7} {o}"));
                }
                if widgets::button(ui, Kind::Secondary, None, &label).clicked() {
                    st.picked = Some(Picked { card: c.clone(), ..Default::default() });
                }
            }
            if g.get("breath").is_some_and(|b| b.as_bool() == Some(true)) && widgets::button(ui, Kind::Secondary, None, "Catch your breath \u{b7} 1 heart back, no roll").clicked() {
                calls.push(Call::Post(ACT, json!({ "card": "breath" })));
            }
        });

        sub(ui, "Or say it your way: the words decide which stat rolls");
        field(ui, &mut d.say, "I kick the table over and dive behind it", 2, 400);
        ui.add_space(SPACE[1]);
        ui.horizontal_wrapped(|ui| {
            if widgets::button(ui, Kind::Primary, Some("dice"), "Do it").clicked() {
                match say_body(&d.say) {
                    Some(b) => { calls.push(Call::Post(ACT, b)); d.say.clear(); }
                    None => st.msg = "Say what you do first.".into(),
                }
            }
            let asking = view.get("asking").is_some_and(|a| a.as_bool() == Some(true));
            ui.add_enabled_ui(!asking, |ui| {
                if widgets::button(ui, Kind::Ghost, Some("help"), "Ask the game master").clicked() {
                    st.ask_open = !st.ask_open;
                }
            });
            if asking {
                muted(ui, "The game master is answering.");
            }
        });
        if st.ask_open {
            sub(ui, "Out of character, and it doesn't use your turn: a recap, a rule, what's in the room");
            let r = field(ui, &mut d.ask, "What did the innkeeper say about the well?", 1, 300);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal_wrapped(|ui| {
                if (widgets::button(ui, Kind::Primary, None, "Ask").clicked() || enter) && !d.ask.trim().is_empty() {
                    calls.push(Call::Post(ASK, json!({ "q": d.ask.trim() })));
                    d.ask.clear();
                    st.ask_open = false;
                }
                if widgets::button(ui, Kind::Ghost, None, "Never mind").clicked() {
                    st.ask_open = false;
                }
            });
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn no_game() -> Value {
        json!({
            "game": null, "busy": "", "refusal": "",
            "difficulties": { "easy": { "name": "Easy", "what": "Fewer hearts." }, "normal": { "name": "Normal", "what": "The usual game." }, "hard": { "name": "Hard", "what": "More hearts." } },
            "saved": [{ "id": "abcd-1234", "title": "The quiet freighter", "setting": "Space.", "pace": "evening", "scenes": 1, "at": 5, "status": "paused", "party": ["Wren", "Bob"] }],
            "starts": [
                { "id": "miller", "setting": "fantasy", "name": "The miller's daughter", "hook": "A girl vanished." },
                { "id": "freighter", "setting": "space", "name": "The quiet freighter", "hook": "Every light on." }
            ],
            "extras": { "dice": true, "sounds": false },
            "settings": { "difficulty": "hard", "rules": { "map": true, "coins": false } }
        })
    }

    fn in_game() -> Value {
        json!({
            "type": "adventure", "ev": "state",
            "game": {
                "id": "abcd-1234", "title": "The quiet freighter", "settingText": "Space.", "status": "playing", "turn": 0, "round": 2,
                "party": [{ "id": "you", "name": "Wren", "who": "you", "className": "Rogue", "hearts": 4, "max": 5 }, { "id": "b1", "name": "Bob", "who": "bob", "className": "Wizard", "hearts": 5 }],
                "foes": [{ "id": "f1", "name": "Rat", "hearts": 0, "max": 2 }, { "id": "f2", "name": "Pirate", "hearts": 3, "max": 3 }],
                "log": [{ "who": "gm", "text": "\u{1F3B2} **The hatch** opens." }],
                "cards": ["attack", "talk"], "second": { "attack": { "card": "attack", "ask": "How?", "choices": ["Dagger"], "free": "Something else" } },
                "odds": { "attack": { "need": 11, "hit": 50, "any": 75, "words": "even odds" }, "talk": { "need": 21, "hit": 0 } },
                "scenes": [{ "n": 1, "title": "The hatch" }]
            },
            "busy": "", "waitingFor": "you", "asking": false, "takeBack": null
        })
    }

    #[test]
    fn a_state_event_replaces_the_view_and_clears_the_stream() {
        let mut a = Adv { view: no_game(), loaded: true, ..Default::default() };
        a.live.push(("gm".into(), "old".into()));
        a.picked = Some(Picked { card: "talk".into(), ..Default::default() });
        assert!(a.apply_event(&in_game()));
        assert!(a.live.is_empty());
        assert_eq!(s(game(&a.view).unwrap(), "title"), "The quiet freighter");
        assert!(a.view.get("type").is_none() && a.view.get("ev").is_none(), "event keys stay out of the view");
        assert!(a.picked.is_some(), "still your turn: the picked card stays");
        // Your turn is over: the picked card and the Ask box go.
        let mut over = in_game();
        over["waitingFor"] = Value::Null;
        a.ask_open = true;
        a.apply_event(&over);
        assert!(a.picked.is_none() && !a.ask_open);
    }

    #[test]
    fn tokens_stream_per_speaker_and_hide_the_secret_block() {
        let mut a = Adv { view: in_game(), loaded: true, ..Default::default() };
        for (who, t) in [("gm", "The door "), ("b1", "I cast "), ("gm", "creaks.<<<{\"hp\":1}")] {
            a.apply_event(&json!({ "type": "adventure", "ev": "token", "who": who, "text": t }));
        }
        assert_eq!(a.live.len(), 2);
        assert_eq!(live_text(&a.live[0].1), "The door creaks.");
        assert_eq!((a.who_name("gm"), a.who_name("b1"), a.who_name("ask"), a.who_name("zz")), ("Game master".into(), "Bob".into(), "The game master answers".into(), "A player".into()));
        assert!(!a.apply_event(&json!({ "type": "chat", "ev": "token", "text": "x" })), "other features' events are left alone");
    }

    #[test]
    fn rolls_fate_standin_and_announce() {
        let mut a = Adv { view: in_game(), loaded: true, ..Default::default() };
        a.apply_event(&json!({ "type": "adventure", "ev": "roll", "who": "you", "name": "Wren", "card": "attack", "text": "17, a hit \u{2694}", "hit": { "id": "f2", "hearts": 1 } }));
        assert_eq!(a.roll.as_deref(), Some("Wren: 17, a hit"));
        assert_eq!(n(&list(game(&a.view).unwrap(), "foes")[1], "hearts", 9), 1, "the foe's hearts follow the hit");
        a.apply_event(&json!({ "type": "adventure", "ev": "fate", "who": "you", "name": "Wren" }));
        assert_eq!(a.fate.as_deref(), Some("Wren"));
        a.apply_event(&json!({ "type": "adventure", "ev": "standin", "text": "Bob is away; the game master plays him." }));
        assert_eq!(a.msg, "Bob is away; the game master plays him.");
        a.apply_event(&json!({ "type": "adventure", "ev": "announce", "text": "Scene 2" }));
        assert_eq!(a.announce.as_deref(), Some("Scene 2"));
        assert!(!a.apply_event(&json!({ "type": "adventure", "ev": "reward" })));
    }

    #[test]
    fn replies_merge_errors_show_and_end_asks_again() {
        let mut a = Adv::default();
        assert!(!a.apply_reply(VIEW, Ok(no_game())));
        assert!(a.loaded && game(&a.view).is_none());
        a.pending = Some(START.into());
        assert!(!a.apply_reply(START, Err("A game is already on. Pause or end it first.".into())));
        assert_eq!((a.pending.clone(), a.msg.as_str()), (None, "A game is already on. Pause or end it first."));
        a.apply_reply(CONTINUE, Ok(in_game()));
        assert!(a.msg.is_empty() && game(&a.view).is_some());
        assert!(a.apply_reply(END, Ok(json!({ "game": null }))));
        assert!(game(&a.view).is_none());
        assert_eq!(list(&a.view, "saved").len(), 1, "keys the answer doesn't carry are kept");
    }

    #[test]
    fn the_start_body_is_what_bobs_page_sends() {
        let v = no_game();
        let mut f = StartForm { name: "  Wren ".into(), cls: "rogue".into(), story: "miller".into(), ..Default::default() };
        let b = start_body(&f, &v);
        assert_eq!(b["you"], json!({ "name": "Wren", "cls": "rogue", "trait": "", "armour": "some", "look": "", "charId": "" }));
        assert_eq!((b["setting"].as_str(), b["story"].as_str(), b["pace"].as_str(), b["settingText"].as_str()), (Some("fantasy"), Some("miller"), Some("evening"), Some("")));
        assert_eq!(b["difficulty"], "hard", "the difficulty Bob remembers, until one is picked");
        assert_eq!(b["rules"], json!({ "map": true, "coins": false }));
        assert_eq!(b["extras"], json!({ "dice": true, "sounds": false }));
        assert_eq!((b["friends"].as_array().unwrap().len(), b["bobs"].as_array().unwrap().len()), (0, 0));
        // Picking Space lets the fantasy story go; your own setting sends its words.
        f.set_setting("space", &v);
        assert!(f.story.is_empty());
        f.story = "freighter".into();
        f.set_setting("pick", &v);
        assert_eq!(f.story, "freighter", "Pick for me takes any story");
        f.set_setting("own", &v);
        f.setting_text = " a haunted train ".into();
        f.name.clear();
        f.difficulty = "easy".into();
        let b = start_body(&f, &json!({}));
        assert_eq!((b["settingText"].as_str(), b["you"]["name"].as_str(), b["difficulty"].as_str()), (Some("a haunted train"), Some("Hero"), Some("easy")));
        assert_eq!(b["rules"], json!({}));
    }

    #[test]
    fn act_bodies() {
        let v = in_game();
        let g = game(&v).unwrap();
        let p = Picked { card: "attack".into(), pick: Some("Dagger".into()), target: String::new() };
        assert_eq!(act_body(&p, " quick ", g), json!({ "card": "attack", "pick": "Dagger", "flair": "quick", "target": "Pirate" }), "aims at the first foe still up");
        let p = Picked { card: "attack".into(), pick: Some(String::new()), target: "Rat".into() };
        assert_eq!(act_body(&p, "", g)["target"], "Rat");
        let p = Picked { card: "talk".into(), target: "Rat".into(), ..Default::default() };
        assert_eq!(act_body(&p, "", g), json!({ "card": "talk", "pick": "", "flair": "", "target": "" }));
        assert_eq!(say_body("  I run  "), Some(json!({ "card": "say", "words": "I run" })));
        assert_eq!(say_body("   "), None);
    }

    #[test]
    fn lines_for_the_table() {
        let mut v = in_game();
        let g = game(&v).unwrap().clone();
        assert_eq!(odds_line(&g, "attack").as_deref(), Some("11+, 50%"));
        assert_eq!(odds_line(&g, "talk").as_deref(), Some("no hit, 0%"));
        assert_eq!(odds_line(&g, "run"), None);
        assert_eq!(story_text(s(&list(&g, "log")[0], "text")), "The hatch opens.");
        assert_eq!(story_text("# Scene two\nThey run.<<<{}"), "Scene two\nThey run.");
        assert_eq!(busy_line(&v), None);
        v["busy"] = json!("gm");
        assert_eq!(busy_line(&v).as_deref(), Some("The game master is thinking."));
        v["busy"] = json!("player");
        assert_eq!(busy_line(&v).as_deref(), Some("Wren is deciding."));
        v["busy"] = json!("prep");
        v["game"]["prep"] = json!({ "what": "painting the tavern", "done": 1, "total": 3 });
        assert_eq!(busy_line(&v).as_deref(), Some("Setting the table: painting the tavern (2 of 3)"));
        assert_eq!((card_name("look"), card_stat("look"), card_name("dance")), ("Look closer".into(), "Wits", "Dance".into()));
    }

    /// A page spec for tests, with no plugin folder behind it.
    pub(crate) fn spec(view: &str) -> PageSpec {
        PageSpec { plugin: "adventure".into(), plugin_name: "Adventure".into(), id: "adventure", title: "Adventure", icon: "dice", view: view.into(), dir: Default::default(), data: Value::Null }
    }

    /// Draws a page for a few frames with no window and no brain (nothing is clicked, so nothing is sent).
    pub(crate) fn draw(page: &mut dyn Page) {
        let ctx = egui::Context::default();
        lightsmith_ui::install(&ctx, lightsmith_ui::tokens::Theme::dark());
        // Port 9 (discard): nothing listens, and nothing is called anyway.
        let (mut cx, _rx) = Ctx::new(lightsmith_shell::Brain::new(9), || {});
        for _ in 0..3 {
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| page.show(ui, &mut cx));
        }
    }

    #[test]
    fn every_screen_draws_without_a_window() {
        let mut p = AdventureView::new(spec("adventure"));
        draw(&mut p);
        p.st.apply_reply(VIEW, Err("Can't reach Bob's brain. Is he still running?".into()));
        draw(&mut p);
        let mut v = no_game();
        v["refusal"] = json!("No brain is equipped yet.");
        p.st.apply_reply(VIEW, Ok(v));
        p.d.delete_ask = "abcd-1234".into();
        p.d.form.setting = "own".into();
        draw(&mut p);
        p.st.apply_event(&in_game());
        p.st.apply_event(&json!({ "type": "adventure", "ev": "token", "who": "gm", "text": "The door" }));
        p.st.fate = Some("Wren".into());
        draw(&mut p);
        p.st.picked = Some(Picked { card: "attack".into(), ..Default::default() });
        draw(&mut p);
        p.st.picked.as_mut().unwrap().pick = Some("Dagger".into());
        p.st.ask_open = true;
        draw(&mut p);
        let mut paused = in_game();
        paused["game"]["status"] = json!("paused");
        paused["busy"] = json!("prep");
        paused["game"]["prep"] = json!({ "what": "music", "done": 0, "total": 2 });
        p.st.apply_event(&paused);
        p.d.end_ask = true;
        draw(&mut p);
        assert!(p.st.pending.is_none(), "drawing alone sends nothing");
    }

    #[test]
    fn no_emoji_in_the_views_own_words() {
        for (_, nm) in SETTINGS.iter().chain(PACES) { assert_eq!(plain(nm), *nm); }
        for (_, nm, st) in CARDS.iter().chain(CLASSES) { assert_eq!((plain(nm), plain(st)), (nm.to_string(), st.to_string())); }
        let src = include_str!("adventure.rs");
        assert!(src.chars().all(|c| (c as u32) < 0x2000), "the source itself has no emoji or symbols outside the escapes");
    }
}
