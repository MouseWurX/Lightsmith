// The settings panels that are more than a form: Back up or restore, the Health page, Pair a phone, Pair a computer
// and Serverless cloud GPUs. Each is drawn
// as a dialog over the settings window from the brain's answers. Nothing here calls the brain: a panel queues
// `Request`s in `out`, the settings page makes them and hands each answer back with `answer`.
use crate::tokens::*;
use crate::widgets::{badge, button, divider, heading, strong, switch, theme, Kind, Status};
use egui::{ComboBox, Frame, Margin, RichText, ScrollArea, Stroke, TextEdit, Ui};
use serde_json::{json, Value};

/// A call a panel wants made. `what` comes back with the answer.
/// `privacy_ok` names the privacy cards the person confirmed for this call (sent as x-bob-privacy-ok), empty for most.
#[derive(Clone, Debug, PartialEq)]
pub struct Request { pub what: String, pub method: &'static str, pub route: String, pub body: Value, pub privacy_ok: String }

pub(crate) fn get(what: &str, route: &str) -> Request { Request { what: what.into(), method: "GET", route: route.into(), body: Value::Null, privacy_ok: String::new() } }
pub(crate) fn post(what: &str, route: &str, body: Value) -> Request { Request { what: what.into(), method: "POST", route: route.into(), body, privacy_ok: String::new() } }

/// The brain's reason when it says no: its `error`, or the status.
pub fn refused(r: &Result<(u16, Value), String>) -> Option<String> {
    match r {
        Err(e) => Some(e.clone()),
        Ok((200, b)) if b.get("cancelled") == Some(&json!(true)) => None,
        Ok((st, b)) if *st >= 400 || b.get("ok") == Some(&json!(false)) => {
            let problems: Vec<&str> = b["problems"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            Some(b["error"].as_str().or(b["why"].as_str()).map(str::to_string).or_else(|| (!problems.is_empty()).then(|| problems.join(" "))).unwrap_or_else(|| format!("the brain answered {}", st)))
        }
        _ => None,
    }
}

fn file_name(p: &str) -> &str { p.rsplit(['/', '\\']).next().unwrap_or(p) }
pub(crate) fn st(v: &Value, k: &str) -> String { match v.get(k) { Some(Value::String(s)) => s.clone(), Some(Value::Number(n)) => n.to_string(), _ => String::new() } }

/// A brain time (milliseconds, or an ISO string in UTC) in milliseconds.
pub fn ms_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| *x > 0.0),
        Value::String(x) if x.len() >= 19 => {
            let n = |a: usize, b: usize| x.get(a..b).and_then(|p| p.parse::<i64>().ok());
            let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
            // Days since 1970 from a civil date (Howard Hinnant's algorithm).
            let y2 = if m <= 2 { y - 1 } else { y };
            let era = y2.div_euclid(400); let yoe = y2 - era * 400;
            let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
            let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
            Some(((days * 86400 + hh * 3600 + mm * 60 + ss) * 1000) as f64)
        }
        _ => None,
    }
}

/// How long ago, in words ("3 hours ago"): no time zone needed.
pub fn ago(v: &Value, now_ms: f64) -> String {
    let Some(t) = ms_of(v) else { return String::new() };
    let mins = ((now_ms - t) / 60000.0).max(0.0) as i64;
    let n = |x: i64, unit: &str| format!("{} {}{} ago", x, unit, if x == 1 { "" } else { "s" });
    match mins { 0 => "just now".into(), 1..=59 => n(mins, "minute"), 60..=1439 => n(mins / 60, "hour"), 1440..=2879 => "yesterday".into(), _ => n(mins / 1440, "day") }
}

/// One line of feedback: green when done, red when refused, muted otherwise.
pub(crate) fn say(ui: &mut Ui, s: Status, text: &str) {
    if text.is_empty() { return; }
    let t = theme(ui);
    let c = match s { Status::Ok => t.success, Status::Bad => t.danger, Status::Warn => t.warning, _ => t.muted };
    ui.label(RichText::new(text).size(SMALL).color(c));
}

pub(crate) fn muted(ui: &mut Ui, text: &str) { let t = theme(ui); ui.label(RichText::new(text).size(SMALL).color(t.muted)); }

/// A privacy card inside a panel: Some(true) once Turn on is pressed, Some(false) on Cancel.
fn privacy_box(ui: &mut Ui, card: &Value) -> Option<bool> {
    let t = theme(ui);
    let mut said = None;
    Frame::new().fill(t.surface2).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
        ui.label(strong(&st(card, "name"), BODY).color(t.text));
        for (k, label) in [("sends", "Sends"), ("to", "To"), ("sees", "Who sees it")] { if !st(card, k).is_empty() { muted(ui, &format!("{}: {}", label, st(card, k))); } }
        for a in card["advice"].as_array().into_iter().flatten().filter_map(Value::as_str) { muted(ui, a); }
        ui.horizontal(|ui| {
            if button(ui, Kind::Primary, None, "Turn on").clicked() { said = Some(true); }
            if button(ui, Kind::Ghost, None, "Cancel").clicked() { said = Some(false); }
        });
    });
    ui.add_space(SPACE[2]);
    said
}

/// The dialog every panel sits in. Returns true when it should close.
pub(crate) fn dialog(ctx: &egui::Context, id: &str, title: &str, body: impl FnOnce(&mut Ui)) -> bool {
    let t = crate::theme_of(ctx);
    let height = (ctx.content_rect().height() - 160.0).max(240.0);
    let mut close = false;
    let r = egui::Modal::new(egui::Id::new(("settings-panel", id)))
        .frame(Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[4] as i8)))
        .show(ctx, |ui| {
            ui.set_width(560.0_f32.min(ctx.content_rect().width() - 64.0));
            ui.horizontal(|ui| {
                ui.label(strong(title, SUBTITLE).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if button(ui, Kind::Ghost, None, "Close").clicked() { close = true; } });
            });
            ui.add_space(SPACE[1]);
            ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
        });
    close || r.should_close()
}

pub(crate) fn row(ui: &mut Ui, label: &str, help: &str, control: impl FnOnce(&mut Ui)) {
    let t = theme(ui);
    ui.horizontal(|ui| {
        let right = 260.0_f32.min(ui.available_width() * 0.5);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - right - SPACE[2]);
            ui.label(RichText::new(label).color(t.text));
            if !help.is_empty() { ui.label(RichText::new(help).size(SMALL).color(t.muted)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(SPACE[1]);
}

// ------------------------------------------------------------------------------------------------ Back up or restore

#[derive(Default)]
pub struct Backup {
    /// GET /api/backup: parts, keysHere, minPasscode, settings, state, lastRestore, waiting, canRestart.
    pub view: Value,
    pub parts: Vec<String>,
    pub keys: bool,
    pub pass: String,
    pub pass2: String,
    pub save_note: (Status, String),
    /// The backup picked to restore (POST /api/backup/pick).
    pub pick: Option<Value>,
    pub rparts: Vec<String>,
    pub rkeys: bool,
    pub rpass: String,
    pub restore_note: (Status, String),
    pub folder: String,
    pub auto_note: (Status, String),
    pub busy: bool,
    /// Now, in milliseconds since 1970, for "3 hours ago" (set by the page).
    pub now: f64,
    pub out: Vec<Request>,
    pub closed: bool,
}

impl Backup {
    pub fn open() -> Self { let mut b = Backup::default(); b.out.push(get("view", "/api/backup")); b }

    fn min_pass(&self) -> usize { self.view["minPasscode"].as_u64().unwrap_or(8) as usize }

    /// Why Save cannot go yet, if it cannot.
    pub fn save_problem(&self) -> Option<String> {
        if self.parts.is_empty() && !self.keys { return Some("Choose at least one part to back up.".into()); }
        if self.keys && self.pass.chars().count() < self.min_pass() { return Some(format!("The passcode needs at least {} characters.", self.min_pass())); }
        if self.keys && self.pass != self.pass2 { return Some("The two passcodes are different.".into()); }
        None
    }

    pub fn save(&mut self) {
        if let Some(p) = self.save_problem() { self.save_note = (Status::Bad, p); return; }
        self.busy = true;
        self.save_note = (Status::Busy, "Choose where to save the backup in the window that opened.".into());
        self.out.push(post("save", "/api/backup/save", json!({ "parts": self.parts, "keys": self.keys, "passcode": if self.keys { self.pass.clone() } else { String::new() } })));
    }

    pub fn restore(&mut self) {
        let Some(p) = &self.pick else { return };
        if self.rkeys && self.rpass.is_empty() { self.restore_note = (Status::Bad, "Type the passcode the keys were locked with, or turn off Keys and passcodes.".into()); return; }
        if self.rparts.is_empty() && !self.rkeys { self.restore_note = (Status::Bad, "Choose at least one part to restore.".into()); return; }
        self.busy = true;
        self.restore_note = (Status::Busy, "Restoring.".into());
        self.out.push(post("restore", "/api/backup/restore", json!({ "file": p["file"], "parts": self.rparts, "keys": self.rkeys, "passcode": if self.rkeys { self.rpass.clone() } else { String::new() } })));
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        self.busy = false;
        let no = refused(&r);
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            "view" => {
                if let Some(e) = no { self.save_note = (Status::Bad, format!("Could not read the backup settings: {}", e)); return; }
                if self.parts.is_empty() && self.view.is_null() { self.parts = body["parts"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(str::to_string)).collect(); }
                if self.folder.is_empty() { self.folder = st(&body["settings"], "folder"); }
                self.view = body;
            }
            "save" => match no {
                Some(e) => self.save_note = (Status::Bad, format!("Not saved: {}", e)),
                None if body.get("cancelled") == Some(&json!(true)) || body["file"].is_null() => self.save_note = (Status::Off, "Cancelled.".into()),
                None => {
                    let keys = body["keys"].as_u64().unwrap_or(0);
                    self.save_note = (Status::Ok, format!("Saved {} ({} files{}).", file_name(&st(&body, "file")), st(&body, "files"), if keys > 0 { format!(", {} keys locked", keys) } else { String::new() }));
                    if body["lockedChats"] == json!(true) { self.save_note = (Status::Warn, format!("{} Encrypted chats and memory stay encrypted in it: they open only on this computer, with your passcode. To move them, turn off Encrypt chats and memory first, then back up.", self.save_note.1)); }
                    self.pass.clear(); self.pass2.clear();
                }
            },
            "pick" => match no {
                Some(e) => self.restore_note = (Status::Bad, e),
                None if body["file"].is_null() => self.restore_note = (Status::Off, String::new()),
                None => {
                    self.rparts = body["parts"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect();
                    self.rkeys = false; self.rpass.clear();
                    self.restore_note = (Status::Off, String::new());
                    self.pick = Some(body);
                }
            },
            "restore" => match no {
                Some(e) => self.restore_note = (Status::Bad, format!("Not restored: {}", e)),
                None => {
                    let mut s = format!("{} files are ready and go in at the next start.", st(&body, "files"));
                    let k = &body["keys"];
                    for (f, words) in [("restored", "Keys put back"), ("kept", "Keys kept as they were")] {
                        let l: Vec<&str> = k[f].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                        if !l.is_empty() { s.push_str(&format!(" {}: {}.", words, l.join(", "))); }
                    }
                    let failed: Vec<&str> = k["failed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    self.restore_note = if failed.is_empty() { (Status::Ok, s) } else { (Status::Warn, format!("{} Could not save {}: enter them again in Settings.", s, failed.join(", "))) };
                    self.pick = None;
                    self.view["waiting"] = json!(true);
                }
            },
            "restart" => if let Some(e) = no { self.restore_note = (Status::Bad, e) } else { self.restore_note = (Status::Busy, "Restarting.".into()) },
            "browse" => match no {
                Some(e) => self.auto_note = (Status::Bad, e),
                None => if let Some(f) = body["folder"].as_str().filter(|f| !f.is_empty()) { self.folder = f.into(); self.auto(json!({ "folder": f })); },
            },
            "auto" => match no {
                Some(e) => self.auto_note = (Status::Bad, format!("Not saved: {}", e)),
                None => { for k in ["settings", "state"] { if body.get(k).is_some() { self.view[k] = body[k].clone(); } } self.auto_note = (Status::Ok, "Saved.".into()); }
            },
            "now" => match no {
                Some(e) => self.auto_note = (Status::Bad, e),
                None => { if body.get("state").is_some() { self.view["state"] = body["state"].clone(); } self.auto_note = (Status::Ok, format!("Saved {}.", file_name(&st(&body, "file")))); }
            },
            _ => {}
        }
    }

    fn auto(&mut self, patch: Value) { self.auto_note = (Status::Busy, "Saving.".into()); self.out.push(post("auto", "/api/backup", json!({ "backup": patch }))); }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "backup", "Back up or restore", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        if self.view.is_null() { say(ui, self.save_note.0, if self.save_note.1.is_empty() { "Loading." } else { &self.save_note.1 }); return; }
        let v = self.view.clone();
        // Save
        heading(ui, "Save a backup");
        muted(ui, "Choose what goes in. The computer asks where to save the file.");
        for p in v["parts"].as_array().into_iter().flatten() {
            let id = st(p, "id");
            let mut on = self.parts.contains(&id);
            row(ui, &st(p, "label"), &st(p, "what"), |ui| { if switch(ui, &mut on).changed() { if on { self.parts.push(id.clone()) } else { self.parts.retain(|x| x != &id) } } });
        }
        row(ui, "Keys and passcodes", &format!("API keys, bot tokens and the device passcode ({} on this computer), locked with a passcode you type here. Restoring them needs the same passcode.", st(&v, "keysHere")), |ui| { switch(ui, &mut self.keys); });
        if self.keys {
            row(ui, "Passcode", &format!("At least {} characters. Keep it somewhere safe.", self.min_pass()), |ui| { ui.add(TextEdit::singleline(&mut self.pass).password(true).desired_width(200.0)); });
            row(ui, "Type it again", "", |ui| { ui.add(TextEdit::singleline(&mut self.pass2).password(true).desired_width(200.0)); });
        }
        if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, "Save a backup")).inner.clicked() { self.save(); }
        say(ui, self.save_note.0, &self.save_note.1);

        // Restore
        ui.add_space(SPACE[2]);
        heading(ui, "Restore from a backup");
        if let Some(r) = v.get("lastRestore").filter(|r| r.is_object()) {
            muted(ui, &format!("Last restore: {} files, {}.{}", st(r, "placed"), ago(&r["at"], self.now), if st(r, "keptIn").is_empty() { String::new() } else { format!(" What was here before is in {}.", st(r, "keptIn")) }));
        }
        if v["waiting"] == json!(true) {
            say(ui, Status::Ok, "A restore is ready. It goes in when the app starts again.");
            if v["canRestart"] == json!(true) && button(ui, Kind::Secondary, None, "Restart now").clicked() { self.out.push(post("restart", "/api/backup/restart", json!({}))); }
        }
        match self.pick.clone() {
            None => { if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Secondary, None, "Choose a backup file")).inner.clicked() { self.busy = true; self.out.push(post("pick", "/api/backup/pick", json!({}))); } }
            Some(p) => {
                let t = theme(ui);
                Frame::new().stroke(Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(strong(file_name(&st(&p, "file")), BODY).color(t.text));
                    let os = match st(&p, "platform").as_str() { "win32" => " on Windows", "darwin" => " on macOS", "linux" => " on Linux", _ => "" };
                    muted(ui, &format!("Made {}{}{}{}.", ago(&p["made"], self.now), if st(&p, "version").is_empty() { String::new() } else { format!(" by version {}", st(&p, "version")) }, os, if p["auto"] == json!(true) { " (automatic)" } else { "" }));
                    let names: Vec<(String, String)> = v["parts"].as_array().into_iter().flatten().map(|x| (st(x, "id"), st(x, "label"))).collect();
                    for id in p["parts"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        let label = names.iter().find(|(i, _)| i == id).map(|(_, l)| l.clone()).unwrap_or_else(|| id.to_string());
                        let mut on = self.rparts.iter().any(|x| x == id);
                        row(ui, &label, &format!("{} files", st(&p["counts"], id)), |ui| { if switch(ui, &mut on).changed() { if on { self.rparts.push(id.into()) } else { self.rparts.retain(|x| x != id) } } });
                    }
                    if p["keys"] == json!(true) {
                        row(ui, "Keys and passcodes", "A key this computer already has is kept as it is.", |ui| { switch(ui, &mut self.rkeys); });
                        if self.rkeys { row(ui, "Passcode", "The passcode the keys were locked with.", |ui| { ui.add(TextEdit::singleline(&mut self.rpass).password(true).desired_width(200.0)); }); }
                    } else { muted(ui, "This backup holds no keys. Enter them again in Settings where each one is used."); }
                    muted(ui, "Files with the same name are replaced; what was here is kept in the archive folder. Phone access, Discord, Telegram, rented GPUs, cloud models, tools, schedules and automatic backup come back turned off.");
                    ui.horizontal(|ui| {
                        if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, "Restore")).inner.clicked() { self.restore(); }
                        if button(ui, Kind::Ghost, None, "Choose another").clicked() { self.pick = None; }
                    });
                });
            }
        }
        say(ui, self.restore_note.0, &self.restore_note.1);

        // Automatic
        ui.add_space(SPACE[2]);
        heading(ui, "Automatic backup");
        let s = v["settings"].clone();
        let mut on = s["auto"] == json!(true);
        row(ui, "Back up automatically", "Saves a backup to the folder below and keeps the newest few. Automatic backups never hold keys.", |ui| {
            if switch(ui, &mut on).changed() { let f = self.folder.clone(); self.auto(json!({ "auto": on, "folder": f })); }
        });
        let mut browse = false;
        let mut save_folder = false;
        row(ui, "Folder", "A folder on another drive, or one your cloud storage copies.", |ui| {
            browse = button(ui, Kind::Secondary, None, "Browse").clicked();
            let r = ui.add(TextEdit::singleline(&mut self.folder).hint_text("Not set").desired_width(180.0));
            save_folder = r.lost_focus() && self.folder != st(&s, "folder");
        });
        if browse { self.out.push(post("browse", "/api/backup/browse", json!({}))); }
        if save_folder { let f = self.folder.clone(); self.auto(json!({ "folder": f })); }
        let every = if st(&s, "every") == "day" { "day" } else { "week" };
        let mut pick = every;
        row(ui, "How often", "", |ui| {
            ComboBox::from_id_salt("backup-every").selected_text(if every == "day" { "Every day" } else { "Every week" }).width(160.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut pick, "day", "Every day");
                ui.selectable_value(&mut pick, "week", "Every week");
            });
        });
        if pick != every { self.auto(json!({ "every": pick })); }
        let keep = s["keep"].as_i64().unwrap_or(5);
        let mut k = keep;
        row(ui, "Keep the newest", "", |ui| { ui.add(egui::DragValue::new(&mut k).range(1..=30).suffix(" backups")); });
        if k != keep { self.auto(json!({ "keep": k })); }
        let has_folder = !st(&s, "folder").is_empty();
        if ui.add_enabled_ui(has_folder && !self.busy, |ui| button(ui, Kind::Secondary, None, "Back up now")).inner.clicked() { self.auto_note = (Status::Busy, "Saving.".into()); self.out.push(post("now", "/api/backup/now", json!({}))); }
        let a = &v["state"];
        if !st(a, "lastError").is_empty() { say(ui, Status::Bad, &format!("The last automatic backup failed: {}", st(a, "lastError"))); }
        else if ms_of(&a["lastAuto"]).is_some() { muted(ui, &format!("Last one: {}{}.", ago(&a["lastAuto"], self.now), if st(a, "lastFile").is_empty() { String::new() } else { format!(", {}", file_name(&st(a, "lastFile"))) })); }
        say(ui, self.auto_note.0, &self.auto_note.1);
    }
}

// ------------------------------------------------------------------------------------------------ Health

#[derive(Default)]
pub struct Health {
    /// GET /api/health: { checks: [{ label, level, says, lines, fix: { id, label } }] }.
    pub view: Value,
    pub note: (Status, String),
    /// A page a fix asks to open ("go:<page>").
    pub go_to: Option<String>,
    pub out: Vec<Request>,
    pub closed: bool,
}

pub fn level(l: &str) -> (Status, &'static str) {
    match l { "ok" => (Status::Ok, "Fine"), "info" => (Status::Off, "Note"), "warn" => (Status::Warn, "Check"), _ => (Status::Bad, "Needs attention") }
}

impl Health {
    pub fn open() -> Self { let mut h = Health::default(); h.out.push(get("view", "/api/health")); h }

    pub fn fix(&mut self, id: &str) {
        if let Some(page) = id.strip_prefix("go:") { self.go_to = Some(page.into()); return; }
        self.note = (Status::Busy, "Working.".into());
        self.out.push(post("fix", "/api/health", json!({ "fix": id })));
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        match refused(&r) {
            Some(e) => self.note = (Status::Bad, if what == "fix" { format!("That did not work: {}", e) } else { format!("Could not read the health checks: {}", e) }),
            None => {
                let body = r.map(|x| x.1).unwrap_or(Value::Null);
                if body.get("checks").is_some() { self.view = body; }
                self.note = if what == "fix" { (Status::Ok, "Done. The checks below are fresh.".into()) } else { (Status::Off, String::new()) };
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "health", "Health", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "This page only looks. Nothing changes until you press a fix.");
        say(ui, self.note.0, &self.note.1);
        if self.view.is_null() { if self.note.1.is_empty() { muted(ui, "Checking."); } return; }
        let checks = self.view["checks"].as_array().cloned().unwrap_or_default();
        // What needs you first.
        let rank = |c: &Value| match c["level"].as_str() { Some("ok") => 3, Some("info") => 2, Some("warn") => 1, _ => 0 };
        let mut sorted = checks.clone();
        sorted.sort_by_key(rank);
        let mut press = None;
        for (i, c) in sorted.iter().enumerate() {
            if i > 0 { divider(ui); }
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                let (s, word) = level(c["level"].as_str().unwrap_or(""));
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 150.0);
                    ui.horizontal(|ui| { ui.label(strong(&st(c, "label"), BODY).color(t.text)); badge(ui, s, word); });
                    ui.label(RichText::new(st(c, "says")).size(SMALL).color(t.muted));
                    for l in c["lines"].as_array().into_iter().flatten().filter_map(Value::as_str) { ui.label(RichText::new(l).monospace().size(SMALL).color(t.muted)); }
                });
                if let Some(f) = c.get("fix").filter(|f| f.is_object()) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if button(ui, Kind::Secondary, None, &st(f, "label")).clicked() { press = Some(st(f, "id")); } });
                }
            });
        }
        ui.add_space(SPACE[2]);
        if button(ui, Kind::Ghost, None, "Check again").clicked() { self.note = (Status::Off, String::new()); self.out.push(get("view", "/api/health")); }
        if let Some(id) = press { self.fix(&id); }
    }
}

// ------------------------------------------------------------------------------------------------ Pair a phone

#[derive(Default)]
pub struct Phone {
    /// GET /api/phone-access: enabled, live, hosts, found, home, homeNet, passcodeSet, port, firewall.
    pub view: Value,
    /// A passcode just made: shown once.
    pub passcode: String,
    pub restart: bool,
    /// "Make a new passcode" signs every phone out, so it takes a second press.
    pub confirm_new: bool,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

impl Phone {
    pub fn open() -> Self { let mut p = Phone::default(); p.out.push(get("view", "/api/phone-access")); p }

    fn change(&mut self, patch: Value) { self.note = (Status::Busy, "Working.".into()); self.out.push(post("change", "/api/phone-access", patch)); }

    /// Turning access on makes a passcode when there is none yet.
    pub fn turn(&mut self, on: bool) {
        let patch = if on && self.view["passcodeSet"] != json!(true) { json!({ "enabled": true, "newPasscode": true }) } else { json!({ "enabled": on }) };
        self.change(patch);
    }

    pub fn new_passcode(&mut self) {
        if !self.confirm_new { self.confirm_new = true; self.note = (Status::Warn, "A new passcode signs out every paired phone and device. Press again to make one.".into()); return; }
        self.confirm_new = false;
        self.change(json!({ "newPasscode": true }));
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if let Some(e) = refused(&r) { self.note = (Status::Bad, e); return; }
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            "view" | "find" => {
                self.view = body;
                // "Check again": keep the addresses found now.
                if what == "find" { let found = self.view["found"].clone(); if found.as_array().is_some_and(|a| !a.is_empty()) { self.change(json!({ "hosts": found })); } else { self.note = (Status::Warn, "No Tailscale address found on this computer.".into()); } }
            }
            "firewall" => {
                if body.get("firewall").is_some() { self.view["firewall"] = body["firewall"].clone(); }
                self.note = if body["ok"] == json!(true) { (Status::Ok, "Done.".into()) } else { (Status::Bad, st(&body, "why")) };
            }
            _ => {
                if let Some(o) = body.as_object() { for (k, v) in o { if k != "passcode" { self.view[k] = v.clone(); } } }
                if let Some(p) = body["passcode"].as_str() { self.passcode = p.into(); }
                if body["restart"] == json!(true) { self.restart = true; }
                self.note = (Status::Ok, "Saved.".into());
            }
        }
    }

    /// Addresses to type into the phone: Tailscale first, then the home network when that is on.
    pub fn addresses(&self) -> Vec<String> {
        let v = &self.view;
        let list = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
        let mut out = list("hosts");
        if out.is_empty() { out = list("found"); }
        if v["homeNet"] == json!(true) { out.extend(list("home")); }
        out
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "phone", "Pair a phone", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        if self.view.is_null() { say(ui, self.note.0, if self.note.1.is_empty() { "Loading." } else { &self.note.1 }); return; }
        let v = self.view.clone();
        muted(ui, "Your phone connects to this computer over Tailscale, or over your home network when that is on, using the address and passcode below.");
        ui.add_space(SPACE[1]);
        let mut on = v["enabled"] == json!(true);
        row(ui, "Mesh access", "Turning this off disconnects every phone at once.", |ui| { if switch(ui, &mut on).changed() { self.turn(on); } });
        if self.restart { say(ui, Status::Warn, "Restart the app to apply this."); }
        else if on && v["live"] != json!(true) { say(ui, Status::Warn, "On, but this computer is not on Tailscale or a home network yet. Start Tailscale and sign in; this is picked up within a minute."); }
        let mut home = v["homeNet"] == json!(true);
        row(ui, "Home network access", "Phones on your home network connect directly. Traffic there is not encrypted by Tailscale, so use it only on a network you trust.", |ui| { if switch(ui, &mut home).changed() { self.change(json!({ "homeNet": home })); } });

        heading(ui, "Address");
        let addrs = self.addresses();
        if addrs.is_empty() { muted(ui, "No address found. Install Tailscale on this computer and sign in, or turn on Home network access."); }
        for a in &addrs {
            let port = st(&v, "port");
            let full = if port.is_empty() || a.contains(':') { a.clone() } else { format!("{}:{}", a, port) };
            ui.label(RichText::new(full).monospace().color(t.text));
        }
        if button(ui, Kind::Ghost, None, "Check again").clicked() { self.out.push(get("find", "/api/phone-access")); }

        heading(ui, "Passcode");
        if !self.passcode.is_empty() {
            ui.label(RichText::new(&self.passcode).monospace().size(SUBTITLE).color(t.text));
            say(ui, Status::Warn, "Type this into your phone now. It is not shown again.");
        } else if v["passcodeSet"] == json!(true) { muted(ui, "Set. It is shown only once, when it is made."); }
        else { muted(ui, "Not set. Turning on access makes one."); }
        if button(ui, if self.confirm_new { Kind::Danger } else { Kind::Secondary }, None, if self.confirm_new { "Make a new passcode and sign out phones" } else { "Make a new passcode" }).clicked() { self.new_passcode(); }

        if on {
            let f = &v["firewall"];
            let rule = |add: bool| post("firewall", "/api/phone-access/firewall", json!({ "add": add }));
            match st(f, "os").as_str() {
                "win" if f["behind"] == json!(true) || f["ruleHere"] != json!(true) => {
                    heading(ui, "Firewall");
                    muted(ui, "Windows Firewall may block phones. One rule allows this app's port only from Tailscale addresses (and your home network when that is on). Windows asks you to approve the change.");
                    if button(ui, Kind::Secondary, None, if f["behind"] == json!(true) { "Update the firewall rule" } else { "Add the firewall rule" }).clicked() { self.note = (Status::Busy, "Waiting for Windows.".into()); self.out.push(rule(true)); }
                }
                "win" => {
                    heading(ui, "Firewall");
                    muted(ui, "Windows Firewall allows Tailscale through to this app.");
                    if button(ui, Kind::Ghost, None, "Remove the firewall rule").clicked() { self.out.push(rule(false)); }
                }
                "linux" if !st(f, "line").is_empty() => { heading(ui, "Firewall"); muted(ui, &format!("Your {} firewall may block Tailscale. Run this in a terminal:", st(f, "firewall"))); ui.label(RichText::new(st(f, "line")).monospace().size(SMALL).color(t.text)); }
                "mac" => { heading(ui, "Firewall"); muted(ui, "If the macOS firewall is on, it asks once whether this app may accept incoming connections. Choose Allow."); }
                _ => {}
            }
        }
        heading(ui, "On the phone");
        muted(ui, "Android: install Tailscale and sign in with the same account, open the app, add the address above, then enter the passcode. iPhone: in Safari, open the address followed by /phone/, enter the passcode, then Share, Add to Home Screen.");
        say(ui, self.note.0, &self.note.1);
    }
}

// ------------------------------------------------------------------------------------------------ Pair a computer

/// Pair a computer: your other computers running Lightsmith (or Bob) found over Tailscale and the home network, a pair
/// by address, the number both screens show, and the pairing asks waiting for a Yes here.
#[derive(Default)]
pub struct Devices {
    /// GET /api/bob-net/find: tailscale, home, bobs (one row per device), offline, door, live, here, homeNet.
    pub find: Value,
    /// GET /api/bob-net/pair: pairing (address -> state, code, name, why) and cards (asks waiting here).
    pub pair: Value,
    /// An address typed by hand.
    pub address: String,
    pub finding: bool,
    /// A pair view is asked for and its answer isn't back yet.
    pub asking: bool,
    /// When the pair view was last asked for (seconds of the window's clock).
    pub asked_at: f64,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

/// What a found device's row says: its status and the words for it.
pub fn device_status(r: &Value) -> (Status, &'static str) {
    if r["paired"] == json!(true) { return (Status::Ok, "Paired"); }
    if r["pairing"]["state"] == "waiting" { return (Status::Busy, "Waiting for Yes"); }
    if r["bob"] == json!(true) {
        if r["needsUpdate"] == json!(true) || r["pair"].as_u64().unwrap_or(0) < 1 { return (Status::Warn, "Needs an update"); }
        if r["door"] == json!(false) { return (Status::Warn, "Mesh access off"); }
        return (Status::Off, "Ready to pair");
    }
    match r["why"].as_str() { Some("door") => (Status::Warn, "Mesh access off"), _ => (Status::Off, "Not running") }
}

/// What an outgoing pairing says (GET /api/bob-net/pair's entry, or a find row's `pairing`).
pub fn pairing_line(p: &Value, name: &str) -> (Status, String) {
    let code = st(p, "code");
    match p["state"].as_str().unwrap_or("") {
        "waiting" => (Status::Busy, format!("Check that {name} shows {code}, then press Yes there.")),
        "paired" | "done" => (Status::Ok, if p["both"] == json!(true) { format!("Paired with {name}, both ways.") } else { format!("Paired with {name}.") }),
        "no" => (Status::Bad, format!("{name} said no.")),
        "failed" => (Status::Bad, if st(p, "why").is_empty() { "Pairing failed. Press Pair again.".into() } else { st(p, "why") }),
        "expired" | "timeout" => (Status::Warn, "Nobody answered in time. Press Pair again.".into()),
        "" => (Status::Off, String::new()),
        other => (Status::Off, other.to_string()),
    }
}

impl Devices {
    pub fn open() -> Self { let mut d = Devices::default(); d.find_again(); d.out.push(get("pair", "/api/bob-net/pair")); d.asking = true; d }

    pub fn find_again(&mut self) { self.finding = true; self.out.push(get("find", "/api/bob-net/find")); }

    pub fn pair_with(&mut self, address: &str) {
        let a = address.trim();
        if a.is_empty() { self.note = (Status::Warn, "Type the other computer's address first, for example 100.64.0.2:7787.".into()); return; }
        self.note = (Status::Busy, format!("Asking {a}."));
        self.out.push(post("start", "/api/bob-net/pair", json!({ "address": a })));
    }

    pub fn reply(&mut self, id: &str, yes: bool) { self.out.push(post("answer", "/api/bob-net/answer", json!({ "id": id, "yes": yes }))); }

    /// Whether anything is waiting on the other computer or on you, so the view is asked for again.
    pub fn live(&self) -> bool {
        let waiting = self.pair["pairing"].as_object().is_some_and(|m| m.values().any(|p| p["state"] == "waiting"));
        waiting || self.pair["cards"].as_array().is_some_and(|c| !c.is_empty())
    }

    /// Ask for the pair view again every two seconds while something waits, every ten otherwise (a new ask may come).
    pub fn tick(&mut self, now: f64) {
        if self.asking { return; }
        let every = if self.live() { 2.0 } else { 10.0 };
        if now - self.asked_at >= every { self.asked_at = now; self.asking = true; self.out.push(get("pair", "/api/bob-net/pair")); }
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if what == "pair" { self.asking = false; }
        if what == "find" { self.finding = false; }
        if let Some(e) = refused(&r) { self.note = (Status::Bad, e); return; }
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            "find" => self.find = body,
            "pair" => self.pair = body,
            "start" => {
                let a = st(&body, "address");
                if !a.is_empty() { self.pair["pairing"][a.as_str()] = body.clone(); }
                self.note = (Status::Off, String::new());
                self.address.clear();
            }
            "answer" => {
                self.note = if body["ok"] == json!(false) { (Status::Bad, st(&body, "why")) } else { (Status::Ok, "Answered.".into()) };
                self.asking = true;
                self.out.push(get("pair", "/api/bob-net/pair"));
            }
            _ => {}
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.tick(now);
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        if dialog(ctx, "devices", "Pair a computer", |ui| self.body(ui)) { self.closed = true; }
    }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "Pair this computer with your other computers running Lightsmith. Both need Mesh access on. A four-digit number shows on both screens; press Yes on the other computer only when the numbers match.");
        let f = self.find.clone();
        if !f.is_null() && f["here"] == json!(false) {
            say(ui, Status::Warn, "Mesh access is off here, or this computer is not on Tailscale or a home network. Turn on Mesh access in this section, and start Tailscale or turn on Home network access.");
        }

        // Asks from other computers, waiting for your answer.
        let cards = self.pair["cards"].as_array().cloned().unwrap_or_default();
        let mut reply = None;
        if !cards.is_empty() {
            heading(ui, "Waiting for you");
            for c in &cards {
                let name = if st(c, "name").is_empty() { st(c, "address") } else { st(c, "name") };
                ui.label(strong(&format!("{name} wants to pair"), BODY).color(t.text));
                ui.label(RichText::new(format!("Number: {}", st(c, "number"))).monospace().size(SUBTITLE).color(t.text));
                muted(ui, &format!("Press Yes only if {name} shows the same number.{}", if c["already"] == json!(true) { " It is already paired; Yes pairs it again with a new passcode." } else { "" }));
                ui.horizontal(|ui| {
                    if button(ui, Kind::Primary, None, "Yes, pair").clicked() { reply = Some((st(c, "id"), true)); }
                    if button(ui, Kind::Ghost, None, "No").clicked() { reply = Some((st(c, "id"), false)); }
                });
                ui.add_space(SPACE[1]);
            }
        }
        if let Some((id, yes)) = reply { self.reply(&id, yes); }

        heading(ui, "Found");
        let rows = f["bobs"].as_array().cloned().unwrap_or_default();
        let mut pair = None;
        if self.finding && f.is_null() { muted(ui, "Looking on Tailscale and your home network."); }
        else if f["tailscale"] == json!(false) && f["home"] == json!(false) { muted(ui, "Tailscale is not running here and Home network access is off, so there is nowhere to look. You can still pair by address below."); }
        else if rows.is_empty() { muted(ui, "No other computers found. Make sure Lightsmith is open on them with Mesh access on."); }
        for (i, r) in rows.iter().enumerate() {
            if i > 0 { divider(ui); }
            let name = if st(r, "name").is_empty() { st(r, "device") } else { st(r, "name") };
            let (s, word) = device_status(r);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 120.0);
                    ui.horizontal(|ui| { ui.label(strong(&name, BODY).color(t.text)); badge(ui, s, word); });
                    let via = match r["via"].as_str() { Some("home") => "home network", Some("tailscale") => "Tailscale", _ => "" };
                    ui.label(RichText::new(if via.is_empty() { st(r, "address") } else { format!("{} over {via}", st(r, "address")) }).size(SMALL).color(t.muted));
                    let (ps, line) = pairing_line(&r["pairing"], &name);
                    say(ui, ps, &line);
                });
                if r["bob"] == json!(true) && r["paired"] != json!(true) && r["pairing"]["state"] != "waiting" {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if button(ui, Kind::Secondary, None, "Pair").clicked() { pair = Some(st(r, "address")); } });
                }
            });
        }
        let offline: Vec<&str> = f["offline"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !offline.is_empty() { muted(ui, &format!("Offline on Tailscale: {}.", offline.join(", "))); }
        ui.add_space(SPACE[1]);
        if button(ui, Kind::Ghost, None, if self.finding { "Looking" } else { "Look again" }).clicked() && !self.finding { self.find_again(); }

        // Pairings started by address, which the list above doesn't show.
        let shown: Vec<String> = rows.iter().map(|r| st(r, "address")).collect();
        if let Some(m) = self.pair["pairing"].as_object() {
            for (a, p) in m.iter().filter(|(a, _)| !shown.contains(a)) {
                let name = if st(p, "name").is_empty() { a.clone() } else { st(p, "name") };
                let (ps, line) = pairing_line(p, &name);
                say(ui, ps, &line);
            }
        }

        heading(ui, "Pair by address");
        muted(ui, "For a computer the list doesn't show: its Tailscale or home network address, with the port.");
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.address).hint_text("100.64.0.2:7787").desired_width(220.0));
            if button(ui, Kind::Secondary, None, "Pair").clicked() { pair = Some(self.address.clone()); }
        });
        if let Some(a) = pair { self.pair_with(&a); }
        say(ui, self.note.0, &self.note.1);
    }
}

// ------------------------------------------------------------------------------------------------ Serverless cloud GPUs

/// One endpoint being added: the fields the person types.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct EndpointDraft { pub name: String, pub endpoint_id: String, pub model: String, pub card: String, pub per_hour: String, pub storage: String, pub image: String, pub model_path: String, pub volume: String, pub hf_model: String }

/// The worker image Lightsmith publishes (.github/workflows/worker-image.yml), tagged by the Lamplight release it
/// carries.
pub const WORKER_IMAGE: &str = "ghcr.io/mousewurx/lightsmith-lamplight-worker:lamplight-50b12359";

impl EndpointDraft {
    /// A fresh form: the 141 GB card and Lightsmith's own worker image.
    pub fn new() -> Self { EndpointDraft { card: "141".into(), image: WORKER_IMAGE.into(), ..Default::default() } }
}

#[derive(Default)]
pub struct Serverless {
    /// GET /api/serverless: on, keyFound, endpoints [{ id, name, model, endpointId, cardName, price, inSlot }], caps,
    /// spentText, storageText.
    pub view: Value,
    /// The privacy card the brain asked for before RunPod goes on (the 428's `privacy` list).
    pub privacy: Option<Value>,
    pub draft: EndpointDraft,
    pub adding: bool,
    /// The form makes a new endpoint on RunPod (true) instead of adding one by its ID.
    pub making: bool,
    /// Per endpoint id: its last status (dot and words).
    pub states: std::collections::HashMap<String, (Status, String)>,
    /// The endpoint a wake runs for (one at a time).
    pub waking: Option<String>,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

/// The status words for a state from /api/serverless/status or /wake.
pub fn cloud_state(state: &str) -> Status {
    match state { "ready" => Status::Ok, "loading" | "starting" => Status::Busy, "refused" => Status::Bad, _ => Status::Off }
}

impl Serverless {
    pub fn open() -> Self { let mut p = Serverless { draft: EndpointDraft::new(), ..Default::default() }; p.out.push(get("view", "/api/serverless")); p }

    pub fn turn_on(&mut self, confirmed: bool) {
        self.note = (Status::Busy, "Working.".into());
        let mut r = post("on", "/api/rent/settings", json!({ "enabled": { "runpod-serverless": true } }));
        if confirmed { r.privacy_ok = "rent-serverless".into(); }
        self.out.push(r);
    }

    pub fn turn_off(&mut self) { self.out.push(post("on", "/api/rent/settings", json!({ "enabled": { "runpod-serverless": false } }))); }

    /// Why the draft can't be added yet, if it can't.
    pub fn draft_problem(&self) -> Option<&'static str> {
        let d = &self.draft;
        if self.making {
            if d.name.trim().is_empty() { return Some("Give the endpoint a name."); }
            if d.image.trim().is_empty() { return Some("Type the worker image as published."); }
            if d.model.trim().is_empty() { return Some("Type the model's name (for example its Hugging Face name)."); }
            let hf = d.hf_model.trim();
            if !hf.is_empty() && (hf.matches('/').count() != 1 || hf.contains(char::is_whitespace)) { return Some("Type the Hugging Face model as owner/name, as its page shows it."); }
            let mp = d.model_path.trim();
            if !mp.is_empty() && !mp.starts_with('/') && (hf.is_empty() || mp.contains('/') || !mp.ends_with(".gguf")) { return Some("The model file is its name in the Hugging Face model (such as model-IQ4_XS.gguf), or a full path on the volume."); }
            if d.per_hour.trim().parse::<f64>().map_or(true, |n| n <= 0.0) { return Some("Type RunPod's serverless price an hour for this card, so the cost can be shown."); }
            if !d.storage.trim().is_empty() && d.storage.trim().parse::<f64>().map_or(true, |n| n < 0.0) { return Some("Storage a month must be a number, or left empty."); }
            return None;
        }
        let id_ok = (4..=40).contains(&d.endpoint_id.trim().len()) && d.endpoint_id.trim().bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
        if !id_ok { return Some("Type the endpoint ID as RunPod shows it (lower-case letters and digits)."); }
        if d.model.trim().is_empty() { return Some("Type the model's name (for example its Hugging Face name)."); }
        if d.per_hour.trim().parse::<f64>().map_or(true, |n| n <= 0.0) { return Some("Type RunPod's serverless price an hour for this card, so the cost can be shown."); }
        if !d.storage.trim().is_empty() && d.storage.trim().parse::<f64>().map_or(true, |n| n < 0.0) { return Some("Storage a month must be a number, or left empty."); }
        None
    }

    /// The cost line shown above Create endpoint, before the press.
    pub fn make_cost(&self) -> String {
        match self.draft.per_hour.trim().parse::<f64>() {
            Ok(h) if h > 0.0 => format!("Creating it costs nothing until a worker runs. Then about ${:.2} an hour while it works{}.{}", h, match self.draft.storage.trim().parse::<f64>() { Ok(s) if s > 0.0 => format!(", plus ${:.2} a month for storage", s), _ => String::new() }, if self.draft.hf_model.trim().is_empty() { "" } else { " RunPod fetches the Hugging Face model and keeps it ready; your saved HF_TOKEN, if any, goes to RunPod so it can fetch a private one." }),
            _ => "Type the price an hour to see the cost.".into(),
        }
    }

    pub fn make(&mut self) {
        if let Some(p) = self.draft_problem() { self.note = (Status::Bad, p.into()); return; }
        let d = self.draft.clone();
        let mut body = json!({ "name": d.name.trim(), "image": d.image.trim(), "model": d.model.trim(), "modelPath": d.model_path.trim(), "volume": d.volume.trim(), "card": d.card, "perHour": d.per_hour.trim().parse::<f64>().unwrap_or(0.0) });
        if !d.hf_model.trim().is_empty() { body["hfModel"] = json!(d.hf_model.trim()); }
        if let Ok(n) = d.storage.trim().parse::<f64>() { body["storagePerMonth"] = json!(n); }
        self.note = (Status::Busy, "Making the endpoint on RunPod.".into());
        self.out.push(post("make", "/api/serverless/create", body));
    }

    pub fn add(&mut self) {
        if self.making { return self.make(); }
        if let Some(p) = self.draft_problem() { self.note = (Status::Bad, p.into()); return; }
        let d = self.draft.clone();
        let mut body = json!({ "service": "runpod-serverless", "name": d.name.trim(), "model": d.model.trim(), "endpointId": d.endpoint_id.trim(), "card": d.card, "perHour": d.per_hour.trim().parse::<f64>().unwrap_or(0.0), "use": false });
        if let Ok(n) = d.storage.trim().parse::<f64>() { body["storagePerMonth"] = json!(n); }
        self.note = (Status::Busy, "Adding.".into());
        self.out.push(post("add", "/api/rent/add", body));
    }

    pub fn remove(&mut self, id: &str) { self.out.push(post("remove", "/api/rent/remove", json!({ "id": id }))); }
    pub fn use_in_chat(&mut self, id: &str) { self.out.push(post("slot", "/api/serverless/use", json!({ "id": id }))); }

    pub fn status(&mut self, id: &str) {
        self.states.insert(id.into(), (Status::Busy, "Asking RunPod.".into()));
        self.out.push(post(&format!("status:{id}"), "/api/serverless/status", json!({ "id": id })));
    }

    pub fn wake(&mut self, id: &str) {
        if self.waking.is_some() { return; }
        self.waking = Some(id.into());
        self.states.insert(id.into(), (Status::Busy, "Waking. Billing runs from now; a big model can take several minutes to load.".into()));
        self.out.push(post(&format!("wake:{id}"), "/api/serverless/wake", json!({ "id": id })));
    }

    fn reload(&mut self) { self.out.push(get("view", "/api/serverless")); }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if what == "on" {
            if let Ok((428, b)) = &r {
                if let Some(p) = b.get("privacy").and_then(|p| p.as_array()).and_then(|a| a.first()) { self.privacy = Some(p.clone()); self.note = (Status::Warn, "Read the privacy card below, then confirm.".into()); return; }
            }
        }
        let no = refused(&r);
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        if let Some(id) = what.strip_prefix("status:").or_else(|| what.strip_prefix("wake:")) {
            if what.starts_with("wake:") { self.waking = None; self.reload(); }
            let st = match no {
                Some(e) => (Status::Bad, e),
                None => (cloud_state(body["state"].as_str().unwrap_or("")), body["words"].as_str().or(body["why"].as_str()).unwrap_or("").to_string()),
            };
            self.states.insert(id.into(), st);
            return;
        }
        match (what, no) {
            ("view", Some(e)) => self.note = (Status::Bad, format!("Could not read the endpoints: {}", e)),
            ("view", None) => self.view = body,
            (_, Some(e)) => self.note = (Status::Bad, e),
            ("make", None) => { self.draft = EndpointDraft::new(); self.adding = false; self.note = (Status::Ok, body["words"].as_str().unwrap_or("Made.").to_string()); self.reload(); }
            ("add", None) => { self.draft = EndpointDraft::new(); self.adding = false; self.note = (Status::Ok, "Added.".into()); self.reload(); }
            ("on", None) => { self.privacy = None; self.note = (Status::Off, String::new()); self.reload(); }
            (_, None) => { self.note = (Status::Off, String::new()); self.reload(); }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "serverless", "Serverless cloud GPUs", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "Runs a big open model on a RunPod serverless endpoint with Lamplight as the server. You pay only while a worker is up. The chat leaves this computer for RunPod.");
        say(ui, self.note.0, &self.note.1);
        if self.view.is_null() { if self.note.1.is_empty() { muted(ui, "Reading."); } return; }
        let v = self.view.clone();
        // The service switch, with its privacy card when the brain asks for it.
        let mut on = v["on"] == json!(true);
        row(ui, "Use RunPod serverless", "Off until you turn it on. Turning it on shows where your chats go.", |ui| {
            if switch(ui, &mut on).changed() { if on { self.turn_on(false) } else { self.turn_off() } }
        });
        if let Some(card) = self.privacy.clone() {
            Frame::new().fill(t.surface2).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
                ui.label(strong(&st(&card, "name"), BODY).color(t.text));
                for (k, label) in [("sends", "Sends"), ("to", "To"), ("sees", "Who sees it")] { if !st(&card, k).is_empty() { muted(ui, &format!("{}: {}", label, st(&card, k))); } }
                for a in card["advice"].as_array().into_iter().flatten().filter_map(Value::as_str) { muted(ui, a); }
                ui.horizontal(|ui| {
                    if button(ui, Kind::Primary, None, "Turn on").clicked() { self.turn_on(true); }
                    if button(ui, Kind::Ghost, None, "Cancel").clicked() { self.privacy = None; self.note = (Status::Off, String::new()); }
                });
            });
            ui.add_space(SPACE[2]);
        }
        row(ui, "RunPod key", "Saved as RUNPOD_API_KEY. Never shown or sent anywhere but RunPod.", |ui| {
            let (s, word) = if v["keyFound"] == json!(true) { (Status::Ok, "Found") } else { (Status::Warn, "Missing") };
            // A badge fills the width it is given: keep it to its own size at the right.
            ui.allocate_ui_with_layout(egui::vec2(90.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { badge(ui, s, word); });
        });
        let cap = &v["caps"]["month"];
        let cap_text = match cap.as_f64() { Some(c) if c > 0.0 => format!(" of your ${:.2} limit", c), _ => " (no monthly limit set)".into() };
        row(ui, "This month", "An estimate from the time workers were up. RunPod's bill is the record.", |ui| {
            ui.label(RichText::new(format!("{}{}", st(&v, "spentText"), cap_text)).color(t.text));
        });
        if !st(&v, "storageText").is_empty() { muted(ui, &format!("Plus {}, billed whether or not it runs.", st(&v, "storageText"))); }
        divider(ui);
        let eps = v["endpoints"].as_array().cloned().unwrap_or_default();
        if eps.is_empty() { muted(ui, "No endpoints yet. Make one on RunPod's site (Serverless, New endpoint, load balancing, Lamplight worker), then add it here."); }
        let mut press: Option<(&'static str, String)> = None;
        for e in &eps {
            let id = st(e, "id");
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                ui.label(strong(&st(e, "name"), BODY).color(t.text));
                if e["inSlot"] == json!(true) { badge(ui, Status::Ok, "Used in chat"); }
            });
            muted(ui, &format!("{} on {}, endpoint {}", st(e, "model"), st(e, "cardName"), st(e, "endpointId")));
            muted(ui, &st(e, "price"));
            if let Some((s, words)) = self.states.get(&id) { say(ui, *s, words); }
            ui.horizontal(|ui| {
                let busy = self.waking.is_some();
                if ui.add_enabled_ui(!busy && on, |ui| button(ui, Kind::Secondary, None, "Wake")).inner.clicked() { press = Some(("wake", id.clone())); }
                if ui.add_enabled_ui(on, |ui| button(ui, Kind::Ghost, None, "Status")).inner.clicked() { press = Some(("status", id.clone())); }
                if e["inSlot"] != json!(true) && button(ui, Kind::Ghost, None, "Use in chat").clicked() { press = Some(("slot", id.clone())); }
                if button(ui, Kind::Ghost, None, "Remove").clicked() { press = Some(("remove", id.clone())); }
            });
            divider(ui);
        }
        match press {
            Some(("wake", id)) => self.wake(&id),
            Some(("status", id)) => self.status(&id),
            Some(("slot", id)) => self.use_in_chat(&id),
            Some(("remove", id)) => self.remove(&id),
            _ => {}
        }
        ui.add_space(SPACE[2]);
        if !self.adding {
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(on, |ui| button(ui, Kind::Secondary, None, "Make a new endpoint")).inner.clicked() { self.adding = true; self.making = true; }
                if button(ui, Kind::Ghost, None, "Add one by its ID").clicked() { self.adding = true; self.making = false; }
            });
            return;
        }
        let field = |ui: &mut Ui, label: &str, help: &str, text: &mut String| { row(ui, label, help, |ui| { ui.add(TextEdit::singleline(text).desired_width(220.0)); }); };
        field(ui, "Name", "How it shows in chat, for example Flash-Next.", &mut self.draft.name);
        if self.making {
            field(ui, "Worker image", "Lightsmith's Lamplight worker. Change it only for your own build.", &mut self.draft.image);
            field(ui, "Hugging Face model", "RunPod fetches and keeps it, such as owner/name. Or use a network volume.", &mut self.draft.hf_model);
            field(ui, "Network volume ID", "The RunPod volume holding the model. Optional.", &mut self.draft.volume);
            field(ui, "Model file", "Its name in the Hugging Face model, or its path on the volume. Optional.", &mut self.draft.model_path);
        } else {
            field(ui, "Endpoint ID", "From RunPod's endpoint page.", &mut self.draft.endpoint_id);
        }
        field(ui, "Model", "The model the worker loads.", &mut self.draft.model);
        let mut card = self.draft.card.clone();
        row(ui, "Card", "The card the endpoint runs on.", |ui| {
            ComboBox::from_id_salt("serverless-card").selected_text(match card.as_str() { "24" => "24 GB card", "48" => "48 GB card", "80" => "80 GB card", _ => "141 GB card (H200)" }).show_ui(ui, |ui| {
                for (id, name) in [("24", "24 GB card"), ("48", "48 GB card"), ("80", "80 GB card"), ("141", "141 GB card (H200)")] { ui.selectable_value(&mut card, id.to_string(), name); }
            });
        });
        self.draft.card = card;
        field(ui, "Price an hour (US$)", "RunPod's serverless price for this card, from its pricing page.", &mut self.draft.per_hour);
        field(ui, "Storage a month (US$)", "The network volume or cached model. Leave empty if none.", &mut self.draft.storage);
        if self.making { say(ui, Status::Warn, &self.make_cost()); }
        ui.horizontal(|ui| {
            if button(ui, Kind::Primary, None, if self.making { "Create endpoint" } else { "Add" }).clicked() { self.add(); }
            if button(ui, Kind::Ghost, None, "Cancel").clicked() { self.adding = false; }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_save_checks_the_passcode_then_sends_the_parts() {
        let mut b = Backup::open();
        assert_eq!(b.out.remove(0), get("view", "/api/backup"));
        b.answer("view", Ok((200, json!({ "parts": [{ "id": "chats", "label": "Chats" }, { "id": "notes", "label": "Notes" }], "minPasscode": 8, "settings": { "folder": "/backups" } }))));
        assert_eq!(b.parts, vec!["chats", "notes"]);
        assert_eq!(b.folder, "/backups");
        b.keys = true;
        b.pass = "short".into();
        b.save();
        assert!(b.out.is_empty() && b.save_note.1.contains("at least 8"));
        b.pass = "long enough".into();
        b.pass2 = "long enougH".into();
        b.save();
        assert!(b.out.is_empty() && b.save_note.1.contains("different"));
        b.pass2 = "long enough".into();
        b.save();
        assert_eq!(b.out.remove(0).body, json!({ "parts": ["chats", "notes"], "keys": true, "passcode": "long enough" }));
        b.answer("save", Ok((200, json!({ "file": "/x/backup 2026.zip", "files": 12, "keys": 3 }))));
        assert_eq!(b.save_note.1, "Saved backup 2026.zip (12 files, 3 keys locked).");
        assert!(b.pass.is_empty());
    }

    #[test]
    fn backup_restore_picks_then_restores_the_chosen_parts() {
        let mut b = Backup::open();
        b.out.clear();
        b.answer("view", Ok((200, json!({ "parts": [] }))));
        b.answer("pick", Ok((200, json!({ "ok": false, "cancelled": true }))));
        assert!(b.pick.is_none() && b.restore_note.1.is_empty(), "cancelling the picker isn't an error");
        b.answer("pick", Ok((200, json!({ "file": "/x/b.zip", "parts": ["chats", "notes"], "counts": { "chats": 4, "notes": 1 }, "keys": true }))));
        b.rparts.retain(|p| p == "chats");
        b.rkeys = true;
        b.restore();
        assert!(b.out.is_empty() && b.restore_note.1.contains("passcode"));
        b.rpass = "secret pass".into();
        b.restore();
        assert_eq!(b.out.last().unwrap().body, json!({ "file": "/x/b.zip", "parts": ["chats"], "keys": true, "passcode": "secret pass" }));
        b.answer("restore", Ok((200, json!({ "files": 4, "keys": { "restored": ["HF_TOKEN"], "kept": [], "failed": [] } }))));
        assert!(b.pick.is_none() && b.view["waiting"] == json!(true));
        assert_eq!(b.restore_note.1, "4 files are ready and go in at the next start. Keys put back: HF_TOKEN.");
        b.answer("restore", Ok((400, json!({ "error": "Wrong passcode" }))));
        assert_eq!(b.restore_note, (Status::Bad, "Not restored: Wrong passcode".into()));
    }

    #[test]
    fn health_fixes_post_or_open_a_page() {
        let mut h = Health::open();
        h.out.clear();
        h.answer("view", Ok((200, json!({ "checks": [{ "label": "Disk", "level": "warn", "says": "Low", "fix": { "id": "tidy", "label": "Tidy up" } }] }))));
        h.fix("tidy");
        assert_eq!(h.out.remove(0), post("fix", "/api/health", json!({ "fix": "tidy" })));
        h.fix("go:lab");
        assert!(h.out.is_empty() && h.go_to.as_deref() == Some("lab"));
        h.answer("fix", Ok((500, json!({ "error": "busy" }))));
        assert_eq!(h.note, (Status::Bad, "That did not work: busy".into()));
        assert_eq!(h.view["checks"][0]["label"], json!("Disk"), "a refused fix keeps the checks");
    }

    #[test]
    fn phone_access_makes_a_passcode_once_and_asks_twice_before_replacing_it() {
        let mut p = Phone::open();
        p.out.clear();
        p.answer("view", Ok((200, json!({ "enabled": false, "passcodeSet": false, "hosts": [], "found": ["100.64.0.5"], "port": 8080 }))));
        assert_eq!(p.addresses(), vec!["100.64.0.5"]);
        p.turn(true);
        assert_eq!(p.out.remove(0).body, json!({ "enabled": true, "newPasscode": true }));
        p.answer("change", Ok((200, json!({ "enabled": true, "passcodeSet": true, "passcode": "483920" }))));
        assert_eq!(p.passcode, "483920");
        assert!(p.view.get("passcode").is_none(), "the passcode is only held to show once");
        p.new_passcode();
        assert!(p.out.is_empty() && p.confirm_new);
        p.new_passcode();
        assert_eq!(p.out.remove(0).body, json!({ "newPasscode": true }));
        p.turn(false);
        assert_eq!(p.out.remove(0).body, json!({ "enabled": false }));
    }

    #[test]
    fn times_read_as_how_long_ago() {
        assert_eq!(ms_of(&json!("2025-12-06T14:05:00.000Z")), Some(1765029900000.0));
        let now = 1765029900000.0;
        assert_eq!(ago(&json!(now - 30_000.0), now), "just now");
        assert_eq!(ago(&json!(now - 60_000.0), now), "1 minute ago");
        assert_eq!(ago(&json!("2025-12-06T11:05:00Z"), now), "3 hours ago");
        assert_eq!(ago(&json!(now - 30.0 * 3600e3), now), "yesterday");
        assert_eq!(ago(&json!(now - 5.0 * 86400e3), now), "5 days ago");
        assert_eq!(ago(&json!(0), now), "");
    }
    #[test]
    fn serverless_adds_only_a_complete_endpoint() {
        let mut p = Serverless::open();
        assert_eq!(p.out.remove(0).route, "/api/serverless");
        assert_eq!(p.draft.image, WORKER_IMAGE);
        p.draft = EndpointDraft { name: "Flash-Next".into(), endpoint_id: "Bad.ID".into(), model: "m".into(), card: "141".into(), per_hour: "6.99".into(), storage: "".into(), ..Default::default() };
        p.add();
        assert!(p.out.is_empty());
        assert_eq!(p.note.0, Status::Bad);
        p.draft.endpoint_id = "abc123xyz".into();
        p.draft.per_hour = "".into();
        p.add();
        assert!(p.out.is_empty(), "no price, no add: the cost must be known");
        p.draft.per_hour = "6.99".into();
        p.draft.storage = "7.77".into();
        p.add();
        let r = p.out.remove(0);
        assert_eq!((r.method, r.route.as_str()), ("POST", "/api/rent/add"));
        assert_eq!(r.body, json!({ "service": "runpod-serverless", "name": "Flash-Next", "model": "m", "endpointId": "abc123xyz", "card": "141", "perHour": 6.99, "storagePerMonth": 7.77, "use": false }));
    }

    #[test]
    fn serverless_turns_on_only_through_its_privacy_card() {
        let mut p = Serverless::open();
        p.out.clear();
        p.turn_on(false);
        let r = p.out.remove(0);
        assert_eq!(r.privacy_ok, "");
        p.answer("on", Ok((428, json!({ "ok": false, "privacy": [{ "id": "rent-serverless", "name": "Rented brains (RunPod serverless)" }] }))));
        assert!(p.privacy.is_some());
        p.turn_on(true);
        let r = p.out.remove(0);
        assert_eq!(r.privacy_ok, "rent-serverless");
        assert_eq!(r.body, json!({ "enabled": { "runpod-serverless": true } }));
        p.answer("on", Ok((200, json!({}))));
        assert!(p.privacy.is_none());
        assert_eq!(p.out.remove(0).route, "/api/serverless");
    }

    #[test]
    fn serverless_wakes_one_at_a_time_and_shows_the_answer() {
        let mut p = Serverless::open();
        p.out.clear();
        p.wake("abcd1234");
        p.wake("efgh5678");
        assert_eq!(p.out.len(), 1);
        assert_eq!(p.out[0].what, "wake:abcd1234");
        p.out.clear();
        p.answer("wake:abcd1234", Ok((200, json!({ "ok": false, "state": "asleep", "why": "No worker started in time." }))));
        assert_eq!(p.waking, None);
        assert_eq!(p.states["abcd1234"], (Status::Bad, "No worker started in time.".into()));
        p.answer("status:abcd1234", Ok((200, json!({ "ok": true, "state": "ready", "words": "Ready: a worker is up and billing." }))));
        assert_eq!(p.states["abcd1234"].0, Status::Ok);
    }
    #[test]
    fn serverless_makes_an_endpoint_only_on_the_press_with_the_cost_shown() {
        let mut p = Serverless::open();
        p.out.clear();
        p.making = true;
        p.draft = EndpointDraft { name: "Flash-Next".into(), image: "ghcr.io/o/w:1".into(), model: "m".into(), card: "141".into(), per_hour: "6.99".into(), storage: "7.77".into(), volume: "vol_1".into(), model_path: "/runpod-volume/m.gguf".into(), ..Default::default() };
        assert_eq!(p.make_cost(), "Creating it costs nothing until a worker runs. Then about $6.99 an hour while it works, plus $7.77 a month for storage.");
        assert!(p.out.is_empty(), "nothing is asked before the press");
        p.add();
        let r = p.out.remove(0);
        assert_eq!(r.route, "/api/serverless/create");
        assert_eq!(r.body, json!({ "name": "Flash-Next", "image": "ghcr.io/o/w:1", "model": "m", "modelPath": "/runpod-volume/m.gguf", "volume": "vol_1", "card": "141", "perHour": 6.99, "storagePerMonth": 7.77 }));
        p.draft.image.clear();
        p.add();
        assert!(p.out.is_empty());
    }
    #[test]
    fn serverless_makes_an_endpoint_with_a_hugging_face_model() {
        let mut p = Serverless::open();
        p.out.clear();
        p.making = true;
        p.draft = EndpointDraft { name: "Qwen4".into(), image: WORKER_IMAGE.into(), model: "Qwen4-35B-A3B".into(), card: "48".into(), per_hour: "1.9".into(), hf_model: "MouseWurX/Qwen4-35B-A3B-GGUF".into(), model_path: "q-IQ4_XS.gguf".into(), ..Default::default() };
        assert!(p.make_cost().contains("HF_TOKEN"), "the cost line says the key goes to RunPod");
        p.add();
        let r = p.out.remove(0);
        assert_eq!(r.body["hfModel"], "MouseWurX/Qwen4-35B-A3B-GGUF");
        assert_eq!(r.body["modelPath"], "q-IQ4_XS.gguf");
        p.draft.hf_model.clear();
        assert!(p.draft_problem().is_some(), "a bare file name needs a Hugging Face model");
    }
}

// ------------------------------------------------------------------------------------------------ Rented GPUs

/// A rental being added: the fields the person types.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct RentalDraft { pub service: String, pub pick: String, pub name: String, pub model: String, pub card: String, pub cards: u64, pub cards_ok: bool, pub address: String, pub key_env: String }

impl RentalDraft {
    pub fn new() -> Self { RentalDraft { service: "openrouter".into(), card: "48".into(), cards: 1, ..Default::default() } }
}

/// A model from the catalogue that can be rented: for a machine, where it lives and the card it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct RentPick { pub key: String, pub name: String, pub model: String, pub hf: String, pub card: String, pub cards: u64, pub answer_only: bool }

/// The catalogue's models too big for one card here (bigBrains), and those with a file a rented machine can fetch.
pub fn rent_picks(models: &Value) -> Vec<RentPick> {
    let big = models["bigBrains"].as_array().into_iter().flatten().map(|b| {
        let only = b.pointer("/rent/answerOnly") == Some(&json!(true));
        RentPick { key: format!("big:{}", st(b, "id")), name: st(b, "name"), model: if only { String::new() } else { st(b, "hf") }, hf: st(b, "hf"), card: b.pointer("/rent/card").and_then(Value::as_f64).map_or("141".into(), |n| n.to_string()), cards: b.pointer("/rent/cards").and_then(Value::as_u64).unwrap_or(1), answer_only: only }
    });
    let files = models["models"].as_array().into_iter().flatten().filter(|m| !st(m, "rentAs").is_empty() && m["maxCardGB"].as_f64().unwrap_or(0.0) == 0.0).map(|m| {
        let file = st(m, "rentAs");
        let need = m["vramGB"].as_f64().unwrap_or(0.0) + 4.0;
        let card = [24.0, 48.0, 80.0, 141.0].into_iter().find(|c| *c >= need).unwrap_or(141.0);
        RentPick { key: format!("cat:{}", st(m, "id")), name: st(m, "name"), hf: file.split('/').take(2).collect::<Vec<_>>().join("/"), model: file, card: card.to_string(), cards: 1, answer_only: false }
    });
    big.chain(files).collect()
}

/// Settings, Rented GPUs: services on or off, their keys, the limits, the rentals and the machines running now.
/// RunPod serverless has its own panel (Serverless cloud GPUs).
#[derive(Default)]
pub struct Rented {
    /// GET /api/rent: caps, current, spentText, services, rentals, running, leftover, cards, cardCounts, recent.
    pub view: Value,
    pub picks: Vec<RentPick>,
    /// The privacy card the app asks for before a service goes on, and the service it is for.
    pub privacy: Option<(String, Value)>,
    /// The key being typed: (its name, the key). Cleared as soon as it is sent.
    pub key: Option<(String, String)>,
    /// The limits as typed: a month, one job, the longest run in minutes.
    pub caps: [String; 3],
    pub draft: RentalDraft,
    pub adding: bool,
    pub busy: bool,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

const CAPS: [(&str, &str, &str); 3] = [("month", "Most to spend in a month (US$)", "Running machines count too. 0 means nothing can be hired."), ("job", "Most one job may cost (US$)", "A job that reaches it stops there and goes on here. 0 means nothing can be hired."), ("minutes", "Longest a machine may run (minutes)", "The machine is stopped then, whatever it is doing.")];

/// What a service is, in the app's words.
fn service_about(id: &str) -> &'static str {
    match id {
        "openrouter" => "Pay per answer. Hundreds of open models with one key.",
        "together" => "Pay per answer. Hosts the large open models.",
        "lambda" => "Pay per answer, with the same key as Lambda machines.",
        "runpod" => "A whole graphics card by the minute, started for the job and removed after it.",
        "vast" => "Other people's cards by the minute, often the cheapest. The chat travels to the machine over an unencrypted connection.",
        "lambda-machine" => "A whole graphics card by the minute. Needs an SSH key on your Lambda account. The chat travels to the machine over an unencrypted connection. Lambda bills until the machine is removed, and only this app removes it, so keep the app open while one runs.",
        "gemini" => "Pay per answer, from Google with your own Gemini key.",
        "other" => "Any service or server with an OpenAI-style API, at the address you type. With an http address the chat is not encrypted on the way.",
        _ => "",
    }
}

/// Why a rental can't be hired yet, if it can't.
fn not_ready(r: &Value, service: &Value) -> Option<String> {
    let name = st(service, "name");
    if service["enabled"] != json!(true) { return Some(format!("{name} is off. Turn it on above.")); }
    let key = st(r, "keyEnvName");
    // A server of your own may need no key.
    if key.is_empty() || r["ready"]["ok"] != json!(false) { return None; }
    Some(format!("No {key} key yet. Add it above."))
}

/// The brain's words for these calls, as the app says them (the route's own texts are Bob's, kept for its recordings).
fn plain(t: &str) -> String {
    t.replace("Switch on Let Bob hire from ", "Turn on ").replace("Pick the brain from \"Pick a brain from Bob's list\"", "Choose it in Model from the catalogue").replace("press Check the price", "choose Check the price").replace("this replicant matrix itself", "this computer").replace("Rented brains", "Rented GPUs")
}

impl Rented {
    pub fn open() -> Self {
        let mut p = Rented { draft: RentalDraft::new(), ..Default::default() };
        p.out.push(get("view", "/api/rent"));
        p.out.push(get("models", "/api/models"));
        // Asks each machine service that is on for machines left running.
        p.out.push(post("check", "/api/rent/check", json!({})));
        p
    }

    fn send(&mut self, what: &str, route: &str, body: Value, busy: &str) {
        self.busy = true;
        self.note = (Status::Busy, busy.into());
        self.out.push(post(what, route, body));
    }

    fn service(&self, id: &str) -> Value { self.view["services"].as_array().into_iter().flatten().find(|s| s["id"] == id).cloned().unwrap_or(Value::Null) }

    pub fn turn(&mut self, id: &str, on: bool) {
        self.send(&format!("on:{id}"), "/api/rent/settings", json!({ "enabled": { id: on } }), "Working.");
    }

    /// The privacy card was read: the service goes on.
    pub fn confirm(&mut self) {
        let Some((id, card)) = self.privacy.take() else { return };
        self.send(&format!("on:{id}"), "/api/rent/settings", json!({ "enabled": { &id: true }, "warned": { &id: true } }), "Working.");
        if let Some(r) = self.out.last_mut() { r.privacy_ok = st(&card, "id"); }
    }

    pub fn save_key(&mut self) {
        let Some((name, value)) = self.key.take() else { return };
        if value.trim().is_empty() { self.note = (Status::Bad, "Paste the key first.".into()); self.key = Some((name, value)); return; }
        self.send("key", "/api/secrets", json!({ "addKey": { "name": name, "value": value.trim() } }), "Saving the key.");
    }

    pub fn save_caps(&mut self) {
        let mut caps = json!({});
        for (i, (k, label, _)) in CAPS.iter().enumerate() {
            match self.caps[i].trim().trim_start_matches('$').parse::<f64>() {
                Ok(n) if n >= 0.0 && n.is_finite() => caps[*k] = json!(n),
                _ => { self.note = (Status::Bad, format!("{label} must be a number, 0 or more.")); return; }
            }
        }
        self.send("caps", "/api/rent/settings", json!({ "caps": caps }), "Saving the limits.");
    }

    /// A catalogue model picked for the service chosen: fills in its name, file and card. What to know about it.
    pub fn picked(&mut self) -> String {
        let Some(p) = self.picks.iter().find(|p| p.key == self.draft.pick).cloned() else { return String::new() };
        let s = self.service(&self.draft.service);
        self.draft.name = p.name.clone();
        self.draft.model.clear();
        if s["kind"] != "machine" { return format!("Press Find to look for {} in {}'s model list.", p.name, st(&s, "name")); }
        if p.answer_only { return format!("{} is too large for one machine. Choose a pay-per-answer service.", p.name); }
        self.draft.model = p.model;
        self.draft.card = p.card.clone();
        if p.cards > 1 { format!("{} needs {} of the {} GB cards. Set Cards on the machine to {} to see what that costs.", p.name, p.cards, p.card, p.cards) } else { String::new() }
    }

    pub fn find(&mut self) {
        let hf = self.picks.iter().find(|p| p.key == self.draft.pick).map(|p| p.hf.clone()).unwrap_or_default();
        let d = self.draft.clone();
        if d.name.trim().is_empty() && hf.is_empty() { self.note = (Status::Bad, "Choose a model or type its name first.".into()); return; }
        self.send("find", "/api/rent/find", json!({ "service": d.service, "hf": hf, "name": d.name.trim(), "address": d.address.trim(), "keyEnv": d.key_env.trim() }), "Looking.");
    }

    /// What the machine in the draft costs an hour, when it has more than one card: said before it can be added.
    pub fn cards_warning(&self) -> Option<String> {
        if self.service(&self.draft.service)["kind"] != "machine" || self.draft.cards < 2 { return None; }
        let one = self.view["cards"].as_array()?.iter().find(|c| c["id"] == self.draft.card.as_str())?["perHour"].as_f64()?;
        let hour = one * self.draft.cards as f64;
        Some(format!("{} cards cost about ${:.2} an hour, about ${:.0} a day, billed whether or not the model is busy.", self.draft.cards, hour, hour * 24.0))
    }

    pub fn add(&mut self) {
        let d = self.draft.clone();
        let machine = self.service(&d.service)["kind"] == "machine";
        let bad = if d.model.trim().is_empty() { Some("Type the model's name as the service lists it.") }
            else if d.service == "other" && !d.address.trim().starts_with("http") { Some("Type the server's address, starting with https:// or http://.") }
            else if machine && d.cards > 1 && !d.cards_ok { Some("Confirm the cost of several cards first.") } else { None };
        if let Some(b) = bad { self.note = (Status::Bad, b.into()); return; }
        let mut body = json!({ "service": d.service, "model": d.model.trim(), "name": d.name.trim() });
        if machine { body["card"] = json!(d.card); body["cards"] = json!(d.cards); }
        if d.service == "other" { body["address"] = json!(d.address.trim()); body["keyEnv"] = json!(d.key_env.trim()); }
        self.send("add", "/api/rent/add", body, "Adding.");
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if what == "models" { if let Ok((200, b)) = &r { self.picks = rent_picks(b); } return; }
        let first = self.view.is_null();
        if what != "view" && what != "check" { self.busy = false; }
        if let (Some(id), Ok((428, b))) = (what.strip_prefix("on:"), &r) {
            if let Some(p) = b["privacy"].as_array().and_then(|a| a.first()) { self.privacy = Some((id.into(), p.clone())); self.note = (Status::Warn, "Read the privacy card, then confirm.".into()); return; }
        }
        // A machine that couldn't be stopped still sends the list.
        let list = matches!(&r, Ok((_, b)) if b["services"].is_array());
        let no = refused(&r);
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        if list { self.view = body.clone(); }
        if first && list || what == "caps" && no.is_none() { for (i, (k, _, _)) in CAPS.iter().enumerate() { self.caps[i] = st(&self.view["caps"], k); } }
        self.note = match (what, no) {
            ("view" | "check", None) => return,
            ("stopone", Some(_)) if list => (Status::Bad, "It couldn't be stopped. Stop it on the service's website so it doesn't keep billing.".into()),
            ("view", Some(e)) => (Status::Bad, format!("Could not read the rentals: {e}")),
            (_, Some(e)) => (Status::Bad, plain(&e)),
            ("key", None) => { self.out.push(get("view", "/api/rent")); (Status::Ok, "Key saved in the locked store.".into()) }
            ("caps", None) => (Status::Ok, "Limits saved.".into()),
            ("price", None) => (Status::Ok, "Price read.".into()),
            ("find", None) if st(&body, "model").is_empty() => (Status::Warn, plain(&st(&body, "why"))),
            ("find", None) => { self.draft.model = st(&body, "model"); (Status::Ok, format!("Found: {}", self.draft.model)) }
            ("add", None) => { self.adding = false; self.draft = RentalDraft::new(); (Status::Ok, format!("Added. {}", plain(&st(&body, "priceNote"))).trim().to_string()) }
            ("stop", None) if body["failed"].as_i64().unwrap_or(0) > 0 => (Status::Bad, "Not every machine could be stopped. The ones still running are listed below.".into()),
            ("stop" | "stopone", None) => (Status::Ok, "Stopped.".into()),
            (_, None) => (Status::Off, String::new()),
        };
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "rented", "Rented GPUs", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "Runs a large job on a model or a graphics card you rent by the answer or by the minute. The chat goes to that service. A card with the cost asks you before anything is hired, and the limits below stop it.");
        say(ui, self.note.0, &self.note.1);
        if self.view.is_null() { if self.note.1.is_empty() { muted(ui, "Reading."); } return; }
        let v = self.view.clone();
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let idle = !self.busy;

        let (running, left) = (list("running"), list("leftover"));
        if !running.is_empty() || !left.is_empty() {
            heading(ui, "Running now");
            for m in &running {
                let name = list("rentals").iter().find(|r| r["id"] == m["rental"]).map(|r| st(r, "name")).unwrap_or_default();
                say(ui, Status::Warn, &format!("{name}: {} minutes, about {} so far.{}", m["minutes"], st(m, "usd"), if m["starting"] == json!(true) { " Starting." } else { "" }));
            }
            for m in &left {
                ui.horizontal(|ui| {
                    say(ui, Status::Bad, &format!("Left running: {} {}{}", st(m, "serviceName"), st(m, "id"), m["perHour"].as_f64().filter(|p| *p > 0.0).map(|p| format!(", about ${p:.2} an hour")).unwrap_or_default()));
                    if ui.add_enabled_ui(idle, |ui| button(ui, Kind::Danger, None, "Stop")).inner.clicked() { self.send("stopone", "/api/rent/stop-leftover", json!({ "id": m["id"] }), "Stopping."); }
                });
            }
            if ui.add_enabled_ui(idle, |ui| button(ui, Kind::Danger, None, "Stop everything")).inner.clicked() { self.send("stop", "/api/rent/stop", json!({}), "Stopping."); }
            divider(ui);
        }

        heading(ui, "Limits");
        for (i, (_, label, help)) in CAPS.iter().enumerate() { row(ui, label, help, |ui| { ui.add(TextEdit::singleline(&mut self.caps[i]).desired_width(90.0)); }); }
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(idle, |ui| button(ui, Kind::Secondary, None, "Save limits")).inner.clicked() { self.save_caps(); }
            muted(ui, &format!("Spent this month: about {} (an estimate; the service's bill is the record).", st(&v, "spentText")));
        });
        divider(ui);

        heading(ui, "Services");
        for s in list("services").iter().filter(|s| s["id"] != "runpod-serverless") {
            let id = st(s, "id");
            let mut on = s["enabled"] == json!(true);
            row(ui, &st(s, "name"), service_about(&id), |ui| {
                if switch(ui, &mut on).changed() { self.turn(&id, on); }
                let env = st(s, "keyEnv");
                if !env.is_empty() {
                    if button(ui, Kind::Ghost, None, if s["keyFound"] == json!(true) { "Change key" } else { "Add key" }).clicked() { self.key = Some((env, String::new())); }
                    say(ui, if s["keyFound"] == json!(true) { Status::Ok } else { Status::Off }, if s["keyFound"] == json!(true) { "Key found" } else { "No key" });
                }
            });
            if self.key.as_ref().is_some_and(|k| k.0 == st(s, "keyEnv")) && list("services").iter().find(|x| x["keyEnv"] == s["keyEnv"]).is_some_and(|x| x["id"] == s["id"] || x["id"] == "runpod-serverless") {
                self.key_box(ui, &format!("Get one at {}.", st(s, "keyPage")));
            }
            if let Some((_, card)) = self.privacy.clone().filter(|p| p.0 == id) {
                match privacy_box(ui, &card) {
                    Some(true) => self.confirm(),
                    Some(false) => { self.privacy = None; self.note = (Status::Off, String::new()); }
                    None => {}
                }
            }
        }
        divider(ui);

        heading(ui, "Your rentals");
        let rentals: Vec<Value> = list("rentals").into_iter().filter(|r| r["service"] != "runpod-serverless").collect();
        if rentals.is_empty() { muted(ui, "None yet. Add one, and it appears in chat as \"Rented GPU\" under the message box."); }
        for r in &rentals {
            let id = json!({ "id": r["id"] });
            let used = r["id"] == v["current"];
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                ui.label(strong(&st(r, "name"), BODY).color(t.text));
                if used { badge(ui, Status::Ok, "Used in chat"); }
            });
            muted(ui, &format!("{} on {}{}. Costs {}.", st(r, "model"), st(r, "serviceName"), if st(r, "cardsText").is_empty() { String::new() } else { format!(", {}", st(r, "cardsText")) }, st(r, "price")));
            if let Some(why) = not_ready(r, &self.service(&st(r, "service"))) { say(ui, Status::Warn, &why); }
            // Another service's key goes under the name you gave it.
            let own = st(r, "keyEnv");
            if r["service"] == "other" && !own.is_empty() {
                if self.key.as_ref().is_some_and(|k| k.0 == own) { self.key_box(ui, ""); }
                else if button(ui, Kind::Ghost, None, "Add its key").clicked() { self.key = Some((own, String::new())); }
            }
            ui.horizontal(|ui| {
                if button(ui, Kind::Ghost, None, if used { "Take out of chat" } else { "Use in chat" }).clicked() { self.send("slot", "/api/rent/settings", json!({ "current": if used { json!("") } else { r["id"].clone() } }), "Working."); }
                if r["kind"] == "answer" && button(ui, Kind::Ghost, None, "Check the price").clicked() { self.send("price", "/api/rent/price", id.clone(), "Reading the price."); }
                if button(ui, Kind::Ghost, None, "Remove").clicked() { self.send("remove", "/api/rent/remove", id, "Removing."); }
            });
        }
        ui.add_space(SPACE[2]);
        if self.adding { self.form(ui); } else if button(ui, Kind::Secondary, None, "Add a rental").clicked() { self.adding = true; }
        let recent = list("recent");
        if !recent.is_empty() {
            divider(ui);
            egui::CollapsingHeader::new(RichText::new("Recent costs").size(SMALL)).show(ui, |ui| {
                for x in &recent { muted(ui, &format!("{} {}: {}{}", st(x, "at").get(..10).unwrap_or(""), st(x, "name"), st(x, "usd"), x["minutes"].as_f64().map(|m| format!(", {m} minutes")).unwrap_or_default())); }
            });
        }
    }

    /// Where a key is pasted; `get` says where one comes from.
    fn key_box(&mut self, ui: &mut Ui, get: &str) {
        let (mut save, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            if let Some(k) = self.key.as_mut() { ui.add(TextEdit::singleline(&mut k.1).password(true).hint_text(format!("Paste {}", k.0)).desired_width(280.0)); }
            save = button(ui, Kind::Primary, None, "Save key").clicked();
            cancel = button(ui, Kind::Ghost, None, "Cancel").clicked();
        });
        muted(ui, format!("Kept in the locked store on this computer and sent only to this service. {get}").trim_end());
        if save { self.save_key(); }
        if cancel { self.key = None; }
    }

    fn form(&mut self, ui: &mut Ui) {
        let field = |ui: &mut Ui, label: &str, help: &str, text: &mut String| row(ui, label, help, |ui| { ui.add(TextEdit::singleline(text).desired_width(240.0)); });
        let before = (self.draft.service.clone(), self.draft.pick.clone());
        let services: Vec<Value> = self.view["services"].as_array().into_iter().flatten().filter(|s| s["id"] != "runpod-serverless").cloned().collect();
        row(ui, "Service", "", |ui| {
            ComboBox::from_id_salt("rent-service").width(240.0).selected_text(st(&self.service(&self.draft.service), "name")).show_ui(ui, |ui| for s in &services { ui.selectable_value(&mut self.draft.service, st(s, "id"), st(s, "name")); });
        });
        row(ui, "Model from the catalogue", "Fills in the fields below. Optional.", |ui| {
            let now = self.picks.iter().find(|p| p.key == self.draft.pick).map_or("None".to_string(), |p| p.name.clone());
            ComboBox::from_id_salt("rent-pick").width(240.0).selected_text(now).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.draft.pick, String::new(), "None");
                for p in &self.picks { ui.selectable_value(&mut self.draft.pick, p.key.clone(), &p.name); }
            });
        });
        if before != (self.draft.service.clone(), self.draft.pick.clone()) { let n = self.picked(); self.note = (Status::Off, n); }
        let machine = self.service(&self.draft.service)["kind"] == "machine";
        field(ui, "Name", "How it shows in chat.", &mut self.draft.name);
        if self.draft.service == "other" {
            field(ui, "Address", "Such as https://host/v1. An http address works for a server on your own network.", &mut self.draft.address);
            field(ui, "Key name", "The name its key is saved under, such as MY_SERVER_API_KEY. Leave empty if it needs none.", &mut self.draft.key_env);
        }
        field(ui, "Model", if machine { "Its Hugging Face name, owner/repo, or a file in it: owner/repo/model.gguf." } else { "Exactly as the service lists it." }, &mut self.draft.model);
        if machine {
            let was = (self.draft.card.clone(), self.draft.cards);
            row(ui, "Card", "", |ui| {
                let cards = self.view["cards"].as_array().cloned().unwrap_or_default();
                let label = |c: &Value| format!("{}, about ${:.2} an hour", st(c, "name"), c["perHour"].as_f64().unwrap_or(0.0));
                ComboBox::from_id_salt("rent-card").width(240.0).selected_text(cards.iter().find(|c| c["id"] == self.draft.card.as_str()).map(label).unwrap_or_default()).show_ui(ui, |ui| for c in &cards { ui.selectable_value(&mut self.draft.card, st(c, "id"), label(c)); });
            });
            row(ui, "Cards on the machine", "More than one only for a model too large for one card.", |ui| {
                ComboBox::from_id_salt("rent-cards").width(80.0).selected_text(self.draft.cards.to_string()).show_ui(ui, |ui| for n in [1, 2, 4, 8] { ui.selectable_value(&mut self.draft.cards, n, n.to_string()); });
            });
            if was != (self.draft.card.clone(), self.draft.cards) { self.draft.cards_ok = false; }
            if let Some(w) = self.cards_warning() { say(ui, Status::Warn, &w); ui.checkbox(&mut self.draft.cards_ok, "I want a machine with several cards"); }
        }
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Primary, None, "Add")).inner.clicked() { self.add(); }
            if !machine && ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Secondary, None, "Find")).inner.on_hover_text("Looks for this model in the service's own list").clicked() { self.find(); }
            if button(ui, Kind::Ghost, None, "Cancel").clicked() { self.adding = false; }
        });
    }
}

#[cfg(test)]
mod rented_tests {
    use super::*;

    fn view() -> Value {
        json!({ "caps": { "month": 0, "job": 5, "minutes": 60 }, "current": "", "spentText": "$0.00", "rentals": [], "running": [], "leftover": [], "recent": [], "cardCounts": [1, 2, 4, 8],
            "cards": [{ "id": "48", "name": "48 GB card", "perHour": 1.2 }],
            "services": [{ "id": "openrouter", "name": "OpenRouter", "kind": "answer", "keyEnv": "OPENROUTER_API_KEY" }, { "id": "runpod", "name": "RunPod", "kind": "machine", "keyEnv": "RUNPOD_API_KEY" }, { "id": "other", "name": "Another service", "kind": "answer", "keyEnv": "" }] })
    }
    fn open() -> Rented {
        let mut p = Rented::open();
        assert_eq!(p.out.iter().map(|r| r.route.as_str()).collect::<Vec<_>>(), ["/api/rent", "/api/models", "/api/rent/check"]);
        p.out.clear();
        p.answer("view", Ok((200, view())));
        p
    }

    #[test]
    fn a_service_goes_on_only_through_its_privacy_card() {
        let mut p = open();
        p.turn("runpod", true);
        assert_eq!(p.out.remove(0).privacy_ok, "");
        p.answer("on:runpod", Ok((428, json!({ "privacy": [{ "id": "rent-machine", "name": "Rented machines" }] }))));
        assert!(p.privacy.is_some() && p.out.is_empty());
        p.confirm();
        let r = p.out.remove(0);
        assert_eq!((r.privacy_ok.as_str(), r.body), ("rent-machine", json!({ "enabled": { "runpod": true }, "warned": { "runpod": true } })));
    }

    #[test]
    fn the_key_is_sent_once_and_not_kept() {
        let mut p = open();
        p.key = Some(("RUNPOD_API_KEY".into(), " made-up ".into()));
        p.save_key();
        assert!(p.key.is_none());
        let r = p.out.remove(0);
        assert_eq!((r.route.as_str(), r.body), ("/api/secrets", json!({ "addKey": { "name": "RUNPOD_API_KEY", "value": "made-up" } })));
        p.answer("key", Ok((200, json!({ "ok": true }))));
        assert_eq!(p.out.remove(0).route, "/api/rent");
        assert!(p.view["services"].is_array(), "the locked store's answer isn't taken for the rentals");
    }

    #[test]
    fn limits_must_be_numbers() {
        let mut p = open();
        assert_eq!(p.caps, ["0", "5", "60"]);
        p.caps[0] = "lots".into();
        p.save_caps();
        assert!(p.out.is_empty());
        p.caps[0] = "$20".into();
        p.save_caps();
        assert_eq!(p.out.remove(0).body, json!({ "caps": { "month": 20.0, "job": 5.0, "minutes": 60.0 } }));
    }

    #[test]
    fn several_cards_are_added_only_after_their_cost_is_confirmed() {
        let mut p = open();
        p.picks = rent_picks(&json!({ "bigBrains": [{ "id": "b", "name": "Big", "hf": "o/big", "rent": { "card": 48, "cards": 2 } }, { "id": "h", "name": "Huge", "hf": "o/huge", "rent": { "answerOnly": true } }], "models": [{ "id": "m", "name": "Mid", "rentAs": "o/mid/mid-Q4.gguf", "vramGB": 22 }] }));
        assert_eq!((p.picks[2].card.as_str(), p.picks[2].hf.as_str()), ("48", "o/mid"));
        p.draft.service = "runpod".into();
        p.draft.pick = "big:b".into();
        assert!(p.picked().contains("needs 2 of the 48 GB cards"));
        p.draft.cards = 2;
        assert_eq!(p.cards_warning().unwrap(), "2 cards cost about $2.40 an hour, about $58 a day, billed whether or not the model is busy.");
        p.add();
        assert!(p.out.is_empty());
        p.draft.cards_ok = true;
        p.add();
        assert_eq!(p.out.remove(0).body, json!({ "service": "runpod", "model": "o/big", "name": "Big", "card": "48", "cards": 2 }));
        p.draft.pick = "big:h".into();
        assert!(p.picked().contains("pay-per-answer"));
        assert!(p.draft.model.is_empty());
    }

    #[test]
    fn a_machine_that_wont_stop_is_said_and_stays_listed() {
        let mut p = open();
        let mut v = view();
        v["leftover"] = json!([{ "id": "p1", "serviceName": "RunPod", "perHour": 0.7 }]);
        p.answer("stopone", Ok((502, v)));
        assert_eq!(p.note.0, Status::Bad);
        assert_eq!(p.view["leftover"][0]["id"], "p1");
    }
}

// ------------------------------------------------------------------------------------------------ Knowledge library

/// The knowledge library (brain library.rs, library_get.rs): the packs you have, each with a tick, the sources the app
/// can get, and "Add a folder" for your own books or benchmark files. Look up knowledge itself is the switch on the
/// Tools page; this panel only fills and ticks the library.
#[derive(Default)]
pub struct Library {
    /// GET /api/knowledge/packs: { packs: [{ id, name, kind, licence, facts, built, on }], lookup, folder, problems }.
    pub packs: Value,
    /// GET /api/knowledge/sources: { sources: [{ id, name, size, helps, licence, credit, about, installed, job }], other }.
    pub sources: Value,
    /// Add a folder: its path and whether it holds benchmark files.
    pub folder: String,
    pub benchmark: bool,
    /// Remove takes a second press: the id waiting for it.
    pub confirm_remove: Option<String>,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
    /// When the library was last asked (egui seconds), so a running job is followed every few seconds.
    pub last: f64,
    /// The brain that reads passages for "Pull out facts here" and Digest (blank: your main brain).
    pub reader: String,
    /// Digest into knowledge: the folder and the pack's name.
    pub digest: String,
    pub digest_name: String,
}

impl Library {
    pub fn open() -> Self { let mut l = Library::default(); l.refresh(); l }

    pub fn refresh(&mut self) {
        self.out.push(get("packs", "/api/knowledge/packs"));
        self.out.push(get("sources", "/api/knowledge/sources"));
    }

    /// Whether a job is running (the page asks again every few seconds while one is).
    pub fn busy(&self) -> bool {
        let jobs = self.sources["sources"].as_array().into_iter().flatten().map(|s| &s["job"]).chain(self.sources["other"].as_array().into_iter().flatten().map(|s| &s["job"]));
        let packs = self.packs["packs"].as_array().into_iter().flatten().map(|p| &p["job"]);
        jobs.chain(packs).any(|j| j["state"] == "busy")
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if let Some(e) = refused(&r) {
            self.note = (Status::Bad, match what { "packs" | "sources" => format!("Could not read the library: {}", e), _ => format!("That did not work: {}", e) });
            return;
        }
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            "packs" => self.packs = body,
            "sources" => self.sources = body,
            _ if body["ok"] == json!(false) => { self.note = (Status::Bad, body["problems"].as_array().and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("That did not work.").to_string()); self.refresh(); }
            "stop" => { self.note = (Status::Busy, "Stopping after the passages being read.".into()); self.refresh(); }
            "get" | "folder" | "meaning" | "facts" | "digest" => { self.note = (Status::Busy, "Started. It runs in the background; you can close this.".into()); self.refresh(); }
            "remove" => { self.note = (Status::Ok, "Removed.".into()); self.refresh(); }
            _ => { self.note = (Status::Off, String::new()); self.refresh(); }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.busy() {
            if now - self.last > 3.0 && self.out.is_empty() { self.last = now; self.refresh(); }
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
        }
        if dialog(ctx, "library", "Knowledge library", |ui| self.body(ui)) { self.closed = true; }
    }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "Reference packs the model can look up before it answers. Everything is downloaded and read on this computer; nothing is sent. Turn lookup on or off with Look up knowledge in Tools.");
        if self.packs.get("lookup") == Some(&json!(false)) { say(ui, Status::Warn, "Look up knowledge is off, so the model doesn't search these packs yet."); }
        say(ui, self.note.0, &self.note.1);
        ui.add_space(SPACE[2]);
        heading(ui, "Your packs");
        let packs = self.packs["packs"].as_array().cloned().unwrap_or_default();
        if packs.is_empty() { muted(ui, "None yet. Get one below, or add a folder."); }
        let mut toggle = None;
        let mut remove = None;
        let mut meaning = None;
        let mut facts = None;
        let mut stop = None;
        let model = self.packs["embedModel"].as_str().unwrap_or("").to_string();
        let rented = self.packs["rented"].clone();
        for p in &packs {
            ui.horizontal(|ui| {
                let mut on = p["on"] == json!(true);
                if switch(ui, &mut on).changed() { toggle = Some((st(p, "id"), on)); }
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 150.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(st(p, "name")).color(t.text));
                        if p["kind"] == "benchmark" { badge(ui, Status::Warn, "Benchmark answers"); }
                    });
                    ui.label(RichText::new(format!("{} pieces. Built {}. {}", thousands(&st(p, "facts")), st(p, "built"), st(p, "licence"))).size(SMALL).color(t.muted));
                    if p["stale"] == json!(true) {
                        let what = if p["holdsFacts"] == json!(true) { "These facts were read from pages an older version could garble (equations, tables, code). Get or add the pack again, then pull its facts out again." } else { "Built by an older version that could garble equations, tables and code. Get it or add its folder again to fix that." };
                        say(ui, Status::Warn, what);
                    }
                    if p["kind"] == "benchmark" { ui.label(RichText::new("Benchmark runs with this pack on are knowledge system tests, not the model's own score.").size(SMALL).color(t.muted)); }
                    // Search by meaning: this pack's meaning index, when Settings names an embedding model.
                    let job = &p["job"];
                    if job["state"] == "busy" || job["state"] == "failed" {
                        say(ui, if job["state"] == "busy" { Status::Busy } else { Status::Bad }, &st(job, "says"));
                    }
                    if job["state"] != "busy" && !model.is_empty() {
                        let m = &p["meaning"];
                        let half = &p["meaningStopped"];
                        if m["model"] == json!(model) {
                            ui.label(RichText::new(format!("Searchable by meaning ({} pieces).", thousands(&st(m, "count")))).size(SMALL).color(t.muted));
                        } else {
                            // A build that was stopped, by closing the app for one, carries on from where it was.
                            let label = if half["model"] == json!(model) {
                                ui.label(RichText::new(format!("Meaning index stopped at {} of {} pieces.", thousands(&st(half, "done")), thousands(&st(half, "of")))).size(SMALL).color(t.muted));
                                "Continue meaning index"
                            } else if m.is_null() {
                                "Build meaning index"
                            } else {
                                "Rebuild meaning index"
                            };
                            if button(ui, Kind::Secondary, None, label).clicked() { meaning = Some(st(p, "id")); }
                        }
                    }
                    if job["state"] == "done" { say(ui, Status::Ok, &st(job, "says")); }
                    if job["state"] == "stopped" { say(ui, Status::Warn, &st(job, "says")); }
                    // A run on this computer stops cleanly; a whole run resumes from where it stopped.
                    let rid = st(p, "id");
                    if job["state"] == "busy" && st(job, "says").starts_with("Pulling out facts on this computer") && button(ui, Kind::Ghost, None, "Stop").clicked() { stop = Some(rid.clone()); }
                    if job["state"] == "stopped" && button(ui, Kind::Secondary, None, "Resume").clicked() { facts = Some((rid.clone(), true, true)); }
                    // Pull out facts: the rented brain reads the passages and writes the facts in them as a pack.
                    let pid = st(p, "id");
                    if p["kind"] == "looked-up" { ui.label(RichText::new("Web pages the assistant read. See and delete them in Looked-up pages, in Tools.").size(SMALL).color(t.muted)); }
                    if job["state"] != "busy" && !["benchmark", "looked-up"].contains(&st(p, "kind").as_str()) && p["holdsFacts"] != json!(true) {
                        ui.horizontal(|ui| {
                            if button(ui, Kind::Secondary, None, "Pull out facts here: try 200 passages").on_hover_text("Goes into a pack of its own; facts you already have stay as they are.").clicked() { facts = Some((pid.clone(), false, true)); }
                            if button(ui, Kind::Ghost, None, "All, here").clicked() { facts = Some((pid.clone(), true, true)); }
                        });
                        let brains = self.packs["brains"].as_array().cloned().unwrap_or_default();
                        if brains.len() > 1 {
                            let shown = brains.iter().find(|x| x["id"] == json!(self.reader)).or(brains.first()).map(|x| st(x, "name")).unwrap_or_default();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Read with").size(SMALL).color(t.muted));
                                egui::ComboBox::from_id_salt(format!("facts-brain-{pid}")).selected_text(shown).width(240.0).show_ui(ui, |ui| {
                                    for x in &brains { ui.selectable_value(&mut self.reader, st(x, "id"), st(x, "name")); }
                                });
                            });
                        }
                        ui.label(RichText::new("Runs on this computer, 4 passages at a time. Free, but it holds the graphics card while it runs.").size(SMALL).color(t.muted));
                    }
                    if !rented.is_null() && job["state"] != "busy" && !["benchmark", "looked-up"].contains(&st(p, "kind").as_str()) && p["holdsFacts"] != json!(true) {
                        ui.horizontal(|ui| {
                            if button(ui, Kind::Secondary, None, "Pull out facts on RunPod: try 200 passages").clicked() { facts = Some((pid.clone(), false, false)); }
                            if button(ui, Kind::Ghost, None, "All, on RunPod").clicked() { facts = Some((pid.clone(), true, false)); }
                        });
                        let price = rented["perHour"].as_f64().map(|h| format!(", about ${h:.2} an hour while it runs")).unwrap_or_default();
                        ui.label(RichText::new(format!("Uses {} on RunPod{price}. The passages are sent to that endpoint.", st(&rented, "name"))).size(SMALL).color(t.muted));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let id = st(p, "id");
                    let asking = self.confirm_remove.as_deref() == Some(id.as_str());
                    if button(ui, if asking { Kind::Danger } else { Kind::Ghost }, None, if asking { "Remove for good" } else { "Remove" }).clicked() {
                        if asking { remove = Some(id); } else { self.confirm_remove = Some(id); }
                    }
                });
            });
        }
        if let Some((id, on)) = toggle { self.out.push(post("switch", "/api/knowledge/packs/switch", json!({ "id": id, "on": on }))); }
        if let Some(id) = stop { self.out.push(post("stop", "/api/knowledge/packs/facts/stop", json!({ "id": id }))); }
        if let Some(id) = meaning { self.out.push(post("meaning", "/api/knowledge/packs/meaning", json!({ "id": id }))); }
        if let Some((id, all, here)) = facts { self.out.push(post("facts", "/api/knowledge/packs/facts", json!({ "id": id, "all": all, "here": here, "model": if here { self.reader.clone() } else { String::new() } }))); }
        if let Some(id) = remove { self.confirm_remove = None; self.out.push(post("remove", "/api/knowledge/packs/remove", json!({ "id": id }))); }

        divider(ui);
        heading(ui, "Get a pack");
        let mut getting = None;
        for s in self.sources["sources"].as_array().cloned().unwrap_or_default() {
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 130.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(st(&s, "name")).color(t.text));
                        match s["job"]["state"].as_str() {
                            Some("busy") => { badge(ui, Status::Busy, "Working"); }
                            Some("failed") => { badge(ui, Status::Bad, "Failed"); }
                            _ if s["installed"] == json!(true) => { badge(ui, Status::Ok, "Installed"); }
                            _ => {}
                        }
                    });
                    ui.label(RichText::new(format!("{} Helps with {}. {}.", st(&s, "about"), st(&s, "helps"), capital(&st(&s, "size")))).size(SMALL).color(t.muted));
                    ui.label(RichText::new(format!("{}. {}.", st(&s, "credit"), st(&s, "licence"))).size(SMALL).color(t.muted));
                    let says = st(&s["job"], "says");
                    if !says.is_empty() { ui.label(RichText::new(says).size(SMALL).color(if s["job"]["state"] == "failed" { t.danger } else { t.muted })); }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if s["installed"] == json!(true) { "Get again" } else { "Get" };
                    if s["job"]["state"] != "busy" && button(ui, Kind::Secondary, None, label).clicked() { getting = Some(st(&s, "id")); }
                });
            });
        }
        if let Some(id) = getting { self.out.push(post("get", "/api/knowledge/sources/get", json!({ "id": id }))); }
        for o in self.sources["other"].as_array().cloned().unwrap_or_default() {
            let says = st(&o["job"], "says");
            if !says.is_empty() { say(ui, if o["job"]["state"] == "failed" { Status::Bad } else { Status::Off }, &format!("{}: {}", st(&o, "id"), says)); }
        }

        divider(ui);
        heading(ui, "Digest into knowledge");
        muted(ui, "Pick a folder of files (PDF, EPUB, text, Markdown, HTML). A brain on this computer reads every passage and keeps the facts in Lightwell, 4 passages at a time. Stop any time; Start again carries on where it stopped. Free, but it holds the graphics card while it runs.");
        row(ui, "Folder", "The full path, for example on an external drive.", |ui| { ui.add(TextEdit::singleline(&mut self.digest).hint_text("Folder path").desired_width(240.0)); });
        row(ui, "Pack name", "Blank: the folder's name. The same name again resumes that pack.", |ui| { ui.add(TextEdit::singleline(&mut self.digest_name).hint_text("Folder's name").desired_width(240.0)); });
        let brains = self.packs["brains"].as_array().cloned().unwrap_or_default();
        if brains.is_empty() {
            muted(ui, "No brain on this computer yet. Get one in Models first.");
        } else {
            let shown = brains.iter().find(|x| x["id"] == json!(self.reader)).or(brains.first()).map(|x| st(x, "name")).unwrap_or_default();
            row(ui, "Read with", "Your main brain is first. A bigger brain finds more facts and makes fewer mistakes.", |ui| {
                ComboBox::from_id_salt("digest-brain").selected_text(shown).width(240.0).show_ui(ui, |ui| {
                    for x in &brains { ui.selectable_value(&mut self.reader, st(x, "id"), st(x, "name")); }
                });
            });
        }
        if button(ui, Kind::Primary, None, "Start digesting").clicked() {
            if self.digest.trim().is_empty() { self.note = (Status::Bad, "Type the folder's path first.".into()); }
            else { self.out.push(post("digest", "/api/knowledge/digest", json!({ "path": self.digest.trim(), "name": self.digest_name.trim(), "model": self.reader }))); }
        }

        divider(ui);
        heading(ui, "Add a folder");
        muted(ui, "Your own books and notes (PDF, EPUB, text, Markdown, HTML), read where they are. Or a folder of benchmark files (CSV or JSON lines with question and answer columns) as a benchmark pack.");
        row(ui, "Folder", "The full path, for example on an external drive.", |ui| { ui.add(TextEdit::singleline(&mut self.folder).hint_text("Folder path").desired_width(240.0)); });
        row(ui, "Benchmark files", "Makes a benchmark pack you can tick off to compare.", |ui| { switch(ui, &mut self.benchmark); });
        if button(ui, Kind::Primary, None, "Add the folder").clicked() {
            if self.folder.trim().is_empty() { self.note = (Status::Bad, "Type the folder's path first.".into()); }
            else { self.out.push(post("folder", "/api/knowledge/packs/folder", json!({ "path": self.folder.trim(), "kind": if self.benchmark { "benchmark" } else { "yours" } }))); }
        }
        ui.add_space(SPACE[2]);
        if button(ui, Kind::Ghost, None, "Check again").clicked() { self.refresh(); }
    }
}

/// "412880" as "412,880".
pub(crate) fn thousands(n: &str) -> String {
    if n.len() <= 3 || !n.chars().all(|c| c.is_ascii_digit()) { return n.to_string(); }
    let mut out = String::new();
    for (i, c) in n.chars().enumerate() { if i > 0 && (n.len() - i) % 3 == 0 { out.push(','); } out.push(c); }
    out
}

/// The first letter in capitals, for a size that starts a sentence.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() }
}

#[cfg(test)]
mod library_tests {
    #[test]
    fn numbers_and_sizes_read_well() {
        assert_eq!(super::thousands("412880"), "412,880");
        assert_eq!(super::thousands("698"), "698");
        assert_eq!(super::capital("about 310 MB download"), "About 310 MB download");
    }
}

// ------------------------------------------------------------------------------------------------ Chat heads

/// Settings, Chat heads: Claude, OpenAI and Gemini on your own key, each with its key, model and monthly limit, and
/// the GitHub token.
#[derive(Default)]
pub struct Heads {
    /// GET /api/chat-heads: heads, services, mine, github.
    pub view: Value,
    /// The privacy card, and the request that asked for it (sent again once it is confirmed).
    pub privacy: Option<(Request, Value)>,
    /// The key being pasted: (the company, or "github", and the key). Cleared as soon as it is sent.
    pub key: Option<(String, String)>,
    /// The monthly limits as typed, by company.
    pub limits: std::collections::HashMap<String, String>,
    /// The change being saved, until its answer comes.
    waiting: Option<Request>,
    pub busy: bool,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

impl Heads {
    pub fn open() -> Self {
        Heads { out: vec![get("view", "/api/chat-heads")], ..Default::default() }
    }

    fn send(&mut self, what: &str, body: Value) {
        self.busy = true;
        self.note = (Status::Busy, "Saving.".into());
        self.out.push(post(what, "/api/chat-heads", body));
    }

    pub fn turn(&mut self, id: &str, on: bool) { self.send("on", json!({ "service": id, "on": on })); }

    pub fn save_key(&mut self) {
        let Some((id, k)) = self.key.take() else { return };
        if k.trim().is_empty() { self.note = (Status::Bad, "Paste the key first.".into()); self.key = Some((id, k)); return; }
        let body = if id == "github" { json!({ "github": k.trim() }) } else { json!({ "service": id, "key": k.trim() }) };
        self.send("key", body);
    }

    pub fn remove_key(&mut self, id: &str) {
        self.send("gone", if id == "github" { json!({ "github": "" }) } else { json!({ "service": id, "key": "" }) });
    }

    pub fn key_file(&mut self, id: &str, path: &str) { self.send("key", json!({ "service": id, "keyFile": path })); }

    pub fn save_limit(&mut self, id: &str) {
        match self.limits.get(id).map(|t| t.trim().trim_start_matches('$').parse::<f64>()) {
            Some(Ok(n)) if n >= 0.0 && n.is_finite() => self.send("limit", json!({ "service": id, "limit": n })),
            _ => self.note = (Status::Bad, "Give the monthly limit in dollars, like 20. 0 stops every request.".into()),
        }
    }

    /// The privacy card was read: the same request goes again.
    pub fn confirm(&mut self) {
        let Some((mut r, card)) = self.privacy.take() else { return };
        r.privacy_ok = st(&card, "id");
        self.busy = true;
        self.note = (Status::Busy, "Saving.".into());
        self.out.push(r);
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        self.busy = false;
        let asked = self.waiting.take();
        if let (Some(req), Ok((428, b))) = (asked, &r) {
            if let Some(card) = b["privacy"].as_array().and_then(|a| a.first()) {
                self.privacy = Some((req, card.clone()));
                self.note = (Status::Warn, "Read the privacy card, then confirm.".into());
                return;
            }
        }
        if let Some(e) = refused(&r) {
            self.note = (Status::Bad, if what == "view" { format!("Could not read the chat heads: {e}") } else { e });
            return;
        }
        let first = self.view.is_null();
        self.view = r.map(|x| x.1).unwrap_or(Value::Null);
        if first || what == "limit" {
            for s in self.view["services"].as_array().into_iter().flatten() { self.limits.insert(st(s, "id"), st(s, "limit")); }
        }
        self.note = match what {
            "view" => (Status::Off, String::new()),
            "key" => (Status::Ok, "Key saved in the locked store.".into()),
            "gone" => (Status::Ok, "Key removed.".into()),
            "limit" => (Status::Ok, "Limit saved.".into()),
            _ => (Status::Ok, "Saved.".into()),
        };
    }

    /// The requests to send. One that may come back with a privacy card is kept until its answer.
    pub fn take(&mut self) -> Vec<Request> {
        let out = std::mem::take(&mut self.out);
        if let Some(r) = out.iter().rev().find(|r| r.method == "POST") { self.waiting = Some(r.clone()); }
        out
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "heads", "Chat heads", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        muted(ui, "Chat with Claude, OpenAI or Gemini on your own key. Each one that is on has its own chat above your chats, and any chat can ask it a question. It costs money, and what the chat reads goes to that company.");
        say(ui, self.note.0, &self.note.1);
        if self.view.is_null() { if self.note.1.is_empty() { muted(ui, "Reading."); } return; }
        if let Some((_, card)) = self.privacy.clone() {
            match privacy_box(ui, &card) {
                Some(true) => self.confirm(),
                Some(false) => { self.privacy = None; self.note = (Status::Off, String::new()); }
                None => {}
            }
        }
        for s in self.view["services"].as_array().cloned().unwrap_or_default() {
            let id = st(&s, "id");
            let saved = s["keySaved"] == json!(true);
            ui.push_id(&id, |ui| {
                heading(ui, &st(&s, "name"));
                let mut on = s["on"] == json!(true);
                row(ui, "Use it in chat", if saved { "" } else { "Add a key to use it." }, |ui| {
                    if ui.add_enabled_ui(!self.busy && (saved || on), |ui| switch(ui, &mut on)).inner.changed() { self.turn(&id, on); }
                });
                let file = st(&s, "keyFile");
                let help = if file.is_empty() { format!("Get one at {}.", st(&s, "keyPage")) } else { format!("Read from {file} each time the app starts.") };
                self.key_row(ui, &id, "Key", &help, saved, true);
                let models: Vec<String> = s["models"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(String::from)).collect();
                if !models.is_empty() {
                    let was = st(&s, "model");
                    let mut pick = was.clone();
                    row(ui, "Model", "", |ui| {
                        ComboBox::from_id_salt("head-model").width(200.0).selected_text(&pick).show_ui(ui, |ui| for m in &models { ui.selectable_value(&mut pick, m.clone(), m); });
                    });
                    if pick != was { self.send("model", json!({ "service": id, "model": pick })); }
                }
                let spent = match s["spent"].as_f64() { Some(n) => format!("About ${n:.2} spent this month, counted from list prices. The company's bill is the record."), None => st(&s, "problem") };
                row(ui, "Monthly limit (US$)", &spent, |ui| {
                    if ui.add_enabled_ui(!self.busy, |ui| button(ui, Kind::Ghost, None, "Save")).inner.clicked() { self.save_limit(&id); }
                    ui.add(TextEdit::singleline(self.limits.entry(id.clone()).or_default()).desired_width(80.0));
                });
            });
        }
        heading(ui, "GitHub");
        self.key_row(ui, "github", "Token", "Lets the assistant call GitHub's API for you. Use a fine-grained token with only the access it needs.", self.view["github"] == json!(true), false);
    }

    fn key_row(&mut self, ui: &mut Ui, id: &str, label: &str, help: &str, saved: bool, file: bool) {
        let mut ask = String::new();
        row(ui, label, help, |ui| ui.add_enabled_ui(!self.busy, |ui| {
            if saved && button(ui, Kind::Ghost, None, "Remove").clicked() { ask = "remove".into(); }
            if file && button(ui, Kind::Ghost, None, "From a file").on_hover_text("A text file that holds the key. It is read again each time the app starts.").clicked() { ask = "file".into(); }
            if button(ui, Kind::Ghost, None, if saved { "Change" } else { "Add" }).clicked() { ask = "add".into(); }
            say(ui, if saved { Status::Ok } else { Status::Off }, if saved { "Saved" } else { "None" });
        }).inner);
        match ask.as_str() {
            "remove" => self.remove_key(id),
            "add" => self.key = Some((id.into(), String::new())),
            "file" => if let Some(f) = rfd::FileDialog::new().set_title("Choose the file that holds the key").pick_file() { self.key_file(id, &f.display().to_string()); },
            _ => {}
        }
        if self.key.as_ref().is_some_and(|k| k.0 == id) {
            let (mut save, mut cancel) = (false, false);
            ui.horizontal(|ui| {
                if let Some(k) = self.key.as_mut() { ui.add(TextEdit::singleline(&mut k.1).password(true).hint_text("Paste it here").desired_width(280.0)); }
                save = button(ui, Kind::Primary, None, "Save key").clicked();
                cancel = button(ui, Kind::Ghost, None, "Cancel").clicked();
            });
            muted(ui, "Kept in the locked store on this computer and sent only to this company.");
            if save { self.save_key(); }
            if cancel { self.key = None; }
        }
    }
}

#[cfg(test)]
mod heads_tests {
    use super::*;

    fn view(on: bool) -> Value {
        json!({ "services": [{ "id": "claude", "name": "Claude", "on": on, "keySaved": on, "limit": 20, "spent": 1.5, "model": "a", "models": ["a", "b"] }], "github": false })
    }

    #[test]
    fn a_key_is_sent_once_and_again_after_the_privacy_card() {
        let mut p = Heads::open();
        assert_eq!(p.take()[0], get("view", "/api/chat-heads"));
        p.answer("view", Ok((200, view(false))));
        assert_eq!(p.limits["claude"], "20");
        p.key = Some(("claude".into(), "  ".into()));
        p.save_key();
        assert!(p.take().is_empty() && p.note.0 == Status::Bad);
        p.key = Some(("claude".into(), " made-up-key ".into()));
        p.save_key();
        assert!(p.key.is_none(), "the typed key is not kept in its box");
        assert_eq!(p.take(), vec![post("key", "/api/chat-heads", json!({ "service": "claude", "key": "made-up-key" }))]);
        p.answer("key", Ok((428, json!({ "ok": false, "privacy": [{ "id": "chat-heads", "name": "Chat heads" }] }))));
        assert!(p.privacy.is_some() && p.take().is_empty(), "nothing goes until the card is confirmed");
        p.confirm();
        let again = p.take().remove(0);
        assert_eq!((again.body["key"].as_str(), again.privacy_ok.as_str()), (Some("made-up-key"), "chat-heads"));
        p.answer("key", Ok((200, view(true))));
        assert!(p.waiting.is_none() && p.view["services"][0]["on"] == true);
    }

    #[test]
    fn a_limit_must_be_a_number_and_a_refusal_keeps_the_view() {
        let mut p = Heads::open();
        p.take();
        p.answer("view", Ok((200, view(true))));
        p.limits.insert("claude".into(), "lots".into());
        p.save_limit("claude");
        assert!(p.take().is_empty());
        p.limits.insert("claude".into(), "$12.5".into());
        p.save_limit("claude");
        assert_eq!(p.take()[0].body, json!({ "service": "claude", "limit": 12.5 }));
        p.answer("limit", Ok((400, json!({ "error": "No." }))));
        assert_eq!(p.note, (Status::Bad, "No.".into()));
        assert!(p.view["services"].is_array());
        p.remove_key("github");
        assert_eq!(p.take()[0].body, json!({ "github": "" }));
    }
}

#[cfg(test)]
mod devices_tests {
    use super::*;

    #[test]
    fn pairing_asks_for_the_view_and_follows_the_number() {
        let mut d = Devices::open();
        let routes: Vec<String> = d.out.drain(..).map(|r| format!("{} {}", r.method, r.route)).collect();
        assert_eq!(routes, ["GET /api/bob-net/find", "GET /api/bob-net/pair"]);
        d.answer("pair", Ok((200, json!({ "pairing": {}, "cards": [] }))));
        d.pair_with("  ");
        assert!(d.out.is_empty() && d.note.0 == Status::Warn, "an empty address asks for one");
        d.address = "100.64.0.2:7777".into();
        d.pair_with(&d.address.clone());
        assert_eq!(d.out[0].body, json!({ "address": "100.64.0.2:7777" }));
        d.out.clear();
        d.answer("start", Ok((200, json!({ "address": "100.64.0.2:7777", "state": "waiting", "code": "4821", "since": 1 }))));
        assert!(d.address.is_empty() && d.live());
        assert_eq!(pairing_line(&d.pair["pairing"]["100.64.0.2:7777"], "Den"), (Status::Busy, "Check that Den shows 4821, then press Yes there.".into()));
        // While it waits the view is asked for every two seconds, never twice at once.
        d.tick(1.0);
        assert!(d.out.is_empty());
        d.tick(2.5);
        d.tick(3.0);
        assert_eq!(d.out.len(), 1);
        d.answer("pair", Ok((200, json!({ "pairing": { "100.64.0.2:7777": { "state": "paired", "code": "4821", "name": "Den", "both": true } }, "cards": [] }))));
        d.tick(5.0);
        assert_eq!(d.out.len(), 1, "nothing waits now: every ten seconds");
        d.tick(12.5);
        assert_eq!(d.out.len(), 2);
        assert_eq!(pairing_line(&d.pair["pairing"]["100.64.0.2:7777"], "Den").1, "Paired with Den, both ways.");
    }

    #[test]
    fn an_ask_from_another_computer_is_answered_here() {
        let mut d = Devices::open();
        d.out.clear();
        d.answer("pair", Ok((200, json!({ "pairing": {}, "cards": [{ "type": "pair-ask", "id": "a1", "name": "Den", "number": "4821" }] }))));
        assert!(d.live());
        d.reply("a1", true);
        assert_eq!((d.out[0].route.as_str(), d.out[0].body.clone()), ("/api/bob-net/answer", json!({ "id": "a1", "yes": true })));
        d.out.clear();
        d.answer("answer", Ok((200, json!({ "ok": false, "why": "That pairing card is too old now." }))));
        assert_eq!(d.note, (Status::Bad, "That pairing card is too old now.".into()));
    }

    #[test]
    fn found_devices_say_where_they_stand() {
        assert_eq!(device_status(&json!({ "bob": true, "pair": 2, "paired": true })).1, "Paired");
        assert_eq!(device_status(&json!({ "bob": true, "pair": 2 })).1, "Ready to pair");
        assert_eq!(device_status(&json!({ "bob": true, "pair": 2, "pairing": { "state": "waiting" } })).1, "Waiting for Yes");
        assert_eq!(device_status(&json!({ "bob": true, "pair": 0 })).1, "Needs an update");
        assert_eq!(device_status(&json!({ "bob": false, "why": "door" })).1, "Mesh access off");
        assert_eq!(device_status(&json!({ "bob": false, "why": "quiet" })).1, "Not running");
    }
}
