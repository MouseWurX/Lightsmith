// A forgotten passcode: "Forgot it?" on the lock screen, and the Passcode reset panel (Settings, Data and privacy) that
// sets the ways back in up. Same rules as people.rs: nothing here calls the brain, it queues `Request`s in `out`.
// The brain's side is brain/src/lock_reset.rs. The one-time codes' two switches are rows of their own in Settings.
use crate::panels::{dialog, get, muted, post, refused, row, say, st, Request};
use crate::people::{entered, new_code_problem, secret, yes};
use crate::tokens::*;
use crate::widgets::{button, divider, heading, strong, theme, Kind, Status};
use egui::{TextEdit, Ui};
use serde_json::{json, Value};

type Answer = Result<(u16, Value), String>;

/// What a code can't give back, said before one is asked for and again before it is used.
pub const CODE_WARNING: &str = "A code can't open your encrypted chats and memory. Lightsmith starts again without them. The encrypted files are kept in a folder of their own in Lightsmith's data folder, and only your old passcode can decrypt them. Lightsmith has no screen for that yet.";
/// How often the lock screen asks whether the other device said yes.
const LOOK: f64 = 3.0;

/// "Den", "Den or Lee", "Den, Lee or Kit".
fn names(v: &Value, last: &str) -> String {
    let all: Vec<&str> = v.as_array().into_iter().flatten().filter_map(|n| n.as_str().or(n["name"].as_str())).collect();
    match all.split_last() {
        Some((l, [])) => l.to_string(),
        Some((l, rest)) => format!("{} {last} {l}", rest.join(", ")),
        None => String::new(),
    }
}

// ------------------------------------------------------------------------------------------------ The lock screen

/// "Forgot it?", in place of the passcode field.
#[derive(Default)]
pub struct Forgot {
    /// GET /unlock/forgot.
    pub view: Value,
    pub code: String,
    pub next: String,
    pub again: String,
    pub note: (Status, String),
    pub busy: bool,
    pub back: bool,
    pub looked: f64,
}

impl Forgot {
    pub fn open(out: &mut Vec<Request>) -> Self { out.push(get("forgot", "/unlock/forgot")); Forgot::default() }

    /// The brain's answer to one of the calls below.
    pub fn answer(&mut self, what: &str, r: Answer) {
        let error = refused(&r).or_else(|| r.as_ref().ok().and_then(|x| x.1["error"].as_str().map(str::to_string)));
        // A look on the side changes nothing about what is being typed or said.
        if what == "forgot" { if let (None, Ok((_, v))) = (&error, r) { self.view = v; } else if self.view.is_null() { self.note = (Status::Bad, error.unwrap_or_default()); } return; }
        self.busy = false;
        match error {
            Some(e) => { if what == "forgot-code" { self.code.clear(); } self.note = (Status::Bad, e); }
            None => { self.note = Default::default(); if let Ok((_, v)) = r { self.view = v; } }
        }
    }

    fn step(&mut self, out: &mut Vec<Request>, what: &str, route: &str, body: Value, says: &str) {
        if self.busy { return; }
        self.busy = true;
        self.note = (Status::Busy, says.into());
        out.push(post(what, route, body));
    }

    /// The new passcode, with the other device's yes or with a code.
    pub fn send(&mut self, out: &mut Vec<Request>) {
        let min = self.view["minLength"].as_u64().unwrap_or(4) as usize;
        let spare = yes(&self.view, "approved");
        if !spare && self.code.trim().is_empty() { self.note = (Status::Bad, "Type the code you were sent.".into()); return; }
        if let Some(why) = new_code_problem(&self.next, &self.again, min) { self.note = (Status::Bad, why); return; }
        if spare {
            self.step(out, "reset", "/unlock/spare-new", json!({ "next": self.next, "again": self.again }), "Saving.");
        } else {
            self.step(out, "forgot-code", "/unlock/code", json!({ "code": self.code, "next": self.next, "again": self.again }), "Checking.");
        }
    }

    fn new_passcode(&mut self, ui: &mut Ui, out: &mut Vec<Request>) {
        secret(ui, &mut self.next, "New passcode");
        ui.add_space(SPACE[1]);
        let r = secret(ui, &mut self.again, "Type it again");
        let go = entered(ui, &r);
        ui.add_space(SPACE[2]);
        if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, "Set passcode and open")).inner.clicked() || go { self.send(out); }
    }

    pub fn show(&mut self, ui: &mut Ui, out: &mut Vec<Request>) {
        let now = ui.input(|i| i.time);
        if yes(&self.view, "asking") {
            if now - self.looked >= LOOK { self.looked = now; out.push(get("forgot", "/unlock/forgot")); }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(LOOK));
        }
        let t = theme(ui);
        let side = ((ui.available_width() - 460.0) / 2.0).max(SPACE[4]);
        let top = (ui.available_height() * 0.16).max(SPACE[4]);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(460.0_f32.min(ui.available_width() - SPACE[4]));
                    ui.add_space(top);
                    ui.label(strong("Reset the owner's passcode", TITLE).color(t.text));
                    ui.add_space(SPACE[2]);
                    self.ways(ui, out);
                    ui.add_space(SPACE[2]);
                    say(ui, self.note.0, &self.note.1);
                    ui.add_space(SPACE[3]);
                    if button(ui, Kind::Ghost, None, "Back").clicked() { self.back = true; }
                });
            });
        });
    }

    fn ways(&mut self, ui: &mut Ui, out: &mut Vec<Request>) {
        let v = self.view.clone();
        if v.is_null() { if self.note.1.is_empty() { muted(ui, "Loading."); } return; }
        let (email, discord, spare) = (yes(&v, "email"), yes(&v, "discord"), yes(&v, "spare"));
        if yes(&v, "approved") {
            say(ui, Status::Ok, &format!("{} allowed it. Make a new passcode. Your chats and memory stay as they are.", st(&v, "by")));
            ui.add_space(SPACE[2]);
            self.new_passcode(ui, out);
            return;
        }
        if !spare && !email && !discord {
            muted(ui, "No way to reset it is set up on this computer, so only the passcode opens Lightsmith. Once you are in, set one up in Settings, Data and privacy, Passcode reset.");
            return;
        }
        if spare {
            heading(ui, "With your other device");
            let who = names(&v["keptBy"], "or");
            if yes(&v, "asking") {
                muted(ui, &format!("Waiting for {who}. On that device, open Settings, Data and privacy, Passcode reset, and press Let it reset. The request ends after 15 minutes."));
            } else {
                muted(ui, &format!("{who} keeps a spare key for this computer. Nothing is lost: encrypted chats and memory stay as they are."));
                ui.add_space(SPACE[2]);
                if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, "Ask my other device")).inner.clicked() { self.step(out, "forgot-ask", "/unlock/spare-ask", json!({}), "Asking."); }
            }
        }
        if !email && !discord { return; }
        if spare { ui.add_space(SPACE[3]); divider(ui); }
        heading(ui, "With a one-time code");
        if yes(&v, "encrypt") { say(ui, Status::Warn, CODE_WARNING); } else { muted(ui, "Your chats and memory stay as they are."); }
        ui.add_space(SPACE[2]);
        let sent = yes(&v, "codeSent");
        if sent {
            let to = if st(&v, "via") == "discord" { "your Discord messages".to_string() } else { st(&v, "to") };
            muted(ui, &format!("A code was sent to {to}. It works once, for 10 minutes."));
            ui.add_space(SPACE[1]);
            ui.add(TextEdit::singleline(&mut self.code).hint_text("Code").desired_width(200.0));
            ui.add_space(SPACE[1]);
            self.new_passcode(ui, out);
            ui.add_space(SPACE[2]);
        }
        ui.horizontal(|ui| {
            for (on, via, first, more) in [(email, "email", "Email me a code", "Email a new code"), (discord, "discord", "Send a code to my Discord", "Send a new code to my Discord")] {
                let kind = if sent { Kind::Ghost } else { Kind::Secondary };
                if on && ui.add_enabled_ui(!self.busy, |ui| button(ui, kind, None, if sent { more } else { first })).inner.clicked() {
                    self.step(out, "forgot-send", "/unlock/send-code", json!({ "via": via }), "Sending.");
                }
            }
        });
    }
}

// ------------------------------------------------------------------------------------------------ Settings, Passcode reset

/// A spare key for this computer on another device, and the spare keys this computer keeps for others.
#[derive(Default)]
pub struct PasscodeReset {
    /// GET /api/lock/reset and GET /api/spares.
    pub view: Value,
    pub spares: Value,
    pub note: (Status, String),
    pub busy: bool,
    pub out: Vec<Request>,
    pub closed: bool,
    looking: bool,
    looked: f64,
}

const RESET: &str = "/api/lock/reset";
const SPARES: &str = "/api/spares";

impl PasscodeReset {
    pub fn open() -> Self { PasscodeReset { out: vec![get("view", RESET), get("spares", SPARES)], looking: true, ..Default::default() } }

    fn send(&mut self, what: &str, route: &str, body: Value) { self.busy = true; self.note = (Status::Busy, "Working.".into()); self.out.push(post(what, route, body)); }

    pub fn answer(&mut self, what: &str, r: Answer) {
        let error = refused(&r);
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        if what == "spares" {
            self.looking = false;
            match error { None => self.spares = body, Some(e) => if self.spares.is_null() { self.spares = json!({}); self.note = (Status::Bad, e); } }
            return;
        }
        self.busy = false;
        if let Some(e) = error { self.note = (Status::Bad, e); return; }
        match what {
            "view" | "change" => { self.view = body; if what == "change" { self.note = (Status::Ok, "Saved.".into()); } }
            _ => {
                self.note = (Status::Ok, match what {
                    "let" => format!("{} can make a new passcode now, on its lock screen.", st(&body, "bob")),
                    "keep" => "This computer keeps its spare key now.".into(),
                    _ => "Deleted.".into(),
                });
                self.looking = true;
                self.out.push(get("spares", SPARES));
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "passcode-reset", "Passcode reset", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        if self.view.is_null() { say(ui, self.note.0, if self.note.1.is_empty() { "Loading." } else { &self.note.1 }); return; }
        let (v, s) = (self.view.clone(), self.spares.clone());
        let list = |k: &str| s[k].as_array().cloned().unwrap_or_default();
        let (kept, others) = (list("kept"), list("bobs"));
        // Another device may be asking right now.
        let now = ui.input(|i| i.time);
        if !kept.is_empty() {
            if !self.looking && now - self.looked >= 10.0 { self.looked = now; self.looking = true; self.out.push(get("spares", SPARES)); }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(10));
        }
        muted(ui, "One of your other devices can keep a spare key for this computer. If you forget the passcode, that device lets you make a new one, and nothing is lost.");
        ui.add_space(SPACE[2]);
        let left = (v["offerUntil"].as_f64().unwrap_or(0.0) - now_ms()) / 60_000.0;
        let by = names(&v["keptBy"], "and");
        if left > 0.0 {
            row(ui, "Spare key", &format!("Ready to pick up for {} more minutes. On the other device, open this panel and press Keep its spare key.", left.ceil()), |ui| { if self.press(ui, Kind::Secondary, "Cancel") { self.send("change", RESET, json!({ "cancel": true })); } });
        } else {
            let help = if by.is_empty() { "No device keeps one yet.".to_string() } else { format!("Kept by {by}.") };
            row(ui, "Spare key", &help, |ui| { if self.press(ui, Kind::Primary, "Get a spare key ready") { self.send("change", RESET, json!({ "offer": true })); } });
        }
        if !by.is_empty() {
            row(ui, "Stop every spare key", "For a lost or sold device. None of them can reset this computer after that.", |ui| { if self.press(ui, Kind::Secondary, "Stop all") { self.send("change", RESET, json!({ "drop": true })); } });
        }
        divider(ui);
        heading(ui, "Your other devices");
        if s.is_null() { muted(ui, "Loading."); }
        else if kept.is_empty() && others.is_empty() { muted(ui, "Pair another computer in Settings, Devices first."); }
        for k in &kept {
            let ask = yes(k, "asking");
            row(ui, &st(k, "bob"), if ask { "Its lock screen is asking for a reset now." } else { "This computer keeps its spare key." }, |ui| {
                if self.press(ui, Kind::Ghost, "Delete key") { self.send("forget", SPARES, json!({ "forget": k["id"] })); }
                if ask && self.press(ui, Kind::Primary, "Let it reset") { self.send("let", SPARES, json!({ "letReset": k["id"] })); }
            });
        }
        for o in others.iter().filter(|o| !kept.iter().any(|k| k["address"] == o["address"])) {
            row(ui, &st(o, "name"), "Get its spare key ready there first, in this same panel.", |ui| { if self.press(ui, Kind::Secondary, "Keep its spare key") { self.send("keep", SPARES, json!({ "pickup": o["address"] })); } });
        }
        ui.add_space(SPACE[2]);
        muted(ui, "A one-time code by email or Discord also opens the lock screen, but not encrypted chats and memory. Both have their own switch in Data and privacy, under advanced settings.");
        ui.add_space(SPACE[1]);
        say(ui, self.note.0, &self.note.1);
    }

    fn press(&self, ui: &mut Ui, kind: Kind, word: &str) -> bool { ui.add_enabled_ui(!self.busy, |ui| button(ui, kind, None, word)).inner.clicked() }
}

fn now_ms() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_and_a_new_passcode_are_sent_together() {
        let mut out = vec![];
        let mut f = Forgot::open(&mut out);
        assert_eq!(out.remove(0).route, "/unlock/forgot");
        f.answer("forgot", Ok((200, json!({ "email": true, "encrypt": true, "codeSent": true, "minLength": 4 }))));
        f.send(&mut out);
        assert!(out.is_empty() && f.note.1.contains("code you were sent"));
        (f.code, f.next, f.again) = ("12345678".into(), "abcd".into(), "abce".into());
        f.send(&mut out);
        assert!(out.is_empty() && f.note.1.contains("different"));
        f.again = "abcd".into();
        f.send(&mut out);
        assert_eq!((out[0].route.as_str(), &out[0].body), ("/unlock/code", &json!({ "code": "12345678", "next": "abcd", "again": "abcd" })));
        f.answer("forgot-code", Err("That code isn't right.".into()));
        assert!(f.code.is_empty() && f.next == "abcd" && !f.busy);
        assert_eq!(f.view["email"], true, "a refusal keeps the screen");
    }

    #[test]
    fn once_the_other_device_says_yes_no_code_is_needed() {
        let mut out = vec![];
        let mut f = Forgot::default();
        f.answer("forgot", Ok((200, json!({ "spare": true, "keptBy": ["Den"], "approved": true, "by": "Den", "minLength": 4 }))));
        (f.next, f.again) = ("abcd".into(), "abcd".into());
        f.send(&mut out);
        assert_eq!((out[0].route.as_str(), &out[0].body), ("/unlock/spare-new", &json!({ "next": "abcd", "again": "abcd" })));
        assert_eq!(names(&json!(["Den", { "name": "Lee" }, "Kit"]), "or"), "Den, Lee or Kit");
    }

    #[test]
    fn the_panel_looks_again_after_it_gives_a_key_back() {
        let mut p = PasscodeReset::open();
        assert_eq!(p.out.len(), 2);
        p.out.clear();
        p.answer("view", Ok((200, json!({ "keptBy": [] }))));
        p.answer("spares", Ok((200, json!({ "kept": [{ "id": "a", "bob": "Den", "asking": true }], "bobs": [] }))));
        p.answer("let", Ok((200, json!({ "ok": true, "bob": "Den" }))));
        assert!(p.note.1.starts_with("Den can make a new passcode"));
        assert_eq!(p.out[0].route, SPARES);
        p.answer("change", Err("Turn on Passcode lock first.".into()));
        assert_eq!(p.note.1, "Turn on Passcode lock first.");
    }
}
