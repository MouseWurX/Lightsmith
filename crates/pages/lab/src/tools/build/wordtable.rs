//! Train word table: the job card's own form in Make a brain (POST /api/lab/wordtable/plan after every change, Start
//! sends POST /api/lab/wordtable). Trains only Qwen 4's word-pair table on lessons, or on outside agent traces imported
//! first, and writes it into the stock GGUF. Below the form, the held-out jobs compare: two folders of result files,
//! stock and trained, read into one report (POST /api/lab/wordtable/compare). The method is the Models project's
//! recipe (crates/brain/src/lab_spec.rs, spec word-table-train; on this machine, spec word-table-1b: a student GGUF taught by
//! a teacher GGUF).
use super::spec_form;
use crate::kit::{self, Net};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Map, Value};

pub struct Table {
    /// Where it runs: a rented card from full weights (model 1), or this machine from two GGUFs (model 1b).
    pub local: bool,
    pub from: String,
    pub teacher_from: String,
    pub count_text: String,
    pub teacher_args: String,
    pub full: String,
    pub lessons: String,
    pub traces: String,
    pub teacher: bool,
    pub name: String,
    pub settings: Map<String, Value>,
    pub plan: Value,
    seq: u64,
    pub ask_unload: Vec<String>,
    pub msg: String,
    pub stock: String,
    pub trained: String,
    pub compared: Value,
}

impl Default for Table {
    fn default() -> Self {
        Table { local: false, from: String::new(), teacher_from: String::new(), count_text: String::new(), teacher_args: String::new(), full: String::new(), lessons: String::new(), traces: String::new(), teacher: true, name: String::new(), settings: Map::new(), plan: Value::Null, seq: 0, ask_unload: vec![], msg: String::new(), stock: String::new(), trained: String::new(), compared: Value::Null }
    }
}

impl Table {
    fn form(&self) -> Value {
        json!({ "mode": if self.local { "local" } else { "rented" }, "teacherFrom": self.teacher_from, "countText": self.count_text, "teacherArgs": self.teacher_args, "from": self.from, "full": self.full, "lessons": self.lessons, "traces": self.traces, "teacher": self.teacher, "name": self.name, "settings": self.settings })
    }

    pub fn replan(&mut self, net: &mut Net) {
        self.seq += 1;
        net.post(&format!("table-plan:{}", self.seq), "/api/lab/wordtable/plan", json!({ "form": self.form() }));
    }

    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("table-start", "/api/lab/wordtable", json!({ "form": self.form(), "unload": unload }));
    }

    /// Handles a reply meant for this form. Returns false when the tag isn't one of its own.
    pub fn reply(&mut self, tag: &str, r: &Result<Value, String>, net: &mut Net) -> bool {
        if let Some(n) = tag.strip_prefix("table-plan:") {
            if n.parse::<u64>().ok() == Some(self.seq) {
                self.plan = match r { Ok(v) => v.clone(), Err(e) => json!({ "problems": [e], "notes": [], "steps": [] }) };
            }
            return true;
        }
        if tag == "table-compare" {
            self.compared = match r { Ok(v) => v.clone(), Err(e) => json!({ "error": e }) };
            return true;
        }
        if tag != "table-start" { return false; }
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
        widgets::heading(ui, "Train word table");
        kit::muted(ui, "Trains only the word-pair table of a Qwen 4 model, with every other weight frozen, and writes it into a copy of the model file. The original file stays the way back.");
        spec_form::recipe_state(ui, &spec);
        kit::card(ui, |ui| {
            let brains: Vec<(String, String)> = kit::arr(lab, "brains").iter().map(|b| (kit::s(b, "id").to_string(), kit::s(b, "name").to_string())).collect();
            ui.horizontal(|ui| {
                ui.label("Runs on");
                if ui.radio_value(&mut self.local, false, "A rented card").changed() { changed = true; }
                if ui.radio_value(&mut self.local, true, "This machine").changed() { changed = true; }
            });
            ui.indent("table-mode", |ui| kit::muted(ui, if self.local {
                "A low-bit file is taught by the same model at more bits: rows of the word table that Latin text never reads are freed and filled with what the low-bit file lost. No full weights and no rented card."
            } else {
                "Trains the word table from the model's full weights on one rented card, then writes it into the stock file."
            }));
            ui.horizontal(|ui| {
                ui.label(if self.local { "Student" } else { "Stock file" });
                if kit::pick(ui, "table-from", &mut self.from, &brains, if brains.is_empty() { "No model yet" } else if self.local { "Choose the low-bit GGUF to teach" } else { "Choose the GGUF to write into" }) { changed = true; }
            });
            if self.local {
                ui.horizontal(|ui| {
                    ui.label("Teacher");
                    if kit::pick(ui, "table-teacher-from", &mut self.teacher_from, &brains, if brains.is_empty() { "No model yet" } else { "Choose the same model at more bits" }) { changed = true; }
                });
                ui.horizontal(|ui| {
                    ui.label("Count text");
                    if ui.add(egui::TextEdit::singleline(&mut self.count_text).desired_width(360.0).hint_text("Latin, code and math text, 200 MB or more")).lost_focus() { changed = true; }
                });
                ui.horizontal(|ui| {
                    ui.label("Teacher engine options");
                    if ui.add(egui::TextEdit::singleline(&mut self.teacher_args).desired_width(360.0).hint_text("Optional, such as --rpc for Mesh")).lost_focus() { changed = true; }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label("Full weights folder");
                    if ui.add(egui::TextEdit::singleline(&mut self.full).desired_width(360.0).hint_text("BF16 safetensors the stock file was made from")).lost_focus() { changed = true; }
                });
            }
            ui.horizontal(|ui| {
                ui.label("Traces folder");
                if ui.add(egui::TextEdit::singleline(&mut self.traces).desired_width(360.0).hint_text("Optional: outside agent traces to import as lessons")).lost_focus() { changed = true; }
            });
            if self.traces.trim().is_empty() {
                let sets = spec_form::lesson_sets(lab);
                ui.horizontal(|ui| {
                    ui.label("Lessons");
                    if kit::pick(ui, "table-lessons", &mut self.lessons, &sets, if sets.is_empty() { "No lesson set yet" } else { "Choose a lesson set" }) { changed = true; }
                });
            } else {
                if ui.checkbox(&mut self.teacher, "Teacher data").changed() { changed = true; }
                ui.indent("table-teacher", |ui| kit::muted(ui, "Long thinking is a warning, not a fail, because it is the teacher's style. Every other lesson rule stands."));
            }
            changed |= spec_form::settings(ui, "table", &spec, &mut self.settings);
            ui.horizontal(|ui| {
                ui.label("Name");
                if ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(60).desired_width(260.0).hint_text(kit::s(&self.plan, "name"))).lost_focus() { changed = true; }
            });
        });
        spec_form::plan_check(ui, &self.plan);
        let ready = self.plan.is_object() && kit::strs(&self.plan, "problems").is_empty() && !busy_lab;
        ui.add_space(SPACE[1]);
        if kit::act(ui, Kind::Primary, if busy_lab { "The Lab is busy" } else { "Start" }, !ready || net.busy("table-start")) { self.start(net, false); }
        match spec_form::unload_card(ui, &self.ask_unload, net.busy("table-start")) {
            Some(true) => self.start(net, true),
            Some(false) => self.ask_unload.clear(),
            None => {}
        }
        kit::error(ui, &self.msg);
        if changed { self.replan(net); }

        ui.add_space(SPACE[2]);
        widgets::heading(ui, "Held-out jobs: stock against trained");
        kit::muted(ui, "Point at two folders of held-out jobs result files, one file per round, from the tool-job runner. The report shows answers and bad tool calls side by side.");
        kit::card(ui, |ui| {
            ui.horizontal(|ui| { ui.label("Stock results"); ui.add(egui::TextEdit::singleline(&mut self.stock).desired_width(360.0)); });
            ui.horizontal(|ui| { ui.label("Trained results"); ui.add(egui::TextEdit::singleline(&mut self.trained).desired_width(360.0)); });
            let can = !self.stock.trim().is_empty() && !self.trained.trim().is_empty();
            if kit::act(ui, Kind::Ghost, "Compare", !can || net.busy("table-compare")) {
                net.post("table-compare", "/api/lab/wordtable/compare", json!({ "stock": self.stock.trim(), "trained": self.trained.trim() }));
            }
            kit::error(ui, kit::s(&self.compared, "error"));
            if self.compared.get("summary").is_some() { spec_form::report(ui, "table-compare", &self.compared); }
        });
    }
}
