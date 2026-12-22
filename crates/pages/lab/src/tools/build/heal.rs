//! Heal after a cut: the form under a finished build job (POST /api/lab/heal/plan after every change, Start sends
//! POST /api/lab/heal). The method's settings come from the Models project's recipe (crates/brain/src/lab_spec.rs); until
//! it is in, the form shows and Start stays greyed with the reason.
use super::spec_form;
use crate::kit::{self, Net};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Map, Value};

#[derive(Default)]
pub struct Heal {
    /// The build job being healed ("" when the form is closed).
    pub run: String,
    pub name: String,
    pub lessons: String,
    pub settings: Map<String, Value>,
    /// The brain's last plan: `{ problems, notes, spec, steps, name, out }`.
    pub plan: Value,
    seq: u64,
    pub ask_unload: Vec<String>,
    pub msg: String,
}

impl Heal {
    fn form(&self) -> Value { json!({ "name": self.name, "lessons": self.lessons, "settings": self.settings }) }

    /// Opens the form for build job `run`, or closes it when it is already open for that run.
    pub fn toggle(&mut self, net: &mut Net, run: &str) {
        if self.run == run { self.close(); return; }
        *self = Heal { run: run.to_string(), seq: self.seq, ..Default::default() };
        self.replan(net);
    }
    pub fn close(&mut self) { let seq = self.seq; *self = Heal { seq, ..Default::default() }; }

    pub fn replan(&mut self, net: &mut Net) {
        if self.run.is_empty() { return; }
        self.seq += 1;
        net.post(&format!("heal-plan:{}", self.seq), "/api/lab/heal/plan", json!({ "run": self.run, "form": self.form() }));
    }

    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("heal-start", "/api/lab/heal", json!({ "run": self.run, "form": self.form(), "unload": unload }));
    }

    /// Handles a reply meant for the heal form. Returns false when the tag isn't one of its own.
    pub fn reply(&mut self, tag: &str, r: &Result<Value, String>, net: &mut Net) -> bool {
        if let Some(n) = tag.strip_prefix("heal-plan:") {
            if n.parse::<u64>().ok() == Some(self.seq) {
                self.plan = match r { Ok(v) => v.clone(), Err(e) => json!({ "problems": [e], "notes": [], "steps": [] }) };
                if self.name.is_empty() { self.name = kit::s(&self.plan, "name").to_string(); }
            }
            return true;
        }
        if tag != "heal-start" { return false; }
        match r {
            Ok(v) if kit::b(v, "needUnload") => { self.ask_unload = kit::strs(v, "names"); if self.ask_unload.is_empty() { self.ask_unload.push("A model".into()); } }
            Ok(_) => { self.close(); net.reload_lab = true; }
            Err(e) => self.msg = e.clone(),
        }
        true
    }

    /// The form, drawn under its build job.
    pub fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, busy_lab: bool) {
        let spec = self.plan["spec"].clone();
        let mut changed = false;
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Heal after the cut", BODY));
            kit::muted(ui, "Tunes only the squeezed file's scales and norms toward the full model's next-word odds, then runs the Lab test on the healed file. The healed model is written beside this one.");
            spec_form::recipe_state(ui, &spec);
            let lessons = kit::s(&spec, "lessons");
            if lessons != "none" {
                let sets = spec_form::lesson_sets(lab);
                if sets.is_empty() {
                    ui.horizontal(|ui| {
                        kit::muted(ui, "Healing trains on a Lab lesson set, and there is none yet.");
                        if kit::act(ui, Kind::Ghost, "Open Datasets", false) { net.open = Some("datasets"); }
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Lessons");
                        if kit::pick(ui, "heal-lessons", &mut self.lessons, &sets, if lessons == "optional" { "None" } else { "Choose a lesson set" }) { changed = true; }
                    });
                    kit::muted(ui, "Sets marked never train are refused. Once the lesson filter is in, only the lessons it passed are used.");
                }
            }
            changed |= spec_form::settings(ui, "heal", &spec, &mut self.settings);
            ui.horizontal(|ui| {
                ui.label("Name for the healed model");
                if ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(60).desired_width(260.0)).lost_focus() { changed = true; }
            });
            let out = kit::s(&self.plan, "out");
            if !out.is_empty() { kit::muted(ui, &format!("Writes {}", out)); }
            ui.add_space(SPACE[1]);
            spec_form::plan_check(ui, &self.plan);
            let ready = self.plan.is_object() && kit::strs(&self.plan, "problems").is_empty() && !busy_lab;
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, if busy_lab { "The Lab is busy" } else { "Start heal" }, !ready || net.busy("heal-start")) { self.start(net, false); }
                if kit::act(ui, Kind::Ghost, "Cancel", false) { self.close(); }
            });
            match spec_form::unload_card(ui, &self.ask_unload, net.busy("heal-start")) {
                Some(true) => self.start(net, true),
                Some(false) => self.ask_unload.clear(),
                None => {}
            }
            kit::error(ui, &self.msg);
        });
        if changed { self.replan(net); }
    }
}
