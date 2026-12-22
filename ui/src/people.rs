// People on this computer and the passcode lock: the People panel and the Passcode lock panel (Settings, Data and
// privacy), the Switch user dialog and the lock screen. Like the other panels, nothing here calls the brain: each queues
// `Request`s in `out`, and whoever shows it makes them and hands each answer back with `answer`. Settings runs the first
// two, the main window the other two.
use crate::panels::{dialog, get, muted, post, refused, row, say, st, Request};
use crate::lock_reset::Forgot;
use crate::tokens::*;
use crate::widgets::{badge, button, divider, heading, strong, switch, theme, Kind, Status};
use egui::{RichText, TextEdit, Ui};
use serde_json::{json, Value};

type Answer = Result<(u16, Value), String>;

const PROFILES: &str = "/api/everyday/profiles";

pub(crate) fn yes(v: &Value, k: &str) -> bool { v.get(k) == Some(&json!(true)) }

pub(crate) fn secret(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response { ui.add(TextEdit::singleline(text).password(true).hint_text(hint).desired_width(200.0)) }

/// Enter pressed in a field that had the keyboard.
pub(crate) fn entered(ui: &Ui, r: &egui::Response) -> bool { r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) }

/// Why these two can't be a new passcode, if they can't.
pub(crate) fn new_code_problem(code: &str, again: &str, min: usize) -> Option<String> {
    if code.chars().count() < min { return Some(format!("The passcode needs at least {} characters.", min)); }
    if code != again { return Some("The two passcodes are different.".into()); }
    None
}

// ------------------------------------------------------------------------------------------------ People

/// Settings, People: who shares this computer, each with their own chats, memory, email account and keys.
#[derive(Default)]
pub struct People {
    /// GET /api/everyday/profiles: on, list, current, currentName, currentPasscode, guest, ownerName, max, minLength.
    pub view: Value,
    pub name: String,
    pub code: String,
    /// The person being renamed: their id and the name typed so far.
    pub renaming: Option<(String, String)>,
    /// The person whose Remove was pressed once: removing deletes their chats, so it takes a second press.
    pub removing: Option<String>,
    pub own: String,
    pub own2: String,
    pub note: (Status, String),
    pub busy: bool,
    pub out: Vec<Request>,
    pub closed: bool,
}

impl People {
    pub fn open() -> Self { let mut p = People::default(); p.out.push(get("view", PROFILES)); p }

    fn send(&mut self, what: &str, body: Value) { self.busy = true; self.note = (Status::Busy, "Saving.".into()); self.out.push(post(what, PROFILES, body)); }

    pub fn answer(&mut self, what: &str, r: Answer) {
        self.busy = false;
        if let Some(e) = refused(&r) { self.note = (Status::Bad, if what == "view" { format!("Could not read the list of people: {}", e) } else { e }); return; }
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        let done = match what {
            "switch" => { self.out.push(get("view", PROFILES)); return; }
            "add" => { self.name.clear(); self.code.clear(); "Added. Use Switch user in the menu on the left to sign them in." }
            "rename" => { self.renaming = None; "Renamed." }
            "remove" => { self.removing = None; "Removed, with their chats, memory and keys." }
            "set-code" => { self.own.clear(); self.own2.clear(); "Passcode set. Your chats, memory and keys are now encrypted with it." }
            "clear-code" => { self.own.clear(); "Passcode removed. Your files are no longer encrypted." }
            _ => { self.view = body; if self.note.0 == Status::Busy { self.note = Default::default(); } return; }
        };
        self.view = body;
        self.note = (Status::Ok, done.into());
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "people", "People", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        if self.view.is_null() { say(ui, self.note.0, if self.note.1.is_empty() { "Loading." } else { &self.note.1 }); return; }
        let v = self.view.clone();
        let t = theme(ui);
        let owner_in = st(&v, "current") == "main";
        let mut on = yes(&v, "on");
        if owner_in {
            row(ui, "Several people use this computer", "Each person gets their own chats, memory, email account and keys. Settings and models are shared.", |ui| {
                if switch(ui, &mut on).changed() { self.busy = true; self.note = (Status::Busy, "Saving.".into()); self.out.push(post("switch", "/api/settings", json!({ "profilesOn": on }))); }
            });
        }
        if !yes(&v, "on") { say(ui, self.note.0, &self.note.1); return; }
        if !owner_in { self.mine(ui, &v); say(ui, self.note.0, &self.note.1); return; }

        ui.add_space(SPACE[2]);
        heading(ui, "People");
        let list: Vec<Value> = v["list"].as_array().cloned().unwrap_or_default();
        if list.is_empty() { muted(ui, "Nobody added yet. You are the owner."); }
        for p in &list {
            let (id, name) = (st(p, "id"), st(p, "name"));
            ui.horizontal(|ui| {
                match self.renaming.as_mut().filter(|(i, _)| *i == id) {
                    Some((_, text)) => { ui.add(TextEdit::singleline(text).desired_width(200.0)); }
                    None => { ui.vertical(|ui| { ui.label(RichText::new(&name).color(t.text)); muted(ui, if yes(p, "passcode") { "Has a passcode: encrypted" } else { "No passcode: anyone at this computer can open it" }); }); }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.busy { ui.disable(); }
                    if self.renaming.as_ref().is_some_and(|(i, _)| *i == id) {
                        if button(ui, Kind::Ghost, None, "Cancel").clicked() { self.renaming = None; return; }
                        if button(ui, Kind::Primary, None, "Save").clicked() { let n = self.renaming.as_ref().map(|x| x.1.clone()).unwrap_or_default(); self.send("rename", json!({ "rename": id, "name": n })); }
                    } else if self.removing.as_deref() == Some(id.as_str()) {
                        if button(ui, Kind::Ghost, None, "Keep").clicked() { self.removing = None; return; }
                        if button(ui, Kind::Danger, None, "Delete their chats and memory").clicked() { self.send("remove", json!({ "remove": id })); }
                    } else {
                        if button(ui, Kind::Ghost, None, "Remove").clicked() { self.removing = Some(id.clone()); }
                        if button(ui, Kind::Ghost, None, "Rename").clicked() { self.renaming = Some((id.clone(), name.clone())); }
                    }
                });
            });
            divider(ui);
        }
        if (list.len() as u64) < v["max"].as_u64().unwrap_or(8) {
            ui.add_space(SPACE[2]);
            heading(ui, "Add a person");
            row(ui, "Name", "", |ui| { ui.add(TextEdit::singleline(&mut self.name).desired_width(200.0)); });
            row(ui, "Passcode (optional)", &format!("At least {} characters. It encrypts their chats, memory and keys. There is no way back in without it.", st(&v, "minLength")), |ui| { secret(ui, &mut self.code, "None"); });
            if ui.add_enabled_ui(!self.busy && !self.name.trim().is_empty(), |ui| button(ui, Kind::Primary, None, "Add")).inner.clicked() { let b = json!({ "add": self.name.trim(), "passcode": self.code }); self.send("add", b); }
        }
        if !yes(&v, "lockOn") { ui.add_space(SPACE[2]); muted(ui, "Your own chats stay open to anyone who switches back to you. Turn on Passcode lock to ask for your passcode."); }
        say(ui, self.note.0, &self.note.1);
    }

    /// What a person who is in can change: their own passcode.
    fn mine(&mut self, ui: &mut Ui, v: &Value) {
        if yes(v, "guest") { muted(ui, "You are signed in as Guest. These chats are deleted when someone signs in or the app closes."); return; }
        muted(ui, &format!("You are signed in as {}. Only the owner can add, rename or remove people.", st(v, "currentName")));
        ui.add_space(SPACE[2]);
        if yes(v, "currentPasscode") {
            heading(ui, "Remove your passcode");
            row(ui, "Your passcode", "Your chats, memory and keys go back to plain files that anyone at this computer can open.", |ui| { secret(ui, &mut self.own, ""); });
            if ui.add_enabled_ui(!self.busy && !self.own.is_empty(), |ui| button(ui, Kind::Secondary, None, "Remove passcode")).inner.clicked() { let c = self.own.clone(); self.send("clear-code", json!({ "clearCode": c })); }
        } else {
            let min = v["minLength"].as_u64().unwrap_or(4) as usize;
            heading(ui, "Set a passcode");
            row(ui, "New passcode", &format!("At least {} characters. It encrypts your chats, memory and keys. There is no way back in without it.", min), |ui| { secret(ui, &mut self.own, ""); });
            row(ui, "Type it again", "", |ui| { secret(ui, &mut self.own2, ""); });
            if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, "Set passcode")).inner.clicked() { self.set_own(min); }
        }
    }

    pub fn set_own(&mut self, min: usize) {
        if let Some(why) = new_code_problem(&self.own, &self.own2, min) { self.note = (Status::Bad, why); return; }
        let c = self.own.clone();
        self.send("set-code", json!({ "setCode": c }));
    }
}

// ------------------------------------------------------------------------------------------------ Passcode lock

/// Turning the passcode lock on (a new passcode, typed twice) or off (the passcode).
#[derive(Default)]
pub struct Lock {
    pub turn_on: bool,
    /// GET /api/lock: enabled, passcodeSet, minLength.
    pub view: Value,
    pub code: String,
    pub again: String,
    pub note: (Status, String),
    pub busy: bool,
    pub out: Vec<Request>,
    pub closed: bool,
}

impl Lock {
    pub fn open(turn_on: bool) -> Self { let mut l = Lock { turn_on, ..Default::default() }; l.out.push(get("view", "/api/lock")); l }

    /// A passcode made before is still the one: it is typed, not made again.
    fn makes(&self) -> bool { self.turn_on && !yes(&self.view, "passcodeSet") }

    pub fn send(&mut self) {
        let min = self.view["minLength"].as_u64().unwrap_or(6) as usize;
        if self.makes() { if let Some(why) = new_code_problem(&self.code, &self.again, min) { self.note = (Status::Bad, why); return; } }
        let body = match (self.turn_on, self.makes()) {
            (true, true) => json!({ "enabled": true, "newPasscode": self.code }),
            (true, false) => json!({ "enabled": true }),
            (false, _) => json!({ "enabled": false, "passcode": self.code }),
        };
        self.busy = true;
        self.note = (Status::Busy, "Saving.".into());
        self.out.push(post("lock", "/api/lock", body));
    }

    pub fn answer(&mut self, what: &str, r: Answer) {
        self.busy = false;
        if let Some(e) = refused(&r) { self.note = (Status::Bad, e); return; }
        if what == "view" { self.view = r.map(|x| x.1).unwrap_or(Value::Null); } else { self.closed = true; }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "lock", "Passcode lock", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        if self.view.is_null() { say(ui, self.note.0, if self.note.1.is_empty() { "Loading." } else { &self.note.1 }); return; }
        let mut go = false;
        if self.makes() {
            muted(ui, "Lightsmith asks for this passcode each time it opens. Turn on Encrypt chats and memory as well to protect the files themselves.");
            ui.add_space(SPACE[2]);
            row(ui, "New passcode", &format!("At least {} characters. Keep it somewhere safe.", st(&self.view, "minLength")), |ui| { secret(ui, &mut self.code, ""); });
            row(ui, "Type it again", "", |ui| { let r = secret(ui, &mut self.again, ""); go = entered(ui, &r); });
        } else if self.turn_on {
            muted(ui, "Lightsmith asks for the passcode you made before each time it opens.");
            ui.add_space(SPACE[2]);
        } else {
            row(ui, "Your passcode", "Needed to turn the lock off. Encrypted chats and memory go back to plain files.", |ui| { let r = secret(ui, &mut self.code, ""); go = entered(ui, &r); });
        }
        let word = if self.turn_on { "Turn on" } else { "Turn off" };
        if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, word)).inner.clicked() || (go && !self.busy) { self.send(); }
        say(ui, self.note.0, &self.note.1);
    }
}

// ------------------------------------------------------------------------------------------------ Switch user

/// Switch user, from the menu on the left. `switched` and `lock` tell the window what happened.
#[derive(Default)]
pub struct SwitchUser {
    pub view: Value,
    /// The person picked whose passcode is being typed.
    pub who: Option<String>,
    pub code: String,
    pub note: (Status, String),
    pub busy: bool,
    pub out: Vec<Request>,
    pub closed: bool,
    /// Someone else is in now: their view.
    pub switched: Option<Value>,
}

impl SwitchUser {
    pub fn open(view: Value) -> Self { let mut s = SwitchUser { view, ..Default::default() }; s.out.push(get("view", PROFILES)); s }

    /// Who can be picked: id, name and whether a passcode is asked for here. The one who is in is left out.
    pub fn choices(&self) -> Vec<(String, String, bool)> {
        let v = &self.view;
        let cur = st(v, "current");
        let mut out = vec![("main".to_string(), format!("{} (owner)", st(v, "ownerName")), false)];
        out.extend(v["list"].as_array().into_iter().flatten().map(|p| (st(p, "id"), st(p, "name"), yes(p, "passcode"))));
        out.push(("guest".into(), "Guest".into(), false));
        out.retain(|c| c.0 != cur);
        out
    }

    pub fn pick(&mut self, id: &str, asks: bool) {
        self.note = Default::default();
        self.code.clear();
        if asks { self.who = Some(id.into()); } else { self.who = None; self.go(id); }
    }

    fn go(&mut self, id: &str) { self.busy = true; self.note = (Status::Busy, "Switching.".into()); self.out.push(post("switch", "/api/users/switch", json!({ "who": id, "code": self.code }))); }

    pub fn answer(&mut self, what: &str, r: Answer) {
        self.busy = false;
        if let Some(e) = refused(&r) { self.note = (Status::Bad, e); self.code.clear(); return; }
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            "view" => { self.view = body; if self.note.0 == Status::Busy { self.note = Default::default(); } }
            "code-asked" => self.view = body,
            // The owner's passcode is asked for on the lock screen, which the next call to the brain brings up.
            "lock-now" => self.closed = true,
            _ => { self.closed = true; self.switched = Some(body["view"].clone()); }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "switch-user", "Switch user", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        let v = self.view.clone();
        let cur = match st(&v, "current").as_str() { "main" => format!("{} (owner)", st(&v, "ownerName")), _ => st(&v, "currentName") };
        row(ui, &cur, if yes(&v, "guest") { "These chats are deleted when someone signs in or the app closes." } else { "" }, |ui| { badge(ui, Status::Ok, "Signed in"); });
        // Someone who is in with no passcode is asked once whether they want one.
        if !yes(&v, "guest") && st(&v, "current") != "main" && !yes(&v, "currentPasscode") && !yes(&v, "currentCodeAsked") {
            row(ui, "Do you want a passcode?", "Without one, anyone at this computer can open your chats. Set one in Settings, Data and privacy, People.", |ui| {
                if button(ui, Kind::Ghost, None, "No passcode").clicked() { self.out.push(post("code-asked", PROFILES, json!({ "codeAsked": true }))); }
            });
        }
        divider(ui);
        for (id, name, asks) in self.choices() {
            let help = match id.as_str() { "guest" => "Signs out. Nothing is kept.", "main" if yes(&v, "lockOn") => "Asks for the owner's passcode.", _ if asks => "Asks for their passcode.", _ => "" };
            let open = self.who.as_deref() == Some(id.as_str());
            row(ui, &name, help, |ui| { if !open && ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Secondary, None, if id == "guest" { "Sign out" } else { "Switch" })).inner.clicked() { self.pick(&id, asks); } });
            if open {
                ui.horizontal(|ui| {
                    let r = secret(ui, &mut self.code, "Passcode");
                    if self.code.is_empty() && !self.busy { r.request_focus(); }
                    let enter = entered(ui, &r);
                    if ui.add_enabled_ui(!self.busy && !self.code.is_empty(), |ui| button(ui, Kind::Primary, None, "Sign in")).inner.clicked() || (enter && !self.busy && !self.code.is_empty()) { self.go(&id); }
                });
                ui.add_space(SPACE[1]);
            }
        }
        say(ui, self.note.0, &self.note.1);
        if yes(&v, "lockOn") {
            ui.add_space(SPACE[2]);
            if button(ui, Kind::Secondary, Some("lock"), "Lock now").clicked() { self.out.push(post("lock-now", "/api/lock/now", json!({}))); }
        }
    }
}

/// A few words in a dialog of their own. True once it is closed.
pub fn notice(ctx: &egui::Context, title: &str, text: &str) -> bool { dialog(ctx, "notice", title, |ui| { ui.label(text); }) }

// ------------------------------------------------------------------------------------------------ The lock screen

/// The whole window while the passcode lock is closed.
pub struct LockScreen {
    /// The people who can sign in: id, name and whether they have a passcode, the owner first.
    pub people: Vec<(String, String, bool)>,
    pub who: String,
    pub code: String,
    pub note: (Status, String),
    pub busy: bool,
    pub out: Vec<Request>,
    pub open: bool,
    /// "Forgot it?" (lock_reset.rs), in place of the passcode field.
    pub forgot: Option<Forgot>,
    /// Said once the window is open again: where a reset left the encrypted chats.
    pub after: Option<String>,
}

impl Default for LockScreen {
    fn default() -> Self {
        LockScreen { people: vec![("main".into(), "Owner".into(), true)], who: "main".into(), code: String::new(), note: Default::default(), busy: false, out: vec![get("state", "/api/lock/state")], open: false, forgot: None, after: None }
    }
}

impl LockScreen {
    pub fn answer(&mut self, what: &str, r: Answer) {
        self.busy = false;
        if what == "state" {
            let list = r.map(|x| x.1["people"].clone()).unwrap_or(Value::Null);
            self.people.truncate(1);
            self.people.extend(list.as_array().into_iter().flatten().map(|p| (st(p, "id"), if yes(p, "passcode") { st(p, "name") } else { format!("{} (no passcode)", st(p, "name")) }, yes(p, "passcode"))));
            return;
        }
        if let Some(f) = self.forgot.as_mut().filter(|_| what != "unlock") {
            let opened = r.as_ref().ok().filter(|x| yes(&x.1, "ok")).map(|x| st(&x.1, "aside"));
            let Some(aside) = opened else { f.answer(what, r); return };
            self.open = true;
            if !aside.is_empty() { self.after = Some(format!("The new passcode is set. Your encrypted chats and memory are in the folder {aside}, in Lightsmith's data folder. Only the old passcode can decrypt them, so keep it if you find it.")); }
            return;
        }
        self.code.clear();
        match refused(&r) { Some(e) => self.note = (Status::Bad, e), None => self.open = true }
    }

    /// The one picked has no passcode: only their own chats open.
    fn free(&self) -> bool { self.people.iter().any(|p| p.0 == self.who && !p.2) }

    pub fn send(&mut self) {
        if (self.code.is_empty() && !self.free()) || self.busy { return; }
        self.busy = true;
        self.note = (Status::Busy, "Checking.".into());
        self.out.push(post("unlock", "/unlock", json!({ "who": self.who, "code": self.code })));
    }

    pub fn show(&mut self, ui: &mut Ui) {
        if let Some(f) = self.forgot.as_mut() {
            f.show(ui, &mut self.out);
            if f.back { self.forgot = None; }
            return;
        }
        let t = theme(ui);
        let top = (ui.available_height() * 0.3).max(SPACE[4]);
        ui.vertical_centered(|ui| {
            ui.add_space(top);
            ui.label(strong("Lightsmith is locked", TITLE).color(t.text));
            ui.add_space(SPACE[3]);
            if self.people.len() > 1 {
                let name = self.people.iter().find(|p| p.0 == self.who).map(|p| p.1.clone()).unwrap_or_default();
                // A drop-down starts at the left edge even in a centred column: its own space puts it in the middle.
                let side = (ui.available_width() - 240.0) / 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(side);
                    egui::ComboBox::from_id_salt("lock-who").selected_text(name).width(240.0).show_ui(ui, |ui| { for (id, name, _) in &self.people { ui.selectable_value(&mut self.who, id.clone(), name); } });
                });
                ui.add_space(SPACE[2]);
            }
            let r = ui.add_enabled(!self.busy, TextEdit::singleline(&mut self.code).password(true).hint_text("Passcode").desired_width(240.0));
            let enter = entered(ui, &r);
            if self.code.is_empty() && !egui::Popup::is_any_open(ui.ctx()) { r.request_focus(); }
            ui.add_space(SPACE[2]);
            if ui.add_enabled_ui(!self.busy && (!self.code.is_empty() || self.free()), |ui| button(ui, Kind::Primary, None, "Unlock")).inner.clicked() || enter { self.send(); }
            ui.add_space(SPACE[2]);
            say(ui, self.note.0, &self.note.1);
            // Only the owner's passcode can be reset; the owner sets anyone else's new in Settings, People.
            if self.who == "main" && button(ui, Kind::Ghost, None, "Forgot it?").clicked() { self.forgot = Some(Forgot::open(&mut self.out)); }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(current: &str) -> Value {
        json!({ "on": true, "ownerName": "Pat", "current": current, "currentName": "Sam", "lockOn": false, "max": 8, "minLength": 4,
            "list": [{ "id": "aaaaaaaaaaaa", "name": "Sam", "passcode": true }, { "id": "bbbbbbbbbbbb", "name": "Lee", "passcode": false }] })
    }

    #[test]
    fn switching_asks_for_a_passcode_only_where_there_is_one() {
        let mut s = SwitchUser::open(view("main"));
        s.out.clear();
        assert_eq!(s.choices().iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["Sam", "Lee", "Guest"], "the one who is in is left out");
        s.pick("bbbbbbbbbbbb", false);
        assert_eq!(s.out.remove(0).body, json!({ "who": "bbbbbbbbbbbb", "code": "" }));
        s.pick("aaaaaaaaaaaa", true);
        assert!(s.out.is_empty(), "their passcode first");
        s.code = "open-sesame".into();
        s.go("aaaaaaaaaaaa");
        assert_eq!(s.out.remove(0).body, json!({ "who": "aaaaaaaaaaaa", "code": "open-sesame" }));
        s.answer("switch", Err("That passcode isn't right.".into()));
        assert!(!s.closed && s.code.is_empty() && s.note.1.contains("isn't right"));
        s.answer("switch", Ok((200, json!({ "ok": true, "view": view("aaaaaaaaaaaa") }))));
        assert!(s.closed && s.switched.is_some());
    }

    #[test]
    fn a_new_passcode_is_typed_twice() {
        let mut p = People { view: view("bbbbbbbbbbbb"), ..Default::default() };
        p.own = "abc".into();
        p.set_own(4);
        assert!(p.out.is_empty() && p.note.1.contains("at least 4"));
        p.own = "abcd".into();
        p.set_own(4);
        assert!(p.out.is_empty() && p.note.1.contains("different"));
        p.own2 = "abcd".into();
        p.set_own(4);
        assert_eq!(p.out.remove(0).body, json!({ "setCode": "abcd" }));
        let mut l = Lock::open(true);
        l.answer("view", Ok((200, json!({ "passcodeSet": false, "minLength": 6 }))));
        l.out.clear();
        l.code = "secret-1".into();
        l.send();
        assert!(l.out.is_empty());
        l.again = "secret-1".into();
        l.send();
        assert_eq!(l.out.remove(0).body, json!({ "enabled": true, "newPasscode": "secret-1" }));
        l.answer("lock", Ok((200, json!({ "enabled": true }))));
        assert!(l.closed);
    }

    #[test]
    fn the_lock_screen_offers_the_owner_and_everyone_on_the_list() {
        let mut l = LockScreen::default();
        l.answer("state", Ok((200, json!({ "locked": true, "people": view("main")["list"] }))));
        assert_eq!(l.people.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["Owner", "Sam", "Lee (no passcode)"]);
        l.out.clear();
        l.code = "nope".into();
        l.send();
        assert_eq!(l.out.remove(0).body, json!({ "who": "main", "code": "nope" }));
        l.answer("unlock", Err("That passcode isn't right.".into()));
        assert!(!l.open && l.code.is_empty());
        l.answer("unlock", Ok((200, json!({ "ok": true }))));
        assert!(l.open && l.after.is_none());
        let mut l = LockScreen { forgot: Some(Forgot::default()), ..Default::default() };
        l.answer("forgot-code", Err("That code isn't right.".into()));
        assert!(!l.open);
        l.answer("forgot-code", Ok((200, json!({ "ok": true, "aside": "locked-before-reset-x" }))));
        assert!(l.open && l.after.unwrap().contains("locked-before-reset-x"));
    }
}
