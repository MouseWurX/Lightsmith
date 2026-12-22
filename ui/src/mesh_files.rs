// Files, folders and models going between Mesh devices: the cards over every page (an offer to answer, and how a copy
// is going), and the Settings, Mesh panel that sends and lists them. Both draw from the brain's answers and queue
// `Request`s in `out`; the app window and the settings page make the calls.
use crate::panels::{dialog, get, muted, post, refused, say, st, Request};
use crate::tokens::*;
use crate::widgets::{badge, button, divider, heading, strong, theme, Kind, Status};
use egui::{ComboBox, Frame, Margin, ProgressBar, RichText, ScrollArea, Stroke, TextEdit, Ui};
use serde_json::{json, Value};
use std::collections::HashSet;

fn num(v: &Value, k: &str) -> f64 { v[k].as_f64().unwrap_or(0.0) }

/// A size in plain words: "8.1 GB", "50 MB", "3 KB".
pub fn size(b: f64) -> String {
    if b >= 10e9 { format!("{:.0} GB", b / 1e9) } else if b >= 1e9 { format!("{:.1} GB", b / 1e9) } else if b >= 1e6 { format!("{:.0} MB", b / 1e6) } else { format!("{:.0} KB", (b / 1e3).max(1.0)) }
}

fn part(it: &Value, done: &str) -> f32 { let t = num(it, "total"); if t > 0.0 { (num(it, done) / t).clamp(0.0, 1.0) as f32 } else { 0.0 } }
/// Rounded down, so 100% is only ever shown for a whole copy.
fn pct(it: &Value, done: &str) -> u32 { (part(it, done) * 100.0) as u32 }

/// "115 MB/s (920 Mbit/s), about 8 minutes left" while bytes move.
pub fn speed_line(it: &Value) -> String {
    let rate = num(it, "rate");
    if it["state"] != "copying" || rate <= 0.0 { return String::new(); }
    let s = (num(it, "total") - num(it, "done")).max(0.0) / rate;
    let left = if s < 90.0 { "under 2 minutes left".into() } else if s < 5400.0 { format!("about {:.0} minutes left", s / 60.0) } else { format!("about {:.1} hours left", s / 3600.0) };
    format!("{}/s ({:.0} Mbit/s), {}", size(rate), rate * 8.0 / 1e6, left)
}

/// How a copy coming in is going: its dot, its word and a sentence.
pub fn state_of(it: &Value) -> (Status, &'static str, String) {
    let why = st(it, "why");
    match it["state"].as_str().unwrap_or("") {
        "asking" => (Status::Warn, "Waiting for your answer", String::new()),
        "copying" => (Status::Busy, "Copying", format!("{}% of {} ({} done)", pct(it, "done"), size(num(it, "total")), size(num(it, "done")))),
        "checking" => (Status::Busy, "Checking", why),
        "waiting" => (Status::Warn, "Waiting", why),
        "paused" => (Status::Warn, "Paused", format!("At {}%. {}", pct(it, "done"), why)),
        "stopped" if it["gone"] == json!(true) => (Status::Off, "Stopped", format!("At {}%. {}", pct(it, "done"), why)),
        "stopped" => (Status::Off, "Stopped", format!("At {}%. The part already copied is kept, so Resume continues from there.", pct(it, "done"))),
        "failed" => (Status::Bad, "Failed", why),
        "done" if it["kind"] == "brain" => (Status::Ok, "Done", format!("Copied and checked. The model is {}.", if it["own"] == json!(true) { "on the Models page, under Your own" } else { "on the Models page" })),
        "done" => (Status::Ok, "Done", format!("Copied and checked. It is in {}.", st(it, "where"))),
        _ => (Status::Off, "Unknown", why),
    }
}

/// Stop, Resume and Discard, as a copy's state allows.
fn copy_buttons(ui: &mut Ui, it: &Value, out: &mut Vec<Request>) {
    let state = it["state"].as_str().unwrap_or("");
    let mut act = |ui: &mut Ui, kind: Kind, label: &str, to: &str| {
        if button(ui, kind, None, label).clicked() { out.push(post(&format!("act:{}", st(it, "id")), &format!("/api/net-files/{to}"), json!({ "id": it["id"] }))); }
    };
    if ["copying", "checking", "waiting"].contains(&state) { act(ui, Kind::Secondary, "Stop", "stop"); }
    if ["paused", "stopped"].contains(&state) && it["gone"] != json!(true) { act(ui, Kind::Primary, "Resume", "resume"); }
    if ["paused", "stopped", "failed"].contains(&state) { act(ui, Kind::Ghost, "Discard partial copy", "forget"); }
}

fn progress(ui: &mut Ui, it: &Value) {
    let (s, word, text) = state_of(it);
    badge(ui, s, word);
    if !text.is_empty() { muted(ui, &text); }
    let speed = speed_line(it);
    if !speed.is_empty() { muted(ui, &speed); }
    if !["done", "failed"].contains(&it["state"].as_str().unwrap_or("")) {
        ui.add(ProgressBar::new(part(it, "done")).desired_height(6.0).fill(theme(ui).accent));
    }
}

// ------------------------------------------------------------------------------------------------ the cards

struct Card {
    id: String,
    /// The net-file-ask event, until it is answered.
    ask: Option<Value>,
    /// The last net-file event.
    now: Value,
    /// Waiting for the brain's answer to Accept or Decline.
    sent: bool,
    note: String,
}

/// The offers waiting for an answer and the copies under way, over whichever page is open.
#[derive(Default)]
pub struct Cards {
    list: Vec<Card>,
    /// Put away by hand; each comes back when it ends or needs the person.
    hidden: HashSet<String>,
    pub out: Vec<Request>,
    /// A folder to open on this computer.
    pub open: Option<String>,
}

impl Cards {
    /// Takes one of the brain's events. True when an offer arrived that wasn't here before.
    pub fn on_event(&mut self, ev: &Value) -> bool {
        let id = st(ev, "id");
        match ev["type"].as_str().unwrap_or("") {
            "net-file-ask" if !id.is_empty() => {
                if self.list.iter().any(|c| c.id == id) { return false; }
                self.list.push(Card { id, ask: Some(ev.clone()), now: Value::Null, sent: false, note: String::new() });
                true
            }
            "net-file-gone" => { self.list.retain(|c| c.id != id || c.ask.is_none() || c.sent); false }
            "net-file" if !id.is_empty() => {
                let i = self.list.iter().position(|c| c.id == id).unwrap_or_else(|| {
                    self.list.push(Card { id: id.clone(), ask: None, now: Value::Null, sent: false, note: String::new() });
                    self.list.len() - 1
                });
                let c = &mut self.list[i];
                if c.now["state"] != ev["state"] { c.note.clear(); if !["copying", "checking"].contains(&st(ev, "state").as_str()) { self.hidden.remove(&id); } }
                c.ask = None;
                c.now = ev.clone();
                false
            }
            _ => false,
        }
    }

    /// The window connected to the brain (again): it hands over the waiting offers anew, and a copy still going says so
    /// within a second.
    pub fn reconnected(&mut self) { self.list.clear(); }

    pub fn is_empty(&self) -> bool { !self.list.iter().any(|c| !self.hidden.contains(&c.id)) }

    fn reply(&mut self, i: usize, yes: bool) {
        let c = &mut self.list[i];
        c.sent = true; c.note.clear();
        self.out.push(post(&format!("{}:{}", if yes { "yes" } else { "no" }, c.id), "/api/net-files/answer", json!({ "id": c.id, "yes": yes })));
    }
    pub fn accept(&mut self, id: &str) { if let Some(i) = self.list.iter().position(|c| c.id == id) { self.reply(i, true); } }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let (kind, id) = what.split_once(':').unwrap_or((what, ""));
        let no = refused(&r);
        let Some(i) = self.list.iter().position(|c| c.id == id) else { return };
        let c = &mut self.list[i];
        c.sent = false;
        match (kind, no) {
            // Declined, or too old to answer: either way there is nothing left to ask.
            ("no", _) => { self.list.remove(i); }
            // Accepted, but the copy stopped at once: its own event already says why.
            ("yes", Some(_)) if c.ask.is_none() => {}
            (_, Some(e)) => c.note = e,
            // Discard leaves nothing to follow; Stop and Resume are told by their own events.
            ("act", None) if r.is_ok() && ["paused", "stopped", "failed"].contains(&st(&c.now, "state").as_str()) && c.note == DISCARDING => { self.list.remove(i); }
            _ => {}
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if self.is_empty() { return; }
        let t = crate::theme_of(ctx);
        let space = SPACE[4];
        egui::Area::new(egui::Id::new("mesh-file-cards")).order(egui::Order::Foreground).anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-space, -space)).show(ctx, |ui| {
            Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[3] as i8)).show(ui, |ui| {
                ui.set_width(380.0_f32.min(ctx.content_rect().width() - 2.0 * space - 2.0 * SPACE[3]));
                ScrollArea::vertical().max_height((ctx.content_rect().height() * 0.6).max(200.0)).auto_shrink([false, true]).show(ui, |ui| self.body(ui));
            });
        });
    }

    pub fn body(&mut self, ui: &mut Ui) {
        let (mut yes, mut no, mut hide) = (None, None, None);
        let mut first = true;
        for i in 0..self.list.len() {
            if self.hidden.contains(&self.list[i].id) { continue; }
            if !first { divider(ui); }
            first = false;
            let c = &mut self.list[i];
            let t = theme(ui);
            if let Some(ask) = &c.ask {
                ui.add(egui::Label::new(strong(&offer_title(ask), BODY).color(t.text)).wrap());
                for line in offer_lines(ask) { muted(ui, &line); }
                if let Some(w) = no_room(ask) { say(ui, Status::Warn, &w); }
                say(ui, Status::Bad, &c.note);
                ui.add_space(SPACE[1]);
                ui.add_enabled_ui(!c.sent, |ui| ui.horizontal(|ui| {
                    if button(ui, Kind::Primary, None, "Accept").clicked() { yes = Some(i); }
                    if button(ui, Kind::Secondary, None, "Decline").clicked() { no = Some(i); }
                }));
                continue;
            }
            let what = match c.now["kind"].as_str() { Some("brain") => "Model", Some("folder") => "Folder", _ => "File" };
            ui.add(egui::Label::new(strong(&format!("{} from {}: {}", what, st(&c.now, "from"), st(&c.now, "title")), BODY).color(t.text)).wrap());
            progress(ui, &c.now);
            if c.note != DISCARDING { say(ui, Status::Bad, &c.note); }
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                let n = self.out.len();
                copy_buttons(ui, &c.now, &mut self.out);
                if self.out.get(n).is_some_and(|r| r.route.ends_with("/forget")) { c.note = DISCARDING.into(); }
                if c.now["state"] == "done" && c.now["kind"] != "brain" && button(ui, Kind::Secondary, None, "Open folder").clicked() { self.open = Some(st(&c.now, "where")); }
                if button(ui, Kind::Ghost, None, if c.now["state"] == "done" { "Dismiss" } else { "Hide" }).clicked() { hide = Some(i); }
            });
        }
        if let Some(i) = yes { self.reply(i, true); }
        if let Some(i) = no { self.reply(i, false); }
        if let Some(i) = hide { if self.list[i].now["state"] == "done" { self.list.remove(i); } else { self.hidden.insert(self.list[i].id.clone()); } }
    }
}

/// Marks a card whose partial copy is being thrown away; never shown.
const DISCARDING: &str = "\u{1}discarding";

fn offer_title(ask: &Value) -> String {
    let what = match ask["kind"].as_str() { Some("brain") => "the model ", Some("folder") => "the folder ", _ => "" };
    format!("{} wants to send you {}{}", st(ask, "from"), what, st(ask, "title"))
}

fn offer_lines(ask: &Value) -> Vec<String> {
    let files = ask["files"].as_array().cloned().unwrap_or_default();
    let total = size(num(ask, "total"));
    let mut out = vec![match ask["kind"].as_str() {
        Some("folder") => format!("{total}, {} files.", ask["count"].as_u64().unwrap_or(files.len() as u64)),
        _ if files.len() > 1 => format!("{total}: {}.", files.iter().map(|f| format!("{} ({})", st(f, "name"), size(num(f, "bytes")))).collect::<Vec<_>>().join(", ")),
        _ => format!("{total}."),
    }];
    out.push(match ask["kind"].as_str() {
        Some("brain") => "It is added to your models, with its card and picture reader if it has them.".into(),
        Some("folder") => "It goes in a folder of its own in From my other devices, in your home folder.".into(),
        _ => "It goes in From my other devices, in your home folder.".into(),
    });
    let room = num(ask, "room");
    let left = if room >= 10e9 { format!(" The drive keeps {} free after it.", size(room)) } else { String::new() };
    out.push(format!("Nothing is overwritten.{left}"));
    out
}

fn no_room(ask: &Value) -> Option<String> {
    let room = num(ask, "room");
    (0.0..10e9).contains(&room).then(|| format!("Not enough room: 10 GB always stays free on the drive, and this would leave {}.", if room > 0.0 { size(room) } else { "nothing".into() }))
}

// ------------------------------------------------------------------------------------------------ the panel

/// Settings, Mesh, Files between devices.
#[derive(Default)]
pub struct MeshFiles {
    /// GET /api/net-files: on, door, bobs, brains, inbox, outbox, last, folder.
    pub view: Value,
    /// The file or folder to send, picked or typed.
    pub path: String,
    /// The device's address and the model's id; the first of each when blank.
    pub to: String,
    pub model: String,
    pub note: (Status, String),
    pub busy: bool,
    pub out: Vec<Request>,
    pub closed: bool,
    /// When the lists were last asked for (egui seconds).
    pub last: f64,
    stale: bool,
}

impl MeshFiles {
    pub fn open() -> Self { let mut p = MeshFiles::default(); p.out.push(get("view", "/api/net-files")); p }

    /// An event of the brain's changed something here.
    pub fn on_event(&mut self, ev: &Value) { if ev["type"].as_str().is_some_and(|t| t.starts_with("net-file")) { self.stale = true; } }

    /// Reads the lists again. The models are left out: they were read on opening, and finding them reads the drive.
    pub fn refresh(&mut self) { self.stale = false; self.out.push(get("view", "/api/net-files?models=0")); }

    /// The devices, as (address, name).
    fn devices(&self) -> Vec<(String, String)> {
        self.view["bobs"].as_array().into_iter().flatten().map(|b| (st(b, "address"), if st(b, "name").is_empty() { st(b, "address") } else { st(b, "name") })).collect()
    }
    fn models(&self) -> Vec<(String, String)> {
        self.view["brains"].as_array().into_iter().flatten().map(|b| (st(b, "id"), format!("{} ({})", st(b, "name"), size(num(b, "bytes"))))).collect()
    }

    pub fn send(&mut self, model: bool) {
        let first = |picked: &str, l: Vec<(String, String)>| l.iter().find(|x| x.0 == picked).or(l.first()).map(|x| x.0.clone()).unwrap_or_default();
        let to = first(&self.to, self.devices());
        let body = if model { json!({ "address": to, "brain": first(&self.model, self.models()) }) } else { json!({ "address": to, "file": self.path.trim().trim_matches('"') }) };
        self.busy = true;
        self.note = (Status::Busy, "Asking the other device.".into());
        self.out.push(post(if model { "send-model" } else { "send" }, "/api/net-files/send", body));
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if what != "view" { self.busy = false; }
        if let Some(e) = refused(&r) { self.note = (Status::Bad, e); return; }
        let body = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            "view" => { let models = self.view["brains"].take(); self.view = body; if self.view["brains"].is_null() { self.view["brains"] = models; } }
            "pick" => {
                if let Some(e) = body["error"].as_str() { self.note = (Status::Bad, e.into()); return; }
                self.note = Default::default();
                if let Some(p) = body["file"].as_str().or(body["folder"].as_str()).filter(|p| !p.is_empty()) { self.path = p.into(); }
            }
            "send" | "send-model" => {
                let to = st(&body, "to");
                self.note = if body["again"] == json!(true) { (Status::Warn, format!("Already offered to {to}. It is waiting for an answer there.")) } else { (Status::Ok, format!("Offered to {to}. It starts when someone accepts it on that device.")) };
                if what == "send" { self.path.clear(); }
                self.refresh();
            }
            _ => { self.note = Default::default(); self.refresh(); }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let sending = self.view["outbox"].as_array().is_some_and(|a| !a.is_empty());
        if self.stale || sending {
            if now - self.last > 2.0 && self.out.is_empty() { self.last = now; self.refresh(); }
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
        if dialog(ctx, "mesh-files", "Files between devices", |ui| self.body(ui)) { self.closed = true; }
    }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        if self.view.is_null() { say(ui, self.note.0, if self.note.1.is_empty() { "Loading." } else { &self.note.1 }); return; }
        muted(ui, "Send a file, a folder or a model straight to another of your devices. It starts once someone accepts it there, and each copy is checked against the original.");
        ui.add_space(SPACE[1]);
        let (devices, models) = (self.devices(), self.models());
        if self.view["on"] != json!(true) { say(ui, Status::Warn, "Send files and models is off. Turn it on in Settings, Mesh, on both devices."); }
        else if self.view["door"] == json!(false) { say(ui, Status::Warn, "Mesh access is off, so your other devices can't reach this one. Turn it on in Settings, Mesh."); }
        else if devices.is_empty() { say(ui, Status::Warn, "No linked device yet. Add one under Mesh devices in Settings, Mesh."); }
        else {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Send to").color(t.text));
                pick(ui, "mesh-files-to", &mut self.to, &devices);
            });
            heading(ui, "File or folder");
            ui.add_enabled_ui(!self.busy, |ui| {
                ui.horizontal(|ui| {
                    if button(ui, Kind::Secondary, None, "Choose file").clicked() { self.busy = true; self.out.push(post("pick", "/api/net-files/pick", json!({}))); }
                    if button(ui, Kind::Secondary, None, "Choose folder").clicked() { self.busy = true; self.out.push(post("pick", "/api/net-files/pick", json!({ "folder": true }))); }
                });
                ui.add(TextEdit::singleline(&mut self.path).hint_text("Or type its full path").desired_width(f32::INFINITY));
                ui.add_enabled_ui(!self.path.trim().is_empty(), |ui| if button(ui, Kind::Primary, None, "Send").clicked() { self.send(false); });
            });
            heading(ui, "Model");
            if models.is_empty() { muted(ui, "No model on this computer yet. A model file that isn't on your list can go with Choose file."); }
            else {
                ui.add_enabled_ui(!self.busy, |ui| ui.horizontal(|ui| {
                    pick(ui, "mesh-files-model", &mut self.model, &models);
                    if button(ui, Kind::Primary, None, "Send model").clicked() { self.send(true); }
                }));
            }
        }
        if !self.note.1.is_empty() { ui.add_space(SPACE[1]); say(ui, self.note.0, &self.note.1.clone()); }
        let list = |k: &str| self.view[k].as_array().cloned().unwrap_or_default();
        let (going, coming) = (list("outbox"), list("inbox"));
        if !going.is_empty() { heading(ui, "Sending"); }
        for o in &going {
            ui.label(RichText::new(format!("{} to {}", st(o, "title"), st(o, "to"))).color(t.text));
            let p = pct(o, "sent");
            let (s, word) = match o["state"].as_str() { Some("offered") => (Status::Warn, "Waiting for an answer".to_string()), Some("paused") => (Status::Warn, format!("Paused at {p}% of {}", size(num(o, "total")))), _ => (Status::Busy, format!("{p}% of {} sent", size(num(o, "total")))) };
            ui.horizontal(|ui| {
                badge(ui, s, &word);
                if button(ui, Kind::Ghost, None, "Stop sending").clicked() { self.out.push(post("act", "/api/net-files/stop", json!({ "id": o["id"], "side": "out" }))); }
            });
        }
        if !coming.is_empty() { heading(ui, "Receiving"); }
        for it in &coming {
            ui.label(RichText::new(format!("{} from {}", st(it, "title"), st(it, "from"))).color(t.text));
            progress(ui, it);
            ui.horizontal(|ui| {
                let n = self.out.len();
                if it["state"] == "asking" {
                    for (label, kind, yes) in [("Accept", Kind::Primary, true), ("Decline", Kind::Secondary, false)] {
                        if button(ui, kind, None, label).clicked() { self.out.push(post("act", "/api/net-files/answer", json!({ "id": it["id"], "yes": yes }))); }
                    }
                } else if it["state"] == "done" {
                    if button(ui, Kind::Ghost, None, "Remove from list").clicked() { self.out.push(post("act", "/api/net-files/forget", json!({ "id": it["id"] }))); }
                } else { copy_buttons(ui, it, &mut self.out); }
                for r in &mut self.out[n..] { r.what = "act".into(); }
            });
        }
    }
}

fn pick(ui: &mut Ui, id: &str, picked: &mut String, list: &[(String, String)]) {
    let shown = list.iter().find(|x| x.0 == *picked).or(list.first()).map(|x| x.1.clone()).unwrap_or_default();
    ComboBox::from_id_salt(id).selected_text(shown).width(300.0).show_ui(ui, |ui| for (v, name) in list { ui.selectable_value(picked, v.clone(), name); });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask() -> Value { json!({ "type": "net-file-ask", "id": "a1", "from": "Den", "kind": "file", "title": "holiday.zip", "total": 8_100_000_000u64, "count": 1, "files": [{ "name": "holiday.zip", "bytes": 8_100_000_000u64 }], "room": 412e9 }) }
    fn copy(state: &str, why: &str) -> Value { json!({ "type": "net-file", "id": "a1", "from": "Den", "kind": "file", "title": "holiday.zip", "state": state, "why": why, "total": 1000, "done": 999, "rate": 0, "where": "/home/x", "own": false, "gone": false }) }

    #[test]
    fn sizes_and_speed_read_plainly() {
        assert_eq!((size(8.1e9).as_str(), size(12e9).as_str(), size(50e6).as_str(), size(10.0).as_str()), ("8.1 GB", "12 GB", "50 MB", "1 KB"));
        let it = json!({ "state": "copying", "rate": 115e6, "total": 60e9, "done": 4.8e9 });
        assert_eq!(speed_line(&it), "115 MB/s (920 Mbit/s), about 8 minutes left");
        assert_eq!(state_of(&copy("copying", "")).2, "99% of 1 KB (1 KB done)");
        assert_eq!(speed_line(&copy("paused", "")), "");
    }

    #[test]
    fn an_offer_is_shown_once_and_becomes_its_progress() {
        let mut c = Cards::default();
        assert!(c.on_event(&ask()) && !c.on_event(&ask()), "a window that connects again is handed it again");
        c.accept("a1");
        assert_eq!((c.out[0].route.as_str(), &c.out[0].body), ("/api/net-files/answer", &json!({ "id": "a1", "yes": true })));
        c.on_event(&json!({ "type": "net-file-gone", "id": "a1" }));
        assert!(!c.is_empty(), "accepted: the card stays for its progress");
        c.answer("yes:a1", Ok((200, json!({ "ok": false, "error": "Not enough room" }))));
        assert_eq!(c.list[0].note, "Not enough room");
        c.on_event(&copy("copying", ""));
        assert!(c.list.len() == 1 && c.list[0].ask.is_none() && c.list[0].note.is_empty());
        // Hidden while it copies, back when it needs you.
        c.hidden.insert("a1".into());
        c.on_event(&copy("copying", ""));
        assert!(c.is_empty());
        c.on_event(&copy("paused", "The line to Den dropped."));
        assert!(!c.is_empty());
    }

    #[test]
    fn a_taken_back_or_declined_offer_goes_away() {
        let mut c = Cards::default();
        c.on_event(&ask());
        c.on_event(&json!({ "type": "net-file-gone", "id": "a1" }));
        assert!(c.is_empty());
        c.on_event(&ask());
        c.answer("no:a1", Ok((200, json!({ "ok": true }))));
        assert!(c.is_empty());
        c.on_event(&ask());
        c.answer("no:a1", Ok((200, json!({ "ok": false, "error": "That card is too old now." }))));
        assert!(c.is_empty(), "one that is too old can still be put away");
    }

    #[test]
    fn the_offer_says_when_there_is_no_room() {
        let mut a = ask();
        assert!(no_room(&a).is_none() && offer_lines(&a)[2].ends_with("412 GB free after it."));
        a["room"] = json!(3e9);
        assert!(no_room(&a).unwrap().ends_with("leave 3.0 GB."));
        a["room"] = json!(-1);
        assert!(no_room(&a).is_none(), "a drive that can't be read isn't called full");
    }

    #[test]
    fn the_panel_sends_to_the_first_device_unless_another_is_picked() {
        let mut p = MeshFiles::open();
        p.out.clear();
        p.answer("view", Ok((200, json!({ "on": true, "bobs": [{ "name": "Den", "address": "100.64.0.2:7777" }, { "name": "", "address": "100.64.0.3:7777" }], "brains": [{ "id": "m", "name": "M", "bytes": 5e9 }], "inbox": [], "outbox": [] }))));
        p.path = " \"/home/x/a.zip\" ".into();
        p.send(false);
        assert_eq!(p.out[0].body, json!({ "address": "100.64.0.2:7777", "file": "/home/x/a.zip" }));
        p.to = "100.64.0.3:7777".into();
        p.send(true);
        assert_eq!(p.out[1].body, json!({ "address": "100.64.0.3:7777", "brain": "m" }));
        p.answer("view", Ok((200, json!({ "on": true, "bobs": [], "inbox": [], "outbox": [] }))));
        assert_eq!(p.models().len(), 1, "a quick refresh keeps the models");
        p.answer("send", Ok((400, json!({ "ok": false, "error": "Den can't be reached." }))));
        assert!(!p.busy && p.note == (Status::Bad, "Den can't be reached.".into()));
    }
}
