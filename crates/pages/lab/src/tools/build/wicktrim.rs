//! WickTrim: the job card's own form in Make a brain (POST /api/lab/wicktrim/plan after every change, Start sends
//! POST /api/lab/wicktrim). One size budget, spent across expert cuts and bits per part by measured drift, written as
//! WQH files. The method comes from the Models project's recipe (crates/brain/src/lab_spec.rs); until it is in, the form
//! shows and Start stays greyed with the reason.
use super::spec_form;
use crate::kit::{self, Net};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Map, Value};

pub struct Wick {
    pub from: String,
    pub name: String,
    pub budget_gb: f64,
    pub against: String,
    pub cuts: bool,
    pub lessons: String,
    pub settings: Map<String, Value>,
    /// The brain's last plan: `{ problems, notes, spec, steps, sizeGB, experts, ... }`.
    pub plan: Value,
    seq: u64,
    pub ask_unload: Vec<String>,
    pub msg: String,
}

impl Default for Wick {
    fn default() -> Self {
        Wick { from: String::new(), name: String::new(), budget_gb: 0.0, against: "bf16".into(), cuts: true, lessons: String::new(), settings: Map::new(), plan: Value::Null, seq: 0, ask_unload: vec![], msg: String::new() }
    }
}

impl Wick {
    fn form(&self) -> Value {
        json!({ "from": self.from, "name": self.name, "budgetGB": self.budget_gb, "against": self.against, "cuts": self.cuts, "lessons": self.lessons, "settings": self.settings })
    }

    pub fn replan(&mut self, net: &mut Net) {
        self.seq += 1;
        net.post(&format!("wick-plan:{}", self.seq), "/api/lab/wicktrim/plan", json!({ "form": self.form() }));
    }

    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("wick-start", "/api/lab/wicktrim", json!({ "form": self.form(), "unload": unload }));
    }

    /// Handles a reply meant for the WickTrim form. Returns false when the tag isn't one of its own.
    pub fn reply(&mut self, tag: &str, r: &Result<Value, String>, net: &mut Net) -> bool {
        if let Some(n) = tag.strip_prefix("wick-plan:") {
            if n.parse::<u64>().ok() == Some(self.seq) {
                self.plan = match r { Ok(v) => v.clone(), Err(e) => json!({ "problems": [e], "notes": [], "steps": [] }) };
                // A new model: start the budget at half its size.
                let size = kit::n(&self.plan, "sizeGB");
                if size > 0.0 && (self.budget_gb <= 0.0 || self.budget_gb >= size) { self.budget_gb = (size * 5.0).round() / 10.0; self.replan(net); }
            }
            return true;
        }
        if tag != "wick-start" { return false; }
        match r {
            Ok(v) if kit::b(v, "needUnload") => { self.ask_unload = kit::strs(v, "names"); if self.ask_unload.is_empty() { self.ask_unload.push("A model".into()); } }
            Ok(_) => { self.ask_unload.clear(); net.reload_lab = true; }
            Err(e) => self.msg = e.clone(),
        }
        true
    }

    pub fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, busy_lab: bool) {
        let spec = self.plan["spec"].clone();
        let mut changed = false;
        widgets::heading(ui, "WickTrim");
        kit::muted(ui, "Give one size budget. WickTrim measures how much each part drifts when squeezed, then spends the budget on expert cuts and bits per part where it costs least, and writes WQH files.");
        spec_form::recipe_state(ui, &spec);
        kit::card(ui, |ui| {
            let full: Vec<(String, String)> = kit::arr(lab, "brains").iter().filter(|b| kit::b(&b["facts"], "fullSize")).map(|b| (kit::s(b, "id").to_string(), kit::s(b, "name").to_string())).collect();
            ui.horizontal(|ui| {
                ui.label("Start from");
                if kit::pick(ui, "wick-from", &mut self.from, &full, if full.is_empty() { "No full-size model yet" } else { "Choose a full-size model" }) { self.budget_gb = 0.0; changed = true; }
            });
            if full.is_empty() {
                ui.horizontal(|ui| {
                    kit::muted(ui, "WickTrim starts from a full-size file (F16 or BF16).");
                    if kit::act(ui, Kind::Ghost, "Bring in a full-size model", false) { net.open = Some("fullsize"); }
                });
            }
            let size = kit::n(&self.plan, "sizeGB");
            if size > 0.0 {
                ui.horizontal(|ui| {
                    ui.label("Size budget");
                    let hi = (size * 10.0).floor() / 10.0 - 0.1;
                    if ui.add(egui::Slider::new(&mut self.budget_gb, 0.5_f64.min(hi)..=hi.max(0.5)).step_by(0.1).suffix(" GB")).drag_stopped() { changed = true; }
                    kit::muted(ui, &format!("of {} GB, {:.0}%", kit::num_text(&self.plan["sizeGB"]), 100.0 * self.budget_gb / size));
                });
            }
            ui.horizontal(|ui| {
                ui.label("Measure drift against");
                let items = kit::pairs(kit::arr(&self.plan, "against_choices"));
                if kit::pick(ui, "wick-against", &mut self.against, &items, "The full-size file (BF16 or F16)") { changed = true; }
            });
            let moe = kit::n(&self.plan, "experts") > 0.0;
            ui.add_enabled_ui(moe || self.from.is_empty(), |ui| { if ui.checkbox(&mut self.cuts, "Allow expert cuts").changed() { changed = true; } });
            ui.indent("wick-cuts", |ui| kit::muted(ui, if moe || self.from.is_empty() { "Lets WickTrim drop experts where that drifts less than taking bits away." } else { "This is not a mixture-of-experts model, so only bits per part are chosen." }));
            if kit::s(&spec, "lessons") != "none" {
                let sets = spec_form::lesson_sets(lab);
                ui.horizontal(|ui| {
                    ui.label("Measure on");
                    if kit::pick(ui, "wick-lessons", &mut self.lessons, &sets, if sets.is_empty() { "No lesson set yet" } else { "Choose a lesson set" }) { changed = true; }
                    if sets.is_empty() && kit::act(ui, Kind::Ghost, "Open Datasets", false) { net.open = Some("datasets"); }
                });
            }
            changed |= spec_form::settings(ui, "wick", &spec, &mut self.settings);
            ui.horizontal(|ui| {
                ui.label("Name");
                if ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(60).desired_width(260.0).hint_text(kit::s(&self.plan, "name"))).lost_focus() { changed = true; }
            });
        });
        spec_form::plan_check(ui, &self.plan);
        let ready = self.plan.is_object() && kit::strs(&self.plan, "problems").is_empty() && !busy_lab;
        ui.add_space(SPACE[1]);
        if kit::act(ui, Kind::Primary, if busy_lab { "The Lab is busy" } else { "Start" }, !ready || net.busy("wick-start")) { self.start(net, false); }
        match spec_form::unload_card(ui, &self.ask_unload, net.busy("wick-start")) {
            Some(true) => self.start(net, true),
            Some(false) => self.ask_unload.clear(),
            None => {}
        }
        kit::error(ui, &self.msg);
        if changed { self.replan(net); }
    }
}
