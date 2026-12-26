//! Lightsmith's settings page and first-run setup, connected to the brain.
//!
//! Every setting in `crates/ui/settings-catalog.json` is read and saved through the brain's API, at the place `routes.json`
//! names (ROUTES.md). A save is read back from the brain, so what the page shows is what the brain kept. Turning on
//! anything that sends data off the computer shows the brain's privacy card first. Settings Bob kept in its web page
//! (`local` in the route map) are kept in Lightsmith's own preferences file.
//!
//! A setting that holds more than one value (presets, cleanup rules, linked devices and the like) opens
//! as a form described in `forms.json` (FORMS.md). Back up or restore, the Health page and Pair a phone open panels of
//! their own (`lightsmith_ui::panels`). The few that have neither yet open as plain JSON.
//!
//! On a fresh profile (the brain's `setupDone` is false) the page opens the 8-card setup instead.
pub mod client;
pub mod routes;
pub mod setup;

use lightsmith_shell::{Ctx, Findable, Page, Reply, Slot};
use lightsmith_ui::form::Form;
use lightsmith_ui::mesh_files::MeshFiles;
use lightsmith_ui::connect_panels as connect;
use lightsmith_ui::mesh_status::MeshStatus;
use lightsmith_ui::looked_up::LookedUp;
use lightsmith_ui::panels::{Backup, Health, Library, Phone, Devices, Rented, Heads, Request, Serverless};
use lightsmith_ui::lock_reset::PasscodeReset;
use lightsmith_ui::people::{Lock, People};
use lightsmith_ui::screens::{catalog, Settings, Setup};
use lightsmith_ui::themes;
use lightsmith_ui::tokens::Theme;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, Kind, Status};
use routes::{resolve, Route};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;

const ID: &str = "settings";

/// Lightsmith's own preferences file: the settings Bob kept in its browser storage.
#[derive(Debug, Default)]
pub struct LocalPrefs { pub path: Option<PathBuf>, pub values: Map<String, Value> }

impl LocalPrefs {
    /// `LIGHTSMITH_PREFS`, or prefs.json in the platform's settings folder.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("LIGHTSMITH_PREFS") { return Some(p.into()); }
        let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) }
            else if cfg!(target_os = "macos") { std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support")) }
            else { std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))) };
        base.map(|b| b.join("Lightsmith").join("prefs.json"))
    }
    pub fn open(path: Option<PathBuf>) -> Self {
        let values = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Value>(&t.replace('\r', "")).ok())
            .and_then(|v| v.as_object().cloned()).unwrap_or_default();
        LocalPrefs { path, values }
    }
    pub fn set(&mut self, key: &str, v: Value) -> Result<(), String> {
        self.values.insert(key.into(), v);
        let Some(p) = &self.path else { return Ok(()) };
        if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        std::fs::write(p, serde_json::to_string_pretty(&self.values).unwrap_or_default()).map_err(|e| e.to_string())
    }
}

/// A brain call the page wants made. The page turns each into a `Ctx::spawn`; the tests look at them directly.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Get { route: String },
    Save { key: String, route: String, body: Value, privacy_ok: String },
    Post { tag: String, route: String, body: Value },
    /// A call one of the panels (backup, health, phone) asked for.
    Panel(Request),
}

/// The settings that open a panel of their own rather than a form.
pub enum Panel {
    Backup(Backup), Health(Health), Phone(Phone), Serverless(Serverless), Library(Library), LookedUp(LookedUp), Devices(Devices), MeshStatus(MeshStatus), Rented(Rented), Heads(Heads), MeshFiles(MeshFiles),
    People(People), Lock(Lock), Reset(PasscodeReset),
    Telegram(connect::Telegram), Discord(connect::Discord), Email(connect::Email), Calendars(connect::Calendars), WebServices(connect::WebServices), PasswordCheck(connect::PasswordCheck),
}

/// The same words for whichever panel is open: `$p` is a panel with its own queue, `$c` one that shares a desk.
macro_rules! each {
    ($me:expr, $p:ident => $own:expr, $c:ident => $desk:expr) => {
        match $me {
            Panel::Backup($p) => $own, Panel::Health($p) => $own, Panel::Phone($p) => $own, Panel::Serverless($p) => $own, Panel::Library($p) => $own, Panel::LookedUp($p) => $own,
            Panel::Devices($p) => $own, Panel::MeshStatus($p) => $own, Panel::Rented($p) => $own, Panel::Heads($p) => $own, Panel::MeshFiles($p) => $own, Panel::People($p) => $own, Panel::Lock($p) => $own, Panel::Reset($p) => $own,
            Panel::Telegram($c) => $desk, Panel::Discord($c) => $desk, Panel::Email($c) => $desk, Panel::Calendars($c) => $desk, Panel::WebServices($c) => $desk, Panel::PasswordCheck($c) => $desk,
        }
    };
}

impl Panel {
    /// The panel an action row opens.
    fn of(key: &str) -> Option<Panel> {
        Some(match key {
            "action.backup" => Panel::Backup(Backup::open()),
            "action.healthPage" => Panel::Health(Health::open()),
            "action.pairPhone" => Panel::Phone(Phone::open()),
            "action.serverless" => Panel::Serverless(Serverless::open()),
            "action.knowledgeLibrary" => Panel::Library(Library::open()),
            "action.lookedUp" => Panel::LookedUp(LookedUp::open()),
            "action.meshStatus" => Panel::MeshStatus(MeshStatus::open()),
            "action.pairDevice" => Panel::Devices(Devices::open()),
            "rentals" => Panel::Rented(Rented::open()),
            "action.chatHeads" => Panel::Heads(Heads::open()),
            "action.meshFiles" => Panel::MeshFiles(MeshFiles::open()),
            "action.people" => Panel::People(People::open()),
            "action.passcodeReset" => Panel::Reset(PasscodeReset::open()),
            "action.telegram" => Panel::Telegram(connect::Telegram::open()),
            "action.discord" => Panel::Discord(connect::Discord::open()),
            "action.emailAccount" => Panel::Email(connect::Email::open()),
            "action.calendars" => Panel::Calendars(connect::Calendars::open()),
            "action.webServices" => Panel::WebServices(connect::WebServices::open()),
            "action.passwordCheck" => Panel::PasswordCheck(connect::PasswordCheck::open()),
            _ => return None,
        })
    }
    fn out(&mut self) -> Vec<Request> { each!(self, p => std::mem::take(&mut p.out), c => std::mem::take(&mut c.desk.out)) }
    /// Whether it changes settings that also have rows on the page (the bots and accounts).
    fn connects(&self) -> bool { each!(self, _p => false, _c => true) }
    fn closed(&self) -> bool { each!(self, p => p.closed, c => c.desk.closed) }
    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) { each!(self, p => p.answer(what, r), c => c.answer(what, r)) }
    pub fn show(&mut self, ctx: &egui::Context) { each!(self, p => p.show(ctx), c => c.show(ctx)) }
}

/// Why a setting's shown value is kept as you set it, instead of taken from a read that answers now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// Its save hasn't been answered (or waits on a privacy card): every read is older than the change.
    Posting,
    /// Its save was answered once `n` reads had been sent: only a read sent after that shows what the brain kept.
    After(u64),
}

/// A privacy card waiting for an answer: the change that asked for it and the brain's cards.
#[derive(Clone, Debug)]
pub struct Privacy { pub key: String, pub value: Value, pub cards: Vec<Value> }

/// The forms in `forms.json`, by setting key.
pub fn shipped_forms() -> Value { serde_json::from_str(include_str!("../forms.json")).expect("forms.json is valid") }

/// How the window looks, from the Appearance settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look { pub theme: Theme, pub zoom: f32, pub motion: bool }

/// The accent colours of the Dark and Light themes (the brain's lamp names).
pub fn accent(lamp: &str, dark: bool) -> egui::Color32 {
    let h: u32 = match (lamp, dark) {
        ("mercury", true) => 0x4f8cff, ("mercury", false) => 0x2457c5,
        ("thallium", true) => 0x10b981, ("thallium", false) => 0x0b7a55,
        ("neon", true) => 0xf43f5e, ("neon", false) => 0xb4234a,
        (_, true) => 0xe0a84e, (_, false) => 0x8f5e12,
    };
    egui::Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8)
}

/// egui has no reduced-motion signal; "Follow system" animates until it does.
fn system_reduced_motion() -> bool { false }

/// Puts a look on the window: the theme (live), the text size and animations.
pub fn apply_look(ctx: &egui::Context, l: &Look) {
    lightsmith_ui::set_theme(ctx, l.theme);
    ctx.set_zoom_factor(l.zoom);
    ctx.global_style_mut(|s| s.animation_time = if l.motion { 1.0 / 12.0 } else { 0.0 });
}

/// A setting with no form yet, edited as JSON (the model and speed rows, until their own pages replace them).
#[derive(Clone, Debug)]
pub struct Editor { pub key: String, pub title: String, pub text: String, pub error: String, pub send: Option<String> }

/// Everything between the settings screen and the brain, with no drawing: what to fetch, what an answer means,
/// what a change sends.
pub struct Wiring {
    pub routes: Value,
    pub screen: Settings,
    pub local: LocalPrefs,
    pub privacy: Option<Privacy>,
    pub editor: Option<Editor>,
    pub forms: Value,
    pub form: Option<Form>,
    pub panel: Option<Panel>,
    /// Last answer per GET route.
    pub answers: HashMap<String, Value>,
    /// What each save asked for, until the read-back shows whether the brain kept it.
    pub wanted: HashMap<String, Value>,
    /// Settings whose save is under way. A read sent before the save landed (the page's first reads, another
    /// switch's read-back) would show the old value and call the save failed: the switch seemed not to work on the
    /// first try. Those reads leave a held setting alone.
    pub hold: HashMap<String, Hold>,
    /// Reads sent so far; each read carries its number.
    pub sent: u64,
    /// Pages to bring forward (from action rows).
    pub go_to: Option<&'static str>,
    /// Set when "Run setup again" is pressed.
    pub run_setup: bool,
    /// Action rows that need a second press to confirm (removing the app).
    pub confirm: Option<String>,
    keys: Vec<String>,
    rows: HashMap<String, Value>,
}

impl Wiring {
    pub fn new(routes: Value, catalog: Value, local: LocalPrefs) -> Self {
        let screen = Settings::new(catalog);
        let keys: Vec<String> = screen.catalog.iter().filter(|r| r["type"] != "merge").filter_map(|r| r["key"].as_str().map(str::to_string)).collect();
        let rows = screen.catalog.iter().filter_map(|r| Some((r["key"].as_str()?.to_string(), r.clone()))).collect();
        let mut w = Wiring { routes, screen, local, privacy: None, editor: None, forms: shipped_forms(), form: None, panel: None, answers: HashMap::new(), wanted: HashMap::new(), hold: HashMap::new(), sent: 0, go_to: None, run_setup: false, confirm: None, keys, rows };
        let locals: Vec<(String, Value)> = w.keys.iter().filter(|k| w.route(k).local).filter_map(|k| Some((k.clone(), w.local.values.get(k)?.clone()))).collect();
        for (k, v) in locals { w.screen.load(&k, v); }
        w
    }

    pub fn route(&self, key: &str) -> Route { resolve(&self.routes, key) }

    /// The reads that fill the whole page.
    pub fn start(&self) -> Vec<Call> { routes::reads(&self.routes, &self.keys).into_iter().map(|route| Call::Get { route }).collect() }

    /// Numbers the next read (the page sends it in the read's tag).
    pub fn get_sent(&mut self) -> u64 { self.sent += 1; self.sent }

    /// An answer to the newest read of `route`.
    pub fn on_get(&mut self, route: &str, answer: Value) { self.on_get_at(route, u64::MAX, answer) }

    /// Whether read number `seq` may show `key`'s value: not while its save is under way, nor a read sent before the
    /// save landed. The first read that may, ends the hold.
    fn may_show(&mut self, key: &str, seq: u64) -> bool {
        match self.hold.get(key) {
            None => true,
            Some(Hold::Posting) => false,
            Some(Hold::After(n)) if seq <= *n => false,
            Some(Hold::After(_)) => { self.hold.remove(key); true }
        }
    }

    /// An answer to read number `seq` (`on_get` for the newest): every setting, secret flag and option list that
    /// lives there.
    pub fn on_get_at(&mut self, route: &str, seq: u64, answer: Value) {
        for k in self.keys.clone() {
            let r = self.route(&k);
            if r.local || r.action.is_some() { continue; }
            if r.get == route && r.write_only.is_none() && self.may_show(&k, seq) {
                if let Some(v) = r.read_from(&answer) {
                    if let Some(want) = self.wanted.remove(&k) {
                        let kept = v == want;
                        self.screen.notes.insert(k.clone(), if kept { (Status::Ok, if r.restart { "Saved. Applies after a restart.".into() } else { "Saved.".into() }) } else { (Status::Warn, self.screen.notes.get(&k).filter(|n| n.0 == Status::Bad).map(|n| n.1.clone()).unwrap_or_else(|| "Not saved: the brain kept the previous value.".into())) });
                    }
                    self.screen.load(&k, v);
                }
            }
            if r.saved_route().as_deref() == Some(route) { if let Some(b) = r.saved_in(&answer) { self.screen.saved.insert(k.clone(), b); } }
            if r.options.as_ref().and_then(|o| o.get("get")).and_then(|g| g.as_str()) == Some(route) {
                if let Some(o) = r.options_from(&answer) { self.screen.options.insert(k.clone(), o); }
            }
        }
        if let Some(f) = self.form.as_mut() {
            f.sources.insert(route.into(), answer.clone());
            if f.own_route == route {
                if f.note.as_ref().is_some_and(|n| n.1 == "Loading.") { f.note = None; }
                let r = resolve(&self.routes, &f.key);
                let cur = r.read_from(&answer);
                if f.spec.get("items").is_some() { f.items = cur.clone().and_then(|v| v.as_array().cloned()).unwrap_or_default(); }
                if !f.dirty() && f.outcome.is_none() {
                    let mut fresh = Form::new(&f.key, f.spec.clone(), if f.spec.get("items").is_some() { None } else { cur }, route);
                    fresh.sources = std::mem::take(&mut f.sources);
                    fresh.items = std::mem::take(&mut f.items);
                    if fresh.note.is_none() { fresh.note = f.note.take().filter(|n| n.0 != Status::Busy); }
                    *f = fresh;
                }
            }
        }
        if route == "/api/settings" {
            let custom = answer["style"]["custom"].clone();
            self.screen.options.insert("style.theme".into(), themes::choices(&custom));
            // A theme id from Bob shows as the nearest of Lightsmith's; nothing is saved until you pick one.
            if let Some(id) = self.screen.values.get("style.theme").and_then(Value::as_str).map(str::to_string) {
                if !themes::choices(&custom).iter().any(|(i, _)| *i == id) { self.screen.load("style.theme", json!(if themes::resolve(&id, &custom, true).dark { "dark" } else { "light" })); }
            }
        }
        self.answers.insert(route.into(), answer);
    }

    /// What the window should look like now: theme, text size (as a zoom factor) and whether things animate.
    pub fn look(&self, system_dark: bool) -> Look {
        let v = |k: &str| self.screen.values.get(k).cloned().unwrap_or(Value::Null);
        let custom = self.answers.get("/api/settings").map(|a| a["style"]["custom"].clone()).unwrap_or(Value::Null);
        let id = v("style.theme").as_str().unwrap_or("system").to_string();
        let mut theme = themes::resolve(&id, &custom, system_dark);
        // The accent colour applies to Dark and Light, not to high contrast or your own themes.
        let yours = custom.as_array().is_some_and(|c| c.iter().any(|t| t["id"] == json!(id)));
        if !yours && (theme == Theme::dark() || theme == Theme::light()) { theme = theme.with_accent(accent(v("style.lamp").as_str().unwrap_or("sodium"), theme.dark)); }
        let zoom = (v("textSize").as_f64().unwrap_or(100.0).clamp(80.0, 160.0) / 100.0) as f32;
        let motion = match v("style.motion").as_str() { Some("off") => false, Some("system") => !system_reduced_motion(), _ => true };
        Look { theme, zoom, motion }
    }

    /// Opens the form for `key`, and reads what it shows fresh from the brain.
    pub fn open_form(&mut self, key: &str) -> Vec<Call> {
        let Some(spec) = self.forms["forms"].get(key).cloned() else { return vec![] };
        let r = self.route(key);
        let cur = self.answers.get(&r.get).and_then(|a| r.read_from(a));
        let mut f = Form::new(key, spec.clone(), if spec.get("items").is_some() { None } else { cur.clone() }, &r.get);
        if spec.get("items").is_some() { f.items = cur.and_then(|v| v.as_array().cloned()).unwrap_or_default(); }
        f.sources = self.answers.clone();
        f.note = Some((Status::Busy, "Loading.".into()));
        self.form = Some(f);
        let mut routes = vec![r.get.clone()];
        let text = spec.to_string();
        for part in text.split("\"route\":\"").skip(1) {
            let g = part.split('"').next().unwrap_or("").to_string();
            if g.starts_with("/api/") && !g.contains('{') && !routes.contains(&g) { routes.push(g); }
        }
        routes.into_iter().map(|route| Call::Get { route }).collect()
    }

    /// Save, Cancel and Remove in the open form.
    pub fn form_drain(&mut self) -> Vec<Call> {
        let Some(f) = self.form.as_mut() else { return vec![] };
        let mut out = Vec::new();
        let key = f.key.clone();
        let r = resolve(&self.routes, &key);
        let post = r.action.as_ref().and_then(|a| a.get("post")).and_then(Value::as_str).map(str::to_string);
        for item in std::mem::take(&mut f.removals) {
            let rm = &f.spec["items"]["remove"];
            let fill = |t: &str| item.as_object().into_iter().flatten().fold(t.to_string(), |acc, (k, v)| acc.replace(&format!("{{{}}}", k), &lightsmith_ui::form::shown(v)));
            let route = rm.get("route").and_then(Value::as_str).map(fill).or(post.clone()).unwrap_or_default();
            let body: Value = serde_json::from_str(&fill(&rm.get("body").cloned().unwrap_or(json!({})).to_string())).unwrap_or(json!({}));
            f.note = Some((Status::Busy, "Removing.".into()));
            out.push(Call::Post { tag: format!("form:{}", key), route, body });
        }
        match f.outcome.take() {
            Some(false) => { self.form = None; }
            Some(true) => match f.output() {
                Err(e) => f.note = Some((Status::Bad, e)),
                Ok(v) => {
                    let (route, body) = match &post { Some(p) if f.is_post() => (p.clone(), v), _ => (r.post.clone(), r.body(&v, self.answers.get(&r.get))) };
                    f.note = Some((Status::Busy, "Saving.".into()));
                    out.push(Call::Post { tag: format!("form:{}", key), route, body });
                }
            },
            None => {}
        }
        out
    }

    /// What the open panel asks for; closes it when Close is pressed, and follows a fix that opens a page.
    pub fn panel_drain(&mut self) -> Vec<Call> {
        let Some(p) = self.panel.as_mut() else { return vec![] };
        if let Panel::Health(h) = p {
            if let Some(page) = h.go_to.take() {
                match page.as_str() {
                    "chat" => self.go_to = Some("chat"), "lab" => self.go_to = Some("lab"), "plugins" => self.go_to = Some("plugins"),
                    // A Settings section (the panel closes on it) or a Settings action (it takes the panel's place).
                    x if x.starts_with("section:") => { open_found(&mut self.screen, x); self.panel = None; return vec![]; }
                    x if x.starts_with("action.") => { self.panel = None; return self.action(x); }
                    _ => h.note = (Status::Off, "That page is not in Lightsmith yet.".into()),
                }
            }
        }
        let out = p.out().into_iter().map(Call::Panel).collect();
        let (closed, connects, lock) = (p.closed(), p.connects(), matches!(p, Panel::Lock(_)));
        let mut out: Vec<Call> = out;
        if closed || self.go_to.is_some() { self.panel = None; }
        // What an account or bot panel changed shows on the rows behind it.
        if closed && connects { out.extend(self.start()); }
        // The passcode lock's switch shows what the brain kept, whether the passcode went in or the panel was closed.
        if closed && lock { out.push(Call::Get { route: "/api/lock".into() }); }
        out
    }

    pub fn on_panel(&mut self, what: &str, result: Result<(u16, Value), String>) -> Vec<Call> {
        if let Some(p) = self.panel.as_mut() { p.answer(what, result); }
        self.panel_drain()
    }

    /// The brain's answer to a form's save or remove. A form that adds items stays open for the next one.
    pub fn on_form(&mut self, key: &str, result: Result<(u16, Value), String>) -> Vec<Call> {
        let r = self.route(key);
        let refused = match &result { Err(e) => Some(e.clone()), Ok((st, body)) => client::refusal(*st, body) };
        let again = vec![Call::Get { route: r.get.clone() }];
        let Some(f) = self.form.as_mut().filter(|f| f.key == key) else { return again };
        match refused {
            Some(why) => { f.note = Some((Status::Bad, format!("Not saved: {}", why))); }
            None if f.spec.get("items").is_some() => { f.reset(); f.note = Some((Status::Ok, "Done.".into())); }
            None => {
                self.form = None;
                self.screen.notes.insert(key.into(), (Status::Ok, if r.restart { "Saved. Applies after a restart.".into() } else { "Saved.".into() }));
            }
        }
        again
    }

    fn save(&mut self, key: &str, v: Value, privacy_ok: &str) -> Option<Call> {
        let r = self.route(key);
        if r.local {
            let note = match self.local.set(key, v) { Ok(()) => (Status::Ok, "Saved.".to_string()), Err(e) => (Status::Bad, format!("Not saved: {}", e)) };
            self.screen.notes.insert(key.into(), note);
            return None;
        }
        self.screen.notes.insert(key.into(), (Status::Busy, "Saving.".into()));
        if r.write_only.is_none() { self.wanted.insert(key.into(), v.clone()); self.hold.insert(key.into(), Hold::Posting); }
        let body = r.body(&v, self.answers.get(&r.get));
        Some(Call::Save { key: key.into(), route: r.post.clone(), body, privacy_ok: privacy_ok.into() })
    }

    /// Turns the screen's edits and button presses into calls.
    pub fn drain(&mut self) -> Vec<Call> {
        let mut out = Vec::new();
        for (k, v) in std::mem::take(&mut self.screen.changes) {
            // The passcode lock needs its passcode typed first, on or off.
            if k == "lock.enabled" { self.panel = Some(Panel::Lock(Lock::open(v == json!(true)))); continue; }
            if let Some(c) = self.save(&k, v, "") { out.push(c); }
        }
        for k in std::mem::take(&mut self.screen.actions) { out.extend(self.action(&k)); }
        out
    }

    /// An action row was pressed.
    pub fn action(&mut self, key: &str) -> Vec<Call> {
        if key == "action.setup" { self.run_setup = true; return vec![]; }
        if self.forms["forms"].get(key).is_some() { return self.open_form(key); }
        if let Some(p) = Panel::of(key) { self.panel = Some(p); return self.panel_drain(); }
        let r = self.route(key);
        let title = self.rows.get(key).and_then(|x| x["label"].as_str()).unwrap_or(key).to_string();
        let a = r.action.clone().unwrap_or(Value::Null);
        if let Some(route) = a.get("post").and_then(|p| p.as_str()) {
            let body = a.get("body").cloned().unwrap_or(json!({}));
            // A request with blanks to fill (add a device, add a coding agent) opens as a form to edit first.
            if body.as_object().is_some_and(|o| o.values().any(|v| v.is_object())) {
                self.editor = Some(Editor { key: key.into(), title, text: serde_json::to_string_pretty(&body).unwrap_or_default(), error: String::new(), send: Some(route.into()) });
                return vec![];
            }
            if key == "action.uninstall" && self.confirm.as_deref() != Some(key) {
                self.confirm = Some(key.into());
                self.screen.notes.insert(key.into(), (Status::Warn, "Press again to remove the app. Your models and notes stay.".into()));
                return vec![];
            }
            self.confirm = None;
            self.screen.notes.insert(key.into(), (Status::Busy, "Working.".into()));
            return vec![Call::Post { tag: format!("action:{}", key), route: route.into(), body }];
        }
        // An object Bob edited in its own panel: edit it here as JSON, read and saved through its route.
        if self.routes["keys"].get(key).is_some_and(|e| e.get("write").is_some() || e.get("read").is_some()) {
            let cur = self.answers.get(&r.get).and_then(|a| r.read_from(a)).unwrap_or(json!({}));
            self.editor = Some(Editor { key: key.into(), title, text: serde_json::to_string_pretty(&cur).unwrap_or_default(), error: String::new(), send: None });
            return vec![];
        }
        if let Some(p) = a.get("goTo").and_then(|g| g.as_str()) {
            self.go_to = match p { "chat" => Some("chat"), "lab" => Some("lab"), "plugins" => Some("plugins"), "models" => Some("models"), _ => None };
            if self.go_to.is_none() { self.screen.notes.insert(key.into(), (Status::Off, "Not available in Lightsmith yet.".into())); }
        }
        vec![]
    }

    /// Save or Cancel in the JSON editor.
    pub fn editor_done(&mut self, save: bool) -> Vec<Call> {
        let Some(mut ed) = self.editor.take() else { return vec![] };
        if !save { return vec![]; }
        match serde_json::from_str::<Value>(&ed.text) {
            Err(e) => { ed.error = format!("Not valid JSON: {}", e); self.editor = Some(ed); vec![] }
            Ok(v) => match ed.send {
                Some(route) => { self.screen.notes.insert(ed.key.clone(), (Status::Busy, "Working.".into())); vec![Call::Post { tag: format!("action:{}", ed.key), route, body: v }] }
                None => self.save(&ed.key, v, "").into_iter().collect(),
            },
        }
    }

    /// The answer to a save: kept, refused, or waiting for a privacy card. Returns the read-back to make.
    pub fn on_saved(&mut self, key: &str, value: Value, result: Result<(u16, Value), String>) -> Vec<Call> {
        let r = self.route(key);
        let back = vec![Call::Get { route: r.saved_route().unwrap_or_else(|| r.get.clone()) }];
        // Answered: reads sent from now on show what the brain kept. A privacy card keeps the hold until it's answered.
        let waits = matches!(&result, Ok((428, body)) if body.get("privacy").is_some_and(|p| p.is_array()));
        if !waits && self.hold.contains_key(key) { self.hold.insert(key.into(), Hold::After(self.sent)); }
        match result {
            Err(e) => { self.wanted.remove(key); self.screen.notes.insert(key.into(), (Status::Bad, e)); back }
            Ok((428, body)) if body.get("privacy").is_some_and(|p| p.is_array()) => {
                self.wanted.remove(key);
                self.screen.notes.insert(key.into(), (Status::Warn, "Waiting for your answer on the privacy card.".into()));
                self.privacy = Some(Privacy { key: key.into(), value, cards: body["privacy"].as_array().cloned().unwrap_or_default() });
                vec![]
            }
            Ok((status, body)) => {
                if let Some(why) = client::refusal(status, &body) { self.screen.notes.insert(key.into(), (Status::Bad, format!("Not saved: {}", why))); }
                else if r.write_only.is_some() { self.screen.notes.insert(key.into(), (Status::Ok, "Saved.".into())); }
                back
            }
        }
    }

    /// The privacy card's answer: turn it on (the same change, confirmed) or cancel (read the real value back).
    pub fn privacy_done(&mut self, allow: bool) -> Vec<Call> {
        let Some(p) = self.privacy.take() else { return vec![] };
        if allow {
            let ids: Vec<&str> = p.cards.iter().filter_map(|c| c["id"].as_str()).collect();
            let ok = ids.join(",");
            self.save(&p.key, p.value, &ok).into_iter().collect()
        } else {
            self.screen.notes.insert(p.key.clone(), (Status::Off, "Left off.".into()));
            self.hold.insert(p.key.clone(), Hold::After(self.sent));
            vec![Call::Get { route: self.route(&p.key).get }]
        }
    }

    pub fn on_action(&mut self, key: &str, result: Result<(u16, Value), String>) -> Vec<Call> {
        let note = match &result {
            Err(e) => (Status::Bad, e.clone()),
            Ok((st, body)) => match client::refusal(*st, body) { Some(w) => (Status::Bad, w), None => (Status::Ok, done(body)) },
        };
        self.screen.notes.insert(key.into(), note);
        let r = self.route(key);
        if self.answers.contains_key(&r.get) { vec![Call::Get { route: r.get }] } else { vec![] }
    }
}

/// What an action that worked says. Check now tells what it found.
fn done(body: &Value) -> String {
    let Some(ran) = body.get("ran").filter(|r| r.is_object()) else { return "Done.".into() };
    if ran["busy"] == json!(true) { return "A check-in is already running.".into(); }
    let titles: Vec<&str> = ran["needs"].as_array().into_iter().flatten().filter_map(|n| n["title"].as_str()).collect();
    let mut s = if titles.is_empty() { "Checked. Nothing needs your attention.".to_string() } else { format!("Needs your attention: {}.", titles.join("; ")) };
    if let Some(n) = ran["ownNote"].as_str().filter(|n| !n.is_empty()) { s.push_str(&format!(" {n}")); }
    s
}

/// The first-run setup and what it needs from the brain.
#[derive(Default)]
struct SetupState { screen: Setup, plan: setup::Plan, models: Value, home: String, running: bool, error: String, pack: String, left: Value }

pub struct SettingsPage {
    w: Wiring,
    /// The look last put on the window.
    applied: Option<Look>,
    setup: Option<SetupState>,
    pending: usize,
}

impl SettingsPage {
    pub fn new() -> Self { Self::with(routes::shipped(), catalog(), LocalPrefs::open(LocalPrefs::default_path())) }
    pub fn with(routes: Value, catalog: Value, local: LocalPrefs) -> Self { SettingsPage { w: Wiring::new(routes, catalog, local), applied: None, setup: None, pending: 0 } }

    fn run(&mut self, calls: Vec<Call>, cx: &mut Ctx) {
        for c in calls {
            let base = cx.brain.base.clone();
            self.pending += 1;
            match c {
                Call::Get { route } => { let n = self.w.get_sent(); cx.spawn(ID, format!("get:{}:{}", n, route), move |_| wrap(client::call(&base, "GET", &route, None, ""))) }
                Call::Save { key, route, body, privacy_ok } => {
                    let value = self.w.screen.values.get(&key).cloned().unwrap_or(Value::Null);
                    let tag = json!({ "save": key, "value": value }).to_string();
                    cx.spawn(ID, tag, move |_| wrap(client::call(&base, "POST", &route, Some(&body), &privacy_ok)))
                }
                Call::Post { tag, route, body } => cx.spawn(ID, tag, move |_| wrap(client::call(&base, "POST", &route, Some(&body), ""))),
                Call::Panel(r) => cx.spawn(ID, format!("panel:{}", r.what), move |_| wrap(client::call(&base, r.method, &r.route, if r.method == "GET" { None } else { Some(&r.body) }, &r.privacy_ok))),
            }
        }
    }

    fn open_setup(&mut self, cx: &mut Ctx) {
        self.setup = Some(SetupState { screen: Setup { wait: Some("Checking your hardware.".into()), ..Default::default() }, ..Default::default() });
        cx.go_to = Some(ID);
        for (tag, route) in [("setup:hw", "/api/hardware"), ("setup:home", "/api/home")] {
            let base = cx.brain.base.clone();
            cx.spawn(ID, tag, move |_| wrap(client::call(&base, "GET", route, None, "")));
        }
        // Models and engines already on the drives, before any download is offered.
        if let Some(st) = self.setup.as_mut() { st.screen.searching = true; }
        let base = cx.brain.base.clone();
        cx.spawn(ID, "setup:find", move |_| wrap(client::call(&base, "POST", "/api/models/find-on-drives", Some(&json!({ "once": true })), "")));
    }

    /// Reads the model list for setup; `after` when the drive search has ended.
    fn setup_models(st: &SetupState, after: bool, cx: &mut Ctx) {
        let (base, pack) = (cx.brain.base.clone(), st.pack.clone());
        cx.spawn(ID, format!("setup:{}:{pack}", if after { "found" } else { "models" }), move |_| wrap(client::call(&base, "GET", "/api/models", None, "")));
    }

    fn finish_setup(&mut self, cx: &mut Ctx) {
        let Some(st) = self.setup.as_mut() else { return };
        if st.running { return; }
        st.running = true;
        let calls = setup::finish_calls(&st.screen, &st.plan, &st.models, &st.home);
        let base = cx.brain.base.clone();
        cx.spawn(ID, "setup:done", move |_| {
            setup::run(calls, |how, route, body, ok| client::call(&base, how, route, body, ok))?;
            Ok(Value::Null)
        });
    }

    /// Puts the Appearance settings on the window when they change (as you pick them, and when the brain answers).
    fn refresh_look(&mut self, ctx: &egui::Context) {
        if !self.w.answers.contains_key("/api/settings") { return; }
        let l = self.w.look(ctx.system_theme().is_none_or(|t| t == egui::Theme::Dark));
        if self.applied != Some(l) { apply_look(ctx, &l); self.applied = Some(l); }
    }

    fn privacy_card(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let Some(p) = self.w.privacy.clone() else { return };
        let t = lightsmith_ui::theme_of(ui.ctx());
        let mut answer = None;
        egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.warning)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(lightsmith_ui::widgets::strong("This sends data off this computer", SUBTITLE).color(t.text));
            for c in &p.cards {
                ui.add_space(SPACE[1]);
                ui.label(egui::RichText::new(c["name"].as_str().unwrap_or("")).color(t.text));
                for (h, k) in [("Sends", "sends"), ("To", "to"), ("Who can see it", "sees")] {
                    if let Some(x) = c[k].as_str() { ui.label(egui::RichText::new(format!("{}: {}", h, x)).size(SMALL).color(t.muted)); }
                }
            }
            ui.add_space(SPACE[2]);
            ui.horizontal(|ui| {
                if button(ui, Kind::Primary, None, "Turn on").clicked() { answer = Some(true); }
                if button(ui, Kind::Ghost, None, "Cancel").clicked() { answer = Some(false); }
            });
        });
        ui.add_space(SPACE[2]);
        if let Some(a) = answer { let c = self.w.privacy_done(a); self.run(c, cx); }
    }

    fn editor(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let Some(ed) = self.w.editor.as_mut() else { return };
        let t = lightsmith_ui::theme_of(ui.ctx());
        let mut done = None;
        egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(lightsmith_ui::widgets::strong(&ed.title, SUBTITLE).color(t.text));
            ui.label(egui::RichText::new(if ed.send.is_some() { "Fill in the fields, then send." } else { "Edit the values, then save." }).size(SMALL).color(t.muted));
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| { ui.add(egui::TextEdit::multiline(&mut ed.text).code_editor().desired_width(f32::INFINITY).desired_rows(10)); });
            if !ed.error.is_empty() { badge(ui, Status::Bad, &ed.error); }
            ui.horizontal(|ui| {
                if button(ui, Kind::Primary, None, if ed.send.is_some() { "Send" } else { "Save" }).clicked() { done = Some(true); }
                if button(ui, Kind::Ghost, None, "Cancel").clicked() { done = Some(false); }
            });
        });
        ui.add_space(SPACE[2]);
        if let Some(d) = done { let c = self.w.editor_done(d); self.run(c, cx); }
    }
}

/// What Find anything reaches in Settings: each section ("section:<id>") and each setting (its key), found by its
/// description and its old name from Bob as well as its label.
pub fn finds(rows: &[Value]) -> Vec<Findable> {
    let s = |r: &Value, k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sections = lightsmith_ui::screens::SECTIONS.iter().map(|(id, label, _)| Findable { label: format!("{} settings", label), kind: "Settings", words: (*id).into(), key: format!("section:{}", id) });
    let settings = rows.iter().filter(|r| !s(r, "key").is_empty() && !s(r, "label").is_empty()).map(|r| {
        let section = lightsmith_ui::screens::section_label(&s(r, "section"));
        Findable { label: s(r, "label"), kind: "Setting", words: format!("{} {} {}", s(r, "description"), s(r, "was"), section), key: s(r, "key") }
    });
    sections.chain(settings).collect()
}

/// Shows a section, or one setting by searching for its label (so it shows even under Advanced or a switch that is off).
pub fn open_found(screen: &mut Settings, key: &str) {
    if let Some(id) = key.strip_prefix("section:") { screen.section = id.into(); screen.query.clear(); return; }
    if let Some(r) = screen.catalog.iter().find(|r| r.get("key").and_then(|k| k.as_str()) == Some(key)) {
        screen.section = r.get("section").and_then(|v| v.as_str()).unwrap_or("general").into();
        screen.query = r.get("label").and_then(|v| v.as_str()).unwrap_or("").into();
    }
}

/// A call's status and answer as one value, the shape `Ctx::spawn` carries; `unwrap` takes it apart again.
pub fn wrap(r: Result<(u16, Value), String>) -> Result<Value, String> { r.map(|(s, v)| json!({ "status": s, "body": v })) }
pub fn unwrap(r: Result<Value, String>) -> Result<(u16, Value), String> { r.map(|v| (v["status"].as_u64().unwrap_or(0) as u16, v["body"].clone())) }

impl Default for SettingsPage { fn default() -> Self { Self::new() } }

impl Page for SettingsPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Settings" }
    fn icon(&self) -> &'static str { "settings" }
    fn slot(&self) -> Slot { Slot::Footer }
    fn words(&self) -> &'static str { "preferences options configuration" }
    fn finds(&self) -> Vec<Findable> { finds(&self.w.screen.catalog) }
    fn open_found(&mut self, key: &str, _cx: &mut Ctx) { open_found(&mut self.w.screen, key); }

    fn start(&mut self, cx: &mut Ctx) { let c = self.w.start(); self.run(c, cx); }

    /// Back from another page (Models changes which model does what, Chat changes Size): read everything again.
    /// Reads are numbered, so a switch whose save is still under way keeps what you set.
    fn on_front(&mut self, cx: &mut Ctx) { if self.setup.is_none() && self.pending == 0 { let c = self.w.start(); self.run(c, cx); } }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        // The brain came (Lightsmith started it) or came back (a restart): read everything again.
        if ev["type"] == "quick-connected" && self.pending == 0 { let c = self.w.start(); self.run(c, cx); }
        if let Some(Panel::MeshFiles(p)) = self.w.panel.as_mut() { p.on_event(ev); }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        self.pending = self.pending.saturating_sub(1);
        let res = unwrap(r.result);
        if let Some(rest) = r.tag.strip_prefix("get:") {
            let (seq, route) = rest.split_once(':').and_then(|(n, r)| Some((n.parse::<u64>().ok()?, r))).unwrap_or((u64::MAX, rest));
            if let Ok((200, body)) = &res {
                if route == "/api/settings" && body.get("setupDone") == Some(&json!(false)) && self.setup.is_none() && self.w.answers.get(route).is_none() { self.open_setup(cx); }
                self.w.on_get_at(route, seq, body.clone());
                // The saved theme goes on the window as soon as the brain answers, whichever page is in front.
                if route == "/api/settings" { if let Some(win) = cx.window.clone() { self.refresh_look(&win); } }
            }
            return;
        }
        if let Some(what) = r.tag.strip_prefix("panel:") { let c = self.w.on_panel(what, res); self.run(c, cx); return; }
        if let Some(key) = r.tag.strip_prefix("form:") { let c = self.w.on_form(key, res); self.run(c, cx); return; }
        if let Some(key) = r.tag.strip_prefix("action:") { let c = self.w.on_action(key, res); self.run(c, cx); return; }
        if let Ok(tag) = serde_json::from_str::<Value>(&r.tag) {
            if let Some(key) = tag["save"].as_str() { let c = self.w.on_saved(key, tag["value"].clone(), res); self.run(c, cx); }
            return;
        }
        let Some(st) = self.setup.as_mut() else { return };
        match (r.tag.as_str(), res) {
            ("setup:hw", Ok((200, hw))) => {
                let pack = setup::apply_hardware(&mut st.screen, &hw);
                st.screen.wait = Some("Loading the model catalog.".into());
                st.pack = pack;
                Self::setup_models(st, !st.left.is_null(), cx);
            }
            // The search ended (or failed: then what the models folder holds is all that is known). The list is read
            // again with what it found; `searching` ends when that list is in, so no download shows in between.
            ("setup:find", r) => {
                st.left = match r { Ok((200, v)) => v["left"].clone(), _ => json!({}) };
                if !st.pack.is_empty() { Self::setup_models(st, true, cx); }
            }
            ("setup:home", Ok((200, h))) => { st.home = h["folder"].as_str().unwrap_or("").to_string(); if st.screen.folder.is_empty() { st.screen.folder = st.home.clone(); } }
            (tag, Ok((200, mut models))) if tag.starts_with("setup:models:") || tag.starts_with("setup:found:") => {
                // A list asked for before the search ended says nothing about what the search found.
                if tag.starts_with("setup:found:") { st.screen.searching = false; } else if !st.left.is_null() { return; }
                models["left"] = st.left.clone();
                let pack = st.pack.clone();
                st.plan = setup::apply_models(&mut st.screen, &models, &pack);
                st.models = models;
            }
            ("setup:done", Ok(_)) => { self.setup = None; cx.status = Some("Setup finished.".into()); let c = self.w.start(); self.run(c, cx); }
            ("setup:done", Err(e)) => { st.running = false; st.screen.finished = false; st.screen.skipped = false; st.error = e; }
            (_, Err(e)) | (_, Ok((_, Value::String(e)))) => { st.screen.wait = Some(format!("The brain did not answer: {}", e)); }
            _ => {}
        }
    }

    /// First-run setup takes the whole window, as the spec's setup does.
    fn full_window(&self) -> bool { self.setup.is_some() }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        if self.w.run_setup { self.w.run_setup = false; self.open_setup(cx); }
        if let Some(st) = self.setup.as_mut() {
            if !st.error.is_empty() { badge(ui, Status::Bad, &format!("Setup could not finish: {}", st.error)); }
            st.screen.show(ui);
            // The engine total follows the capabilities switched on.
            if !st.models.is_null() { setup::refresh_engines(&mut st.screen, &st.plan, &st.models); }
            if st.screen.finished { self.finish_setup(cx); }
            return;
        }
        self.privacy_card(ui, cx);
        self.editor(ui, cx);
        self.w.screen.show(ui);
        if let Some(f) = self.w.form.as_mut() { f.show(ui.ctx()); }
        if let Some(p) = self.w.panel.as_mut() {
            if let Panel::Backup(b) = p { b.now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0); }
            p.show(ui.ctx());
        }
        let mut calls = self.w.drain();
        self.refresh_look(&ui.ctx().clone());
        calls.extend(self.w.form_drain());
        calls.extend(self.w.panel_drain());
        self.run(calls, cx);
        if let Some(p) = self.w.go_to.take() { cx.go_to = Some(p); }
    }
}

#[cfg(test)]
mod tests;
