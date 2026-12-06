//! Data tools (parity workstream 8), opened from Settings, Data and privacy: Tidy up, the people on this computer,
//! and the passcode lock. While the lock is on and this window is locked out, the page takes the whole window as the
//! lock screen.
//!
//! Brain routes (Bob's, answered by the Node brain until the Rust port takes them): GET /api/hk, POST /api/hk/scan,
//! /api/hk/tidy, /api/pin; GET/POST /api/everyday/profiles, POST /api/users/switch; GET/POST /api/lock, POST
//! /api/lock/now, GET /api/lock/state, POST /unlock.
//!
//! The parts here that delete or lock are behind a second press: Tidy asks before anything moves to the trash,
//! removing a person asks first, and turning the lock off needs its passcode.
pub mod lock;
pub mod people;
pub mod tidy;

use lightsmith_shell::{Ctx, Page, Reply, Slot};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, divider, heading, setting_row, strong, Kind, Status};
use egui::RichText;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const ID: &str = "data";
/// How often a window checks whether it was locked (after minutes of inactivity), as Bob's page did.
const LOCK_CHECK: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab { Tidy, People, Passcode }

#[derive(Default)]
pub struct TidyState {
    pub items: Option<Vec<tidy::Item>>,
    pub picks: tidy::Picks,
    pub auto_on: bool,
    pub busy: bool,
    pub confirm: bool,
    pub note: Option<(Status, String)>,
}

#[derive(Default)]
pub struct PeopleState {
    pub view: Option<people::People>,
    pub picked: String,
    pub code: String,
    pub new_name: String,
    pub new_code: String,
    pub renaming: Option<(String, String)>,
    pub confirm_remove: Option<String>,
    pub note: Option<(Status, String)>,
}

#[derive(Default)]
pub struct LockState {
    pub view: Option<lock::LockView>,
    pub current: String,
    pub new: String,
    pub again: String,
    pub off_code: String,
    pub asking_off: bool,
    pub idle: String,
    pub note: Option<(Status, String)>,
}

/// The lock screen.
#[derive(Default)]
pub struct Screen {
    pub locked: bool,
    pub people: Vec<(String, String)>,
    pub who: String,
    pub code: String,
    pub error: Option<String>,
    pub busy: bool,
}

pub struct DataPage {
    pub tab: Tab,
    pub tidy: TidyState,
    pub people: PeopleState,
    pub lock: LockState,
    pub screen: Screen,
    last_check: Option<Instant>,
}

impl Default for DataPage { fn default() -> Self { Self::new() } }

fn ok(text: impl Into<String>) -> Option<(Status, String)> { Some((Status::Ok, text.into())) }
fn bad(text: impl Into<String>) -> Option<(Status, String)> { Some((Status::Bad, text.into())) }

impl DataPage {
    pub fn new() -> Self {
        DataPage { tab: Tab::Tidy, tidy: Default::default(), people: Default::default(), lock: Default::default(), screen: Default::default(), last_check: None }
    }

    fn load(&self, cx: &mut Ctx) {
        cx.spawn(ID, "hk", |b| b.get("/api/hk"));
        cx.spawn(ID, "people", |b| b.get("/api/everyday/profiles"));
        cx.spawn(ID, "lock", |b| b.get("/api/lock"));
    }

    fn check_lock(&mut self, cx: &mut Ctx) {
        self.last_check = Some(Instant::now());
        cx.spawn(ID, "lock-state", |b| b.get("/api/lock/state"));
    }

    fn post(&self, cx: &mut Ctx, tag: &str, path: &'static str, body: Value) { cx.spawn(ID, tag.to_string(), move |b| b.post(path, &body)); }

    /// Shows the lock screen: forgets this window's token and reads who can open it.
    pub fn locked_out(&mut self, cx: &mut Ctx) {
        if self.screen.locked { return; }
        lightsmith_shell::net::forget_lock_cookie();
        self.screen = Screen { locked: true, who: "main".into(), ..Default::default() };
        let base = cx.brain.base.clone();
        cx.spawn(ID, "lock-page", move |_| Ok(Value::String(lock::lock_page(&base))));
    }

    fn unlock(&mut self, cx: &mut Ctx) {
        if self.screen.busy { return; }
        self.screen.busy = true;
        self.screen.error = None;
        let (base, who, code) = (cx.brain.base.clone(), self.screen.who.clone(), std::mem::take(&mut self.screen.code));
        cx.spawn(ID, "unlock", move |_| lock::unlock(&base, &who, &code).map(|()| Value::Null));
    }

    // ---- Tidy up ----

    fn tidy_now(&mut self, cx: &mut Ctx) {
        let Some(items) = &self.tidy.items else { return };
        self.tidy.busy = true;
        self.tidy.confirm = false;
        self.tidy.note = Some((Status::Busy, "Tidying. Chats are summarized first, which needs a model.".into()));
        let body = self.tidy.picks.body(items);
        self.post(cx, "hk-tidy", "/api/hk/tidy", body);
    }
}

impl Page for DataPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Data tools" }
    fn icon(&self) -> &'static str { "broom" }
    fn slot(&self) -> Slot { Slot::Hidden }
    fn full_window(&self) -> bool { self.screen.locked }

    fn start(&mut self, cx: &mut Ctx) { self.check_lock(cx); self.load(cx); }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        if ev.get("type").and_then(|t| t.as_str()) == Some("quick-connected") { self.check_lock(cx); }
    }

    fn tick(&mut self, ctx: &egui::Context, cx: &mut Ctx) {
        if self.last_check.is_none_or(|t| t.elapsed() >= LOCK_CHECK) { self.check_lock(cx); }
        ctx.request_repaint_after(LOCK_CHECK);
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        match (r.tag.as_str(), r.result) {
            ("lock-state", Ok(v)) => { if lock::locked(&v) { self.locked_out(cx); } }
            ("lock-state", Err(_)) => {}
            ("lock-page", Ok(Value::String(html))) => {
                self.screen.people = lock::lock_people(&html);
                if !self.screen.people.iter().any(|p| p.0 == self.screen.who) { self.screen.who = "main".into(); }
            }
            ("unlock", res) => {
                self.screen.busy = false;
                match res {
                    Ok(_) => { self.screen = Screen::default(); cx.restart_pages = true; }
                    Err(e) => self.screen.error = Some(e),
                }
            }
            ("hk", Ok(v)) => {
                self.tidy.auto_on = v.get("settings").and_then(|s| s.get("enabled")).and_then(|e| e.as_bool()) == Some(true);
                let it = tidy::items(&v);
                if it.is_empty() { self.post(cx, "hk-scan", "/api/hk/scan", json!({})); } else { self.tidy.items = Some(it); }
            }
            ("hk-scan", Ok(v)) => { self.tidy.items = Some(tidy::items(&v)); self.tidy.picks = Default::default(); }
            ("hk-tidy", Ok(v)) => {
                self.tidy.busy = false;
                self.tidy.note = ok(tidy::result_line(&v));
                self.tidy.items = Some(tidy::items(&v));
                self.tidy.picks = Default::default();
            }
            (t, Ok(_)) if t.starts_with("pin:") => {
                let key = &t[4..];
                if let Some(items) = self.tidy.items.as_mut() { items.retain(|i| i.key != key); }
                self.tidy.note = ok("Pinned. You won't be asked about it again.");
            }
            ("people", Ok(v)) | ("people-change", Ok(v)) => {
                let p = people::People::read(&v);
                if self.people.picked.is_empty() { self.people.picked = p.current.clone(); }
                if r.tag == "people-change" { self.people.note = ok("Saved."); self.people.new_name.clear(); self.people.new_code.clear(); self.people.renaming = None; }
                self.people.view = Some(p);
            }
            ("switch", Ok(v)) => {
                self.people.note = ok(people::switched(&v));
                self.people.code.clear();
                if v.get("lock").and_then(|l| l.as_bool()) == Some(true) { self.locked_out(cx); } else { cx.restart_pages = true; }
            }
            ("lock", Ok(v)) | ("lock-change", Ok(v)) => {
                let lv = lock::LockView::read(&v);
                self.lock.idle = lv.idle_minutes.to_string();
                self.lock.view = Some(lv);
            }
            ("lock-now", Ok(_)) => self.locked_out(cx),
            ("hk" | "hk-scan" | "hk-tidy", Err(e)) => { self.tidy.busy = false; self.tidy.note = bad(e); }
            (t, Err(e)) if t.starts_with("pin:") => self.tidy.note = bad(e),
            ("people" | "people-change" | "switch", Err(e)) => self.people.note = bad(e),
            ("lock" | "lock-change" | "lock-now", Err(e)) => self.lock.note = bad(e),
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        if self.screen.locked { return lock_screen(self, ui, cx); }
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.label(strong("Data tools", TITLE).color(t.text));
        ui.add_space(SPACE[2]);
        ui.horizontal(|ui| {
            for (tab, name) in [(Tab::Tidy, "Tidy up"), (Tab::People, "People"), (Tab::Passcode, "Passcode lock")] {
                let kind = if self.tab == tab { Kind::Secondary } else { Kind::Ghost };
                if button(ui, kind, None, name).clicked() { self.tab = tab; }
            }
        });
        divider(ui);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.tab {
            Tab::Tidy => tidy_tab(self, ui, cx),
            Tab::People => people_tab(self, ui, cx),
            Tab::Passcode => lock_tab(self, ui, cx),
        });
    }
}

fn note(ui: &mut egui::Ui, n: &Option<(Status, String)>) {
    if let Some((s, text)) = n { ui.add_space(SPACE[1]); badge(ui, *s, text); }
}

fn muted(ui: &mut egui::Ui, text: &str) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    ui.label(RichText::new(text).size(SMALL).color(t.muted));
}

fn tidy_tab(p: &mut DataPage, ui: &mut egui::Ui, cx: &mut Ctx) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    muted(ui, if p.tidy.auto_on { "Automatic cleanup is on. Items are listed here by your cleanup rules." } else { "Automatic cleanup is off, so items are only listed when you open this page." });
    muted(ui, "Everything tidied moves to the trash, so you can restore it. Pinned chats and images are never listed. The rules are in Settings, Data and privacy.");
    note(ui, &p.tidy.note);
    let Some(items) = p.tidy.items.clone() else { muted(ui, "Looking for unused items."); return };
    if items.is_empty() {
        ui.add_space(SPACE[2]);
        ui.label(RichText::new("Nothing to tidy. Everything has been used recently enough.").color(t.text));
    }
    let mut kinds: Vec<String> = vec![];
    for i in &items { if !kinds.contains(&i.kind) { kinds.push(i.kind.clone()); } }
    for k in &kinds {
        heading(ui, tidy::kind_label(k));
        for i in items.iter().filter(|i| &i.kind == k) {
            let now = p.tidy.picks.of(i).to_string();
            let detail = format!("{}{}", tidy::size(i.bytes), if i.detail.is_empty() { String::new() } else { format!(". {}", i.detail) });
            setting_row(ui, &i.label, &detail, |ui| {
                if let Some(pin) = tidy::pin_body(i) {
                    if button(ui, Kind::Ghost, None, "Pin").on_hover_text("Never ask about this again").clicked() {
                        let path: &'static str = "/api/pin";
                        cx.spawn(ID, format!("pin:{}", i.key), move |b| b.post(path, &pin));
                    }
                }
                let mut pick = now.clone();
                let mut options: Vec<String> = i.actions.clone();
                options.push("keep".into());
                egui::ComboBox::from_id_salt(("tidy", &i.key)).width(220.0).selected_text(tidy::action_label(&pick)).show_ui(ui, |ui| {
                    for a in &options { ui.selectable_value(&mut pick, a.clone(), tidy::action_label(a)); }
                });
                if pick != now { p.tidy.picks.set(&i.key, &pick); p.tidy.confirm = false; }
            });
        }
    }
    ui.add_space(SPACE[3]);
    let (n, bytes) = p.tidy.picks.tally(&items);
    ui.horizontal(|ui| {
        if p.tidy.confirm {
            ui.label(RichText::new(format!("Move {} item{} ({}) to the trash?", n, if n == 1 { "" } else { "s" }, tidy::size(bytes))).color(t.text));
            if button(ui, Kind::Danger, None, "Tidy now").clicked() { p.tidy_now(cx); }
            if button(ui, Kind::Ghost, None, "Cancel").clicked() { p.tidy.confirm = false; }
        } else {
            if n > 0 && !p.tidy.busy && button(ui, Kind::Primary, Some("broom"), &format!("Tidy {} item{} ({})", n, if n == 1 { "" } else { "s" }, tidy::size(bytes))).clicked() { p.tidy.confirm = true; }
            if !items.is_empty() && button(ui, Kind::Secondary, None, "Keep everything").clicked() { p.tidy.picks.keep_all(&items); }
            if !p.tidy.busy && button(ui, Kind::Ghost, None, "Look again").clicked() { p.tidy.items = None; p.tidy.note = None; p.post(cx, "hk-scan", "/api/hk/scan", json!({})); }
        }
    });
}

fn people_tab(p: &mut DataPage, ui: &mut egui::Ui, cx: &mut Ctx) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    let Some(v) = p.people.view.clone() else { note(ui, &p.people.note); muted(ui, "Loading."); return };
    if !v.on {
        muted(ui, "User profiles are off. Turn on User profiles in Settings, Data and privacy, to give each person on this computer their own chats, memory and keys.");
        return;
    }
    ui.label(RichText::new(format!("Signed in: {}", v.current_name())).color(t.text));
    muted(ui, "Each person sees only their own chats, memory and keys. Models, downloads and Gaming mode are shared. Guest keeps nothing.");
    note(ui, &p.people.note);
    heading(ui, "Switch user");
    for c in v.cards() {
        let here = c.id == v.current;
        let state = if here { "Signed in" } else if c.passcode { "Passcode" } else { "No passcode" };
        setting_row(ui, &c.name, state, |ui| {
            if v.owner_in() && c.id != "main" {
                if p.people.confirm_remove.as_deref() == Some(c.id.as_str()) {
                    if button(ui, Kind::Danger, None, "Remove").on_hover_text("Removes the person and their chats and memory from this list").clicked() {
                        p.people.confirm_remove = None;
                        p.post(cx, "people-change", "/api/everyday/profiles", people::remove_body(&c.id));
                    }
                    if button(ui, Kind::Ghost, None, "Cancel").clicked() { p.people.confirm_remove = None; }
                } else {
                    if button(ui, Kind::Ghost, None, "Remove").clicked() { p.people.confirm_remove = Some(c.id.clone()); }
                    if button(ui, Kind::Ghost, None, "Rename").clicked() { p.people.renaming = Some((c.id.clone(), c.name.clone())); }
                }
            }
            if !here && button(ui, Kind::Secondary, None, "Switch").clicked() {
                p.people.picked = c.id.clone();
                if !v.needs_code(&c.id) { p.post(cx, "switch", "/api/users/switch", people::switch_body(&c.id, "")); }
            }
        });
    }
    if let Some((id, name)) = p.people.renaming.clone() {
        let mut n = name;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut n).desired_width(220.0).hint_text("New name"));
            if button(ui, Kind::Primary, None, "Save name").clicked() { p.post(cx, "people-change", "/api/everyday/profiles", people::rename_body(&id, &n)); }
            if button(ui, Kind::Ghost, None, "Cancel").clicked() { p.people.renaming = None; return; }
            p.people.renaming = Some((id.clone(), n.clone()));
        });
    }
    if v.needs_code(&p.people.picked) {
        let name = v.list.iter().find(|x| x.id == p.people.picked).map(|x| x.name.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(format!("{}'s passcode", name));
            let r = ui.add(egui::TextEdit::singleline(&mut p.people.code).password(true).desired_width(180.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if button(ui, Kind::Primary, None, "Switch").clicked() || enter {
                let body = people::switch_body(&p.people.picked, &p.people.code);
                p.post(cx, "switch", "/api/users/switch", body);
            }
        });
    }
    ui.horizontal(|ui| {
        if v.current != "guest" && button(ui, Kind::Ghost, None, "Sign out to Guest").on_hover_text("Guest starts empty and keeps nothing").clicked() {
            p.post(cx, "switch", "/api/users/switch", people::switch_body("guest", ""));
        }
    });
    if v.owner_in() {
        heading(ui, "Add a person");
        if v.list.len() >= v.max { muted(ui, &format!("{} people at most.", v.max)); return; }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut p.people.new_name).desired_width(180.0).hint_text("Name"));
            ui.add(egui::TextEdit::singleline(&mut p.people.new_code).password(true).desired_width(180.0).hint_text(format!("Passcode (optional, {}+)", v.min_code)));
            let can = !p.people.new_name.trim().is_empty();
            if ui.add_enabled_ui(can, |ui| button(ui, Kind::Primary, None, "Add")).inner.clicked() {
                let body = people::add_body(&p.people.new_name, &p.people.new_code);
                p.post(cx, "people-change", "/api/everyday/profiles", body);
            }
        });
    }
}

fn lock_tab(p: &mut DataPage, ui: &mut egui::Ui, cx: &mut Ctx) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    let Some(v) = p.lock.view.clone() else { note(ui, &p.lock.note); muted(ui, "Loading."); return };
    ui.label(RichText::new(v.summary()).color(t.text));
    muted(ui, "Anyone at this computer can open Lightsmith and read your chats and memory. A passcode stops that. Lightsmith keeps working behind the lock screen (schedules, downloads).");
    note(ui, &p.lock.note);
    heading(ui, if v.passcode_set { "Change the passcode" } else { "Make a passcode" });
    ui.horizontal_wrapped(|ui| {
        if v.passcode_set { ui.add(egui::TextEdit::singleline(&mut p.lock.current).password(true).desired_width(160.0).hint_text("Current passcode")); }
        ui.add(egui::TextEdit::singleline(&mut p.lock.new).password(true).desired_width(160.0).hint_text(format!("New passcode ({}+)", v.min_len)));
        ui.add(egui::TextEdit::singleline(&mut p.lock.again).password(true).desired_width(160.0).hint_text("New passcode again"));
        if button(ui, Kind::Primary, None, "Save passcode").clicked() {
            match lock::check_new(&p.lock.new, &p.lock.again, v.min_len) {
                Ok(()) => {
                    let body = lock::new_code_body(&p.lock.new, &p.lock.current);
                    p.lock.current.clear(); p.lock.new.clear(); p.lock.again.clear();
                    p.lock.note = ok(if v.encrypt { "Passcode changed. Encrypted chats open with the new one." } else { "Passcode saved." });
                    p.post(cx, "lock-change", "/api/lock", body);
                }
                Err(e) => p.lock.note = bad(e),
            }
        }
    });
    muted(ui, "If you forget the passcode, the lock screen offers a reset. If chats and memory are encrypted, a forgotten passcode means they can't be opened again.");
    heading(ui, "Lock");
    setting_row(ui, "Ask for a passcode to open Lightsmith", "Shows the lock screen when Lightsmith starts and after Lock now.", |ui| {
        if v.enabled {
            if p.lock.asking_off {
                if button(ui, Kind::Ghost, None, "Keep it on").clicked() { p.lock.asking_off = false; p.lock.off_code.clear(); }
                if button(ui, Kind::Danger, None, "Turn off").clicked() {
                    let body = lock::off_body(&std::mem::take(&mut p.lock.off_code));
                    p.lock.asking_off = false;
                    p.lock.note = ok(if v.encrypt { "Off. Chats and memory are no longer encrypted." } else { "Off." });
                    p.post(cx, "lock-change", "/api/lock", body);
                }
                ui.add(egui::TextEdit::singleline(&mut p.lock.off_code).password(true).desired_width(140.0).hint_text("Your passcode"));
            } else if button(ui, Kind::Secondary, None, "Turn off").clicked() { p.lock.asking_off = true; }
        } else if ui.add_enabled_ui(v.passcode_set, |ui| button(ui, Kind::Primary, None, "Turn on")).inner.on_disabled_hover_text("Make a passcode first").clicked() {
            p.lock.note = ok("On. Lightsmith asks for the passcode at its next start, or after Lock now.");
            p.post(cx, "lock-change", "/api/lock", lock::on_body());
        }
    });
    setting_row(ui, "Lock after inactivity", "Minutes without a click or a key press. 0 locks only at start.", |ui| {
        if button(ui, Kind::Secondary, None, "Save").clicked() {
            match p.lock.idle.trim().parse::<u64>() {
                Ok(m) => { p.lock.note = ok("Saved."); p.post(cx, "lock-change", "/api/lock", lock::idle_body(m)); }
                Err(_) => p.lock.note = bad("Type a number of minutes, 0 to 1440."),
            }
        }
        ui.add(egui::TextEdit::singleline(&mut p.lock.idle).desired_width(60.0));
    });
    if v.enabled && button(ui, Kind::Secondary, Some("lock"), "Lock now").clicked() { p.post(cx, "lock-now", "/api/lock/now", json!({})); }
}

fn lock_screen(p: &mut DataPage, ui: &mut egui::Ui, cx: &mut Ctx) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    let mut go = false;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).max(SPACE[5]));
        egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL))
            .inner_margin(egui::Margin::same(SPACE[4] as i8)).show(ui, |ui| {
            ui.set_width(320.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    if let Some(img) = lightsmith_ui::icons::icon(ui.ctx(), "lock", ICON, t.accent) { ui.add(img); }
                    ui.label(strong("Lightsmith is locked", SUBTITLE).color(t.text));
                });
                ui.add_space(SPACE[2]);
                if p.screen.people.len() > 1 {
                    let name = p.screen.people.iter().find(|x| x.0 == p.screen.who).map(|x| x.1.clone()).unwrap_or_else(|| "Owner".into());
                    egui::ComboBox::from_id_salt("lock-who").width(288.0).selected_text(name).show_ui(ui, |ui| {
                        for (id, n) in p.screen.people.clone() { ui.selectable_value(&mut p.screen.who, id, n); }
                    });
                    ui.add_space(SPACE[1]);
                }
                let r = ui.add(egui::TextEdit::singleline(&mut p.screen.code).password(true).desired_width(288.0).hint_text("Passcode"));
                if !r.has_focus() && !p.screen.busy { r.request_focus(); }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = true; }
                if let Some(e) = &p.screen.error { ui.add_space(SPACE[1]); badge(ui, Status::Bad, e); }
                ui.add_space(SPACE[2]);
                ui.horizontal(|ui| {
                    if button(ui, Kind::Primary, None, if p.screen.busy { "Unlocking" } else { "Unlock" }).clicked() { go = true; }
                    if button(ui, Kind::Ghost, None, "Forgot your passcode?").on_hover_text("Opens the reset page in your browser").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(format!("{}/unlock/forgot", cx.brain.base)));
                    }
                });
                ui.add_space(SPACE[1]);
                ui.label(RichText::new("Lightsmith keeps working in the background while it is locked.").size(SMALL).color(t.muted));
            });
        });
    });
    if go { p.unlock(cx); }
}
