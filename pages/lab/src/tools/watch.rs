//! Activation monitor (Bob's Lab, Playground: fNRI, public/lab-watch.js with its viewer public/watch.js and the sums
//! in public/lab-watch-math.js). A scan of a model at work: the Lab asks it a few simple questions per skill on the
//! engine and records which experts every layer picked for every token (neuron groups for a dense model, or
//! attention heads on request). This tool picks the model and the skills, starts the scan, lists the scans made,
//! and opens one in the viewer below.
use crate::kit::{self, Group, Net, Tool};
use egui::RichText;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use serde_json::{json, Value};
use std::collections::HashSet;

pub mod draw;
pub mod math;
pub mod viewer;

use math::{LONG_NAME, NAME};
use viewer::Viewer;

#[derive(Default)]
pub struct Watch {
    /// `GET /api/lab/watch`: models, skills, choices.
    pub v: Value,
    /// `POST /api/lab/watch/view`: the picked model's scans and whether it can be scanned here.
    pub bv: Value,
    pub brain: String,
    /// Ticked skills; None until the first list arrives (then the non-extra skills).
    pub picked: Option<HashSet<String>>,
    pub per: u64,
    pub own_name: String,
    pub own_qs: String,
    pub msg: String,
    /// Names of the models that must be unloaded first, when the brain asked.
    pub ask_unload: Option<Vec<String>>,
    pub confirm_del: String,
    pub show_qs: bool,
    pub think: bool,
    /// "" (the model's own parts) or "heads".
    pub what: String,
    pub note: String,
    pub viewer: Option<Viewer>,
    pub view_err: String,
    opening: (String, String),
}

impl Watch {
    fn skills(&self) -> &[Value] { kit::arr(&self.v, "skills") }
    fn is_picked(&self, id: &str) -> bool { self.picked.as_ref().is_some_and(|p| p.contains(id)) }
    fn own_questions(&self) -> Vec<String> { self.own_qs.lines().map(str::trim).filter(|q| !q.is_empty()).map(str::to_string).collect() }

    /// Questions the scan will ask.
    pub fn count(&self) -> usize {
        if !self.v.is_object() { return 0; }
        let n = self.skills().iter().filter(|s| self.is_picked(kit::s(s, "id"))).count() * self.per as usize;
        let own = if self.own_name.trim().is_empty() { 0 } else { self.own_questions().len().min(kit::n(&self.v, "ownMax") as usize) };
        n + own
    }

    /// How many skills over the limit the picks are.
    pub fn over(&self) -> usize {
        let n = self.skills().iter().filter(|s| self.is_picked(kit::s(s, "id"))).count() + usize::from(!self.own_name.trim().is_empty() && !self.own_qs.trim().is_empty());
        let max = if kit::n(&self.v, "maxSkills") > 0.0 { kit::n(&self.v, "maxSkills") as usize } else { 16 };
        n.saturating_sub(max)
    }

    /// Picks a model and reads its scans (`POST /api/lab/watch/view { brain }`).
    pub fn pick_brain(&mut self, net: &mut Net, id: &str) {
        self.brain = id.to_string(); self.msg.clear(); self.ask_unload = None; self.bv = Value::Null;
        self.read_brain(net);
    }

    fn read_brain(&mut self, net: &mut Net) { if !self.brain.is_empty() { net.post("view", "/api/lab/watch/view", json!({ "brain": self.brain })); } }

    pub fn toggle_skill(&mut self, id: &str, on: bool) {
        let p = self.picked.get_or_insert_with(HashSet::new);
        if on { p.insert(id.to_string()); } else { p.remove(id); }
    }

    fn scan_body(&self) -> Value {
        let mut skills: Vec<String> = self.skills().iter().map(|s| kit::s(s, "id").to_string()).filter(|id| self.is_picked(id)).collect();
        // ticked skills not in the list (none normally) still go along, as Bob sends its whole set
        if let Some(p) = &self.picked { for id in p { if !skills.contains(id) { skills.push(id.clone()); } } }
        json!({ "brain": self.brain, "skills": skills, "per": self.per, "think": self.think, "what": self.what, "own": { "name": self.own_name, "questions": self.own_qs } })
    }

    /// Starts the scan: `POST /api/lab/watch/start`. `unload`: the person agreed to unload the chat model first.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        let mut body = self.scan_body(); body["unload"] = json!(unload);
        net.post("start", "/api/lab/watch/start", body);
    }

    /// Adds the scan to the Lab's job queue: `POST /api/lab/queue { add: { kind: "watch", body, label } }`.
    pub fn queue(&mut self, net: &mut Net) {
        self.msg.clear();
        let name = kit::arr(&self.v, "brains").iter().find(|b| kit::s(b, "id") == self.brain).map(|b| kit::s(b, "name").to_string()).unwrap_or_else(|| "a model".into());
        net.post("queue", "/api/lab/queue", json!({ "add": { "kind": "watch", "body": self.scan_body(), "label": format!("{} scan of {}", NAME, name) } }));
    }

    /// Deletes a scan for good: `POST /api/lab/watch/delete { brain, id }`.
    pub fn delete(&mut self, net: &mut Net, id: &str) {
        self.msg.clear(); self.confirm_del.clear();
        if self.viewer.as_ref().is_some_and(|v| v.src.1 == id) { self.viewer = None; }
        net.post("delete", "/api/lab/watch/delete", json!({ "brain": self.brain, "id": id }));
    }

    /// Opens a scan in the viewer: `POST /api/lab/watch/read { brain, id }`.
    pub fn open_scan(&mut self, net: &mut Net, id: &str) {
        self.view_err.clear();
        self.opening = (self.brain.clone(), id.to_string());
        net.post("read", "/api/lab/watch/read", json!({ "brain": self.brain, "id": id }));
    }

    fn brain_label(b: &Value) -> String {
        let layers = if kit::n(b, "engineLayers") > 0.0 { kit::n(b, "engineLayers") } else { kit::n(b, "layers") };
        format!("{} - {}, {} layers", kit::s(b, "name"), if kit::n(b, "experts") > 0.0 { format!("{} experts", kit::n(b, "experts")) } else { "dense: neuron groups".into() }, layers)
    }

    fn setup_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        let bv = self.bv.clone();
        if !kit::b(&bv["live"], "ok") {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| { ui.label(widgets::strong("Scan this model", BODY)); badge(ui, Status::Off, "Not available"); });
                kit::muted(ui, kit::s(&bv["live"], "why"));
            });
            return;
        }
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Skills to ask about", BODY));
            for s in self.skills().to_vec() {
                let id = kit::s(&s, "id").to_string();
                let mut on = self.is_picked(&id);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, kit::s(&s, "label")).changed() { self.toggle_skill(&id, on); }
                    if let Some(q) = kit::arr(&s, "questions").first().and_then(Value::as_str) { kit::muted(ui, &format!("For example: {}", q)); }
                });
            }
            if kit::act(ui, Kind::Ghost, if self.show_qs { "Hide the questions" } else { "Show every question" }, false) { self.show_qs = !self.show_qs; }
            if self.show_qs {
                for s in self.skills() {
                    ui.label(widgets::strong(kit::s(s, "label"), SMALL));
                    for (i, q) in kit::strs(s, "questions").iter().enumerate() { ui.label(RichText::new(format!("{}. {}", i + 1, q)).size(SMALL)); }
                }
            }
            widgets::divider(ui);
            let per: Vec<(String, String)> = kit::arr(&self.v, "perChoices").iter().map(|c| (kit::num_text(c), kit::num_text(c))).collect();
            let mut p = self.per.to_string();
            ui.horizontal(|ui| { ui.label("Questions per skill"); if kit::pick(ui, "watch-per", &mut p, &per, "4") { self.per = p.parse().unwrap_or(4); } });
            let what = vec![(String::new(), "The model's own parts: experts, or neuron groups for a dense model".to_string()), ("heads".to_string(), "Attention heads (any model)".to_string())];
            ui.horizontal(|ui| { ui.label("What to record"); kit::pick(ui, "watch-what", &mut self.what, &what, "The model's own parts"); });
            kit::muted(ui, "Attention heads are the parts of each layer that decide which earlier tokens to attend to. Every model has them, so this is the scan for a dense model when you want real parts rather than neuron groups. Neuron-group and head scans also record each layer's activity. Everything runs on this computer.");
            ui.checkbox(&mut self.think, "Let it reason first");
            kit::muted(ui, &format!("The model writes its reasoning before each answer, and the viewer marks it as its own part. Longer scans (about {} tokens each). Only reasoning models do.", kit::num_text(&self.v["wordsThink"])));
            kit::fold(ui, "watch-own", "Add a skill of your own", |ui| {
                ui.horizontal(|ui| { ui.label("Name"); ui.add(egui::TextEdit::singleline(&mut self.own_name).char_limit(40).hint_text("Cooking").desired_width(200.0)); });
                kit::muted(ui, &format!("Its questions, one per line (up to {})", kit::num_text(&self.v["ownMax"])));
                ui.add(egui::TextEdit::multiline(&mut self.own_qs).char_limit(2000).desired_rows(3).desired_width(f32::INFINITY));
            });
            let n = self.count(); let over = self.over();
            kit::muted(ui, &format!("{} question{}, about {} tokens of answer each. The model is loaded once and asked one question at a time, so this takes a few minutes, and it generates more slowly while reporting its experts. More questions give a steadier picture.",
                n, if n == 1 { "" } else { "s" }, kit::num_text(if self.think { &self.v["wordsThink"] } else { &self.v["words"] })));
            if let Some(names) = self.ask_unload.clone() {
                kit::card(ui, |ui| {
                    ui.label(widgets::strong("A model is loaded on the graphics card", BODY));
                    kit::muted(ui, &format!("{} is loaded. The scan needs the graphics card, so it is unloaded first; it loads again with your next chat.", names.join(", ")));
                    ui.horizontal(|ui| {
                        if kit::act(ui, Kind::Primary, "Unload and start", net.busy("start")) { self.start(net, true); }
                        if kit::act(ui, Kind::Ghost, "Not now", false) { self.ask_unload = None; }
                    });
                });
            }
            ui.horizontal(|ui| {
                let ready = n > 0 && over == 0;
                if kit::act(ui, Kind::Primary, "Start the scan", !ready || net.busy("start")) { self.start(net, false); }
                if kit::act(ui, Kind::Secondary, "Add to queue", !ready || net.busy("queue")) { self.queue(net); }
            });
            if over > 0 { kit::error(ui, &format!("A scan holds up to {} skills, so each keeps its own colour. Untick {}.", kit::num_text(&self.v["maxSkills"]), over)); }
            if !self.note.is_empty() { kit::muted(ui, &self.note); }
        });
    }

    fn scans_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        let recs = kit::arr(&self.bv, "recordings").to_vec();
        widgets::heading(ui, "Scans of this model");
        if recs.is_empty() { kit::muted(ui, "None yet."); return; }
        for r in recs {
            let id = kit::s(&r, "id").to_string();
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(kit::s(&r, "when"), BODY));
                    kit::muted(ui, &format!("{} questions, {} tokens. {}", kit::num_text(&r["clips"]), math::thousands(kit::n(&r, "words") as i128), kit::strs(&r, "skills").join(", ")));
                });
                let saw = kit::s(&r, "saw"); if !saw.is_empty() { kit::muted(ui, saw); }
                ui.horizontal(|ui| {
                    let open = self.viewer.as_ref().is_some_and(|v| v.src == (self.brain.clone(), id.clone()));
                    if kit::act(ui, Kind::Primary, if open { "Open again" } else { "Open in the viewer" }, net.busy("read")) { self.open_scan(net, &id); }
                    if kit::act(ui, Kind::Ghost, "Delete", false) { self.confirm_del = if self.confirm_del == id { String::new() } else { id.clone() }; }
                });
                if self.confirm_del == id {
                    ui.horizontal(|ui| {
                        ui.label("Delete this scan for good?");
                        if kit::act(ui, Kind::Danger, "Delete it", net.busy("delete")) { self.delete(net, &id); }
                        if kit::act(ui, Kind::Ghost, "Keep it", false) { self.confirm_del.clear(); }
                    });
                }
            });
        }
    }
}

impl Tool for Watch {
    fn id(&self) -> &'static str { "watch" }
    fn title(&self) -> &'static str { "Activation monitor" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "screen" }

    fn load(&mut self, net: &mut Net) { self.msg.clear(); net.get("list", "/api/lab/watch"); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if tag.starts_with("v-") { if let Some(v) = self.viewer.as_mut() { v.reply(tag, r, net); } return; }
        let r = kit::settle(r);
        match tag {
            "list" => match r {
                Ok(v) => {
                    if self.picked.is_none() { self.picked = Some(kit::arr(&v, "skills").iter().filter(|s| !kit::b(s, "extra")).map(|s| kit::s(s, "id").to_string()).collect()); }
                    if self.per == 0 { self.per = kit::n(&v, "per") as u64; }
                    let brains = kit::arr(&v, "brains");
                    if self.brain.is_empty() && brains.len() == 1 { self.brain = kit::s(&brains[0], "id").to_string(); }
                    self.v = v;
                    self.read_brain(net);
                }
                Err(e) => self.msg = e,
            },
            "view" => match r {
                Ok(v) => { if kit::s(&v, "brain") == self.brain { self.bv = v; } }
                Err(e) => self.msg = e,
            },
            "start" => match r {
                Ok(v) if kit::b(&v, "needUnload") => self.ask_unload = Some(kit::strs(&v, "names")),
                Ok(_) => { self.ask_unload = None; self.note = "The scan has started. It appears under Scans of this model when it is done.".into(); net.reload_lab = true; self.read_brain(net); }
                Err(e) => { self.msg = e; self.read_brain(net); }
            },
            "queue" => match r {
                Ok(_) => { self.note = "Added to the queue.".into(); net.reload_lab = true; }
                Err(e) => self.msg = e,
            },
            "delete" => { if let Err(e) = r { self.msg = e; } self.read_brain(net); }
            "read" => match r {
                Ok(j) => {
                    let brains: Vec<(String, String)> = kit::arr(&self.v, "brains").iter().map(|b| (kit::s(b, "id").to_string(), kit::s(b, "name").to_string())).collect();
                    match Viewer::open(self.opening.clone(), &j, brains) {
                        Ok(mut v) => { let (bv, all) = (self.bv.clone(), self.v.clone()); v.list_compare(net, &bv, &all); self.viewer = Some(v); }
                        Err(e) => self.view_err = format!("Could not open that recording: {}", e),
                    }
                }
                Err(e) => self.view_err = format!("Could not open that recording: {}", e),
            },
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A finished scan lands in the list: read the model's scans again when a Lab job ends.
        let kind = kit::s(ev, "type");
        let watch_done = kind == "lab" && kit::s(&ev["run"], "kind") == "watch" && !matches!(kit::s(&ev["run"], "state"), "running" | "");
        if (kind == "lab-done" || watch_done) && !self.brain.is_empty() && !net.busy("view") { self.read_brain(net); }
    }

    fn show(&mut self, ui: &mut egui::Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, &format!("{} ({}): a scan of a model at work. The Lab asks it a few questions per skill and records which experts every layer used for every token. Models without experts show their busiest neuron groups instead.", NAME, LONG_NAME));
        ui.add_space(SPACE[1]);
        if !self.v.is_object() {
            if net.busy("list") { badge(ui, Status::Busy, "Reading your models"); }
            kit::error(ui, &self.msg);
            return;
        }
        let brains = kit::arr(&self.v, "brains").to_vec();
        if brains.is_empty() { kit::muted(ui, "There is no model to scan yet. Download one from Models."); }
        else {
            let items: Vec<(String, String)> = brains.iter().map(|b| (kit::s(b, "id").to_string(), Self::brain_label(b))).collect();
            ui.horizontal(|ui| {
                ui.label("Model");
                let mut pick = self.brain.clone();
                if kit::pick(ui, "watch-brain", &mut pick, &items, "(pick one)") { self.pick_brain(net, &pick); }
                if net.busy("view") { badge(ui, Status::Busy, "Reading this model"); }
            });
        }
        for run in kit::arr(lab, "runs").iter().filter(|r| kit::s(r, "kind") == "watch" && kit::s(r, "state") == "running") { kit::run_row(ui, run); }
        if !self.brain.is_empty() && self.bv.is_object() {
            self.setup_ui(ui, net);
        }
        kit::error(ui, &self.msg);
        if !self.brain.is_empty() && self.bv.is_object() { self.scans_ui(ui, net); }
        kit::error(ui, &self.view_err);
        let mut close = false;
        if let Some(v) = self.viewer.as_mut() {
            ui.add_space(SPACE[3]);
            widgets::heading(ui, "Viewer");
            kit::card(ui, |ui| {
                if kit::act(ui, Kind::Ghost, "Close the viewer", false) { close = true; return; }
                v.show(ui, net);
            });
        }
        if close { self.viewer = None; }
    }
}
