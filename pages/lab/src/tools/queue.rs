//! Job queue (Bob's public/lab-queue.js and the queue part of public/lab.js): benchmarks, quantization ladders and
//! activation scans lined up to run one after another, with pause, reorder, remove and clear. All through
//! POST /api/lab/queue. The list comes from the `/api/lab` view, then from each answer and the brain's `lab-queue` event.
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, heading, Kind, Status};
use serde_json::{json, Value};

/// Bob's default benchmark packs for a new run (lab.js `ch.packs`).
pub const DEFAULT_PACKS: [&str; 6] = ["quiz", "reasoning", "sums", "rules", "tools", "code"];

#[derive(Default)]
pub struct Queue {
    /// The queue from the last answer or event; None until one arrives (the `/api/lab` view's `queue` is used then).
    pub queue: Option<Value>,
    pub msg: String,
    /// The add form: "challenge" or "ladder".
    pub kind: String,
    pub from: String,
    pub packs: Vec<String>,
    pub wobble: bool,
    pub types: Vec<String>,
    seeded: bool,
}

fn state_word(st: &str) -> (Status, &str) {
    match st { "waiting" => (Status::Warn, "Waiting"), "running" => (Status::Busy, "Running"), "done" => (Status::Ok, "Done"), "failed" => (Status::Bad, "Did not finish"), o => (Status::Off, o) }
}

impl Queue {
    fn send(&mut self, net: &mut Net, body: Value) { self.msg.clear(); net.post("q", "/api/lab/queue", body); }
    pub fn pause(&mut self, net: &mut Net, on: bool) { self.send(net, json!({ "pause": on })); }
    pub fn remove(&mut self, net: &mut Net, id: &str) { self.send(net, json!({ "remove": id })); }
    /// Move a waiting entry up (`by` = -1) or down (1).
    pub fn move_by(&mut self, net: &mut Net, id: &str, by: i64) { self.send(net, json!({ "move": id, "by": by })); }
    pub fn clear(&mut self, net: &mut Net) { self.send(net, json!({ "clear": true })); }
    /// Adds a job: the same request its own Start button sends, and a label for the list (lab-queue.js queueAdd).
    pub fn add(&mut self, net: &mut Net, kind: &str, body: Value, label: &str) {
        self.msg.clear();
        net.post("add", "/api/lab/queue", json!({ "add": { "kind": kind, "body": body, "label": label } }));
    }
    /// Adds what the form holds: benchmarks (as Benchmarks' Start sends them) or a quantization ladder.
    pub fn add_form(&mut self, net: &mut Net, lab: &Value) {
        let name = kit::arr(lab, "brains").iter().find(|b| kit::s(b, "id") == self.from).map(|b| kit::s(b, "name").to_string()).unwrap_or_else(|| "a model".into());
        if self.kind == "ladder" {
            let body = json!({ "from": self.from, "types": self.types });
            self.add(net, "ladder", body, &format!("Quantization ladder for {}", name));
        } else {
            let mut ch = json!({ "from": self.from, "packs": self.packs });
            if self.wobble { ch["wobble"] = json!(true); }
            if let Some(g) = lab.get("pro").and_then(|p| p.get("gen")).filter(|g| g.is_object()) { ch["gen"] = g.clone(); }
            self.add(net, "challenge", json!({ "challenge": ch }), &format!("Benchmarks for {}{}", name, if self.wobble { " (three runs)" } else { "" }));
        }
    }
    fn view<'a>(&'a self, lab: &'a Value) -> &'a Value { self.queue.as_ref().unwrap_or(&lab["queue"]) }

    fn form(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.kind.is_empty() { self.kind = "challenge".into(); }
        if !self.seeded {
            self.seeded = true;
            let have: Vec<String> = kit::pairs(kit::arr(lab, "packs")).into_iter().map(|(i, _)| i).collect();
            self.packs = DEFAULT_PACKS.iter().map(|s| s.to_string()).filter(|p| have.is_empty() || have.contains(p)).collect();
            if let Some(t) = kit::arr(lab, "types").first().and_then(Value::as_str) { self.types = vec![t.to_string()]; }
        }
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.kind, "challenge".to_string(), "Benchmarks");
                ui.radio_value(&mut self.kind, "ladder".to_string(), "Quantization ladder");
            });
            ui.horizontal(|ui| { ui.label("Model"); kit::pick(ui, "queue-from", &mut self.from, &kit::brains(lab), "(pick one)"); });
            let ok = if self.kind == "ladder" {
                let types: Vec<(String, String)> = kit::arr(lab, "types").iter().filter_map(Value::as_str).map(|t| (t.to_string(), t.to_string())).collect();
                kit::muted(ui, "Quantization types");
                kit::checks(ui, &types, &mut self.types);
                !self.from.is_empty() && !self.types.is_empty()
            } else {
                kit::muted(ui, "Benchmarks");
                kit::checks(ui, &kit::pairs(kit::arr(lab, "packs")), &mut self.packs);
                ui.checkbox(&mut self.wobble, "Three runs (shows the spread)");
                !self.from.is_empty() && !self.packs.is_empty()
            };
            kit::muted(ui, "The activation monitor adds its own scans from its page.");
            if ui.add_enabled_ui(ok && !net.busy("add"), |ui| button(ui, Kind::Primary, None, "Add to the queue").clicked()).inner { self.add_form(net, lab); }
        });
    }
}

impl Tool for Queue {
    fn id(&self) -> &'static str { "queue" }
    fn title(&self) -> &'static str { "Job queue" }
    fn group(&self) -> Group { Group::Home }
    fn icon(&self) -> &'static str { "hourglass" }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match kit::settle(r) {
            Ok(v) => { if v["queue"].is_object() { self.queue = Some(v["queue"].clone()); } if tag == "add" { net.reload_lab = true; } }
            Err(e) => self.msg = e,
        }
    }
    fn event(&mut self, ev: &Value, _net: &mut Net) {
        if kit::s(ev, "type") == "lab-queue" && ev["queue"].is_object() { self.queue = Some(ev["queue"].clone()); }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let q = self.view(lab).clone();
        let items = kit::arr(&q, "items");
        let waiting: Vec<&str> = items.iter().filter(|x| kit::s(x, "state") == "waiting").map(|x| kit::s(x, "id")).collect();
        let paused = kit::b(&q, "paused");
        kit::title(ui, "Job queue", "Runs one job after another while you are away. Each starts when the Lab is free and nobody is chatting, and unloads the chat model first.");
        ui.horizontal(|ui| {
            kit::muted(ui, &format!("{} waiting", waiting.len()));
            if paused { badge(ui, Status::Warn, "Paused"); }
        });
        kit::error(ui, &self.msg);
        let busy = net.busy("q");
        if items.is_empty() { kit::muted(ui, "The queue is empty. Add a job below, or with Add to the queue on a tool's page."); }
        for (i, x) in items.iter().enumerate() {
            let id = kit::s(x, "id").to_string();
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(&format!("{}. {}", i + 1, kit::s(x, "label")), BODY));
                    let (st, word) = state_word(kit::s(x, "state"));
                    badge(ui, st, word);
                    if kit::b(x, "idle") { kit::muted(ui, "waits until Bob is idle"); }
                });
                if !kit::s(x, "note").is_empty() { kit::muted(ui, kit::s(x, "note")); }
                if kit::s(x, "state") == "waiting" {
                    ui.horizontal(|ui| {
                        let first = waiting.first() == Some(&id.as_str());
                        let last = waiting.last() == Some(&id.as_str());
                        if ui.add_enabled_ui(!busy && !first, |ui| button(ui, Kind::Ghost, None, "Move up").clicked()).inner { self.move_by(net, &id, -1); }
                        if ui.add_enabled_ui(!busy && !last, |ui| button(ui, Kind::Ghost, None, "Move down").clicked()).inner { self.move_by(net, &id, 1); }
                        if kit::act(ui, Kind::Ghost, "Remove", busy) { self.remove(net, &id); }
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Secondary, if paused { "Resume" } else { "Pause the queue" }, busy) { self.pause(net, !paused); }
            if items.iter().any(|x| matches!(kit::s(x, "state"), "done" | "failed")) && kit::act(ui, Kind::Ghost, "Clear finished", busy) { self.clear(net); }
        });
        heading(ui, "Add a job");
        self.form(ui, net, lab);
        ui.add_space(SPACE[2]);
    }
}
