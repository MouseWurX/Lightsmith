//! WickBook: the job card's own form in Make a brain (POST /api/lab/wickbook/plan after every change, Start sends
//! POST /api/lab/wickbook). The Models project's code-book squeeze, with one plain "Speed first" switch (off by
//! default) from the recipe's settings. Until Models' coder is in, the form shows and Start stays greyed with the
//! reason. The finished files get a model card (README.md) with the source model's real parameter count.
use super::spec_form;
use crate::kit::{self, Net};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Map, Value};

#[derive(Default)]
pub struct Book {
    pub from: String,
    pub name: String,
    pub lessons: String,
    pub settings: Map<String, Value>,
    /// The brain's last plan: `{ problems, notes, spec, steps, sizeGB, params, args }`.
    pub plan: Value,
    seq: u64,
    pub ask_unload: Vec<String>,
    pub msg: String,
}

impl Book {
    fn form(&self) -> Value {
        json!({ "from": self.from, "name": self.name, "lessons": self.lessons, "settings": self.settings })
    }

    pub fn replan(&mut self, net: &mut Net) {
        self.seq += 1;
        net.post(&format!("book-plan:{}", self.seq), "/api/lab/wickbook/plan", json!({ "form": self.form() }));
    }

    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("book-start", "/api/lab/wickbook", json!({ "form": self.form(), "unload": unload }));
    }

    /// Handles a reply meant for the WickBook form. Returns false when the tag isn't one of its own.
    pub fn reply(&mut self, tag: &str, r: &Result<Value, String>, net: &mut Net) -> bool {
        if let Some(n) = tag.strip_prefix("book-plan:") {
            if n.parse::<u64>().ok() == Some(self.seq) {
                self.plan = match r { Ok(v) => v.clone(), Err(e) => json!({ "problems": [e], "notes": [], "steps": [] }) };
            }
            return true;
        }
        if tag != "book-start" { return false; }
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
        widgets::heading(ui, "WickBook");
        kit::muted(ui, "Codes each part with small learned code books, a width for every 128-row tile under one exact size, and writes the packed WickBook file with a full-size preview.");
        spec_form::recipe_state(ui, &spec);
        kit::card(ui, |ui| {
            let full: Vec<(String, String)> = kit::arr(lab, "brains").iter().filter(|b| kit::b(&b["facts"], "fullSize")).map(|b| (kit::s(b, "id").to_string(), kit::s(b, "name").to_string())).collect();
            ui.horizontal(|ui| {
                ui.label("Start from");
                if kit::pick(ui, "book-from", &mut self.from, &full, if full.is_empty() { "No full-size model yet" } else { "Choose a full-size model" }) { changed = true; }
            });
            if full.is_empty() {
                ui.horizontal(|ui| {
                    kit::muted(ui, "WickBook starts from a full-size file (F16 or BF16).");
                    if kit::act(ui, Kind::Ghost, "Bring in a full-size model", false) { net.open = Some("fullsize"); }
                });
            }
            if kit::s(&spec, "lessons") != "none" {
                let sets = spec_form::lesson_sets(lab);
                ui.horizontal(|ui| {
                    ui.label("Measure on");
                    if kit::pick(ui, "book-lessons", &mut self.lessons, &sets, if sets.is_empty() { "No lesson set yet" } else { "Choose a lesson set" }) { changed = true; }
                    if sets.is_empty() && kit::act(ui, Kind::Ghost, "Open Datasets", false) { net.open = Some("datasets"); }
                });
            }
            changed |= spec_form::settings(ui, "book", &spec, &mut self.settings);
            ui.horizontal(|ui| {
                ui.label("Name");
                if ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(60).desired_width(260.0).hint_text(kit::s(&self.plan, "name"))).lost_focus() { changed = true; }
            });
        });
        spec_form::plan_check(ui, &self.plan);
        let ready = self.plan.is_object() && kit::strs(&self.plan, "problems").is_empty() && !busy_lab;
        ui.add_space(SPACE[1]);
        if kit::act(ui, Kind::Primary, if busy_lab { "The Lab is busy" } else { "Start" }, !ready || net.busy("book-start")) { self.start(net, false); }
        match spec_form::unload_card(ui, &self.ask_unload, net.busy("book-start")) {
            Some(true) => self.start(net, true),
            Some(false) => self.ask_unload.clear(),
            None => {}
        }
        kit::error(ui, &self.msg);
        if changed { self.replan(net); }
    }
}
