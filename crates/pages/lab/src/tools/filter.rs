//! Dataset filter (Lightsmith only; Lab gap list items 7 to 9): scores every example of a dataset with the filter's
//! checks and shows passed, failed and not-scored counts; a review queue to mark examples right or wrong by hand; and
//! the guards: the never-train mark on a dataset, and examples that match a held-out test job (training refuses both).
//! POST /api/lab/filter, /api/lab/filter/mark and /api/lab/filter/never-train (crates/brain/src/lab_filter.rs).
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, heading, Kind, Status};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Examples per page.
pub const PAGE: usize = 20;

pub struct Filter {
    /// The `/api/lab/filter` answer: sets, checks, held-out count, and the open set scored.
    pub view: Value,
    pub set: String,
    /// "all", "passed", "failed", "unscored" or "unreviewed".
    pub show: String,
    pub from: usize,
    /// Reason typed for a wrong mark, by example key.
    pub why: HashMap<String, String>,
    pub never_why: String,
    pub msg: String,
}

impl Default for Filter {
    fn default() -> Self { Filter { view: Value::Null, set: String::new(), show: "unreviewed".into(), from: 0, why: HashMap::new(), never_why: String::new(), msg: String::new() } }
}

fn plural(n: u64, one: &str, many: &str) -> String { format!("{n} {}", if n == 1 { one } else { many }) }

impl Filter {
    /// Reads the sets, and the open set scored with the current view and page.
    pub fn refresh(&mut self, net: &mut Net) {
        let mut b = json!({ "show": self.show, "from": self.from, "limit": PAGE });
        if !self.set.is_empty() { b["id"] = json!(self.set); }
        net.post("view", "/api/lab/filter", b);
    }
    pub fn open(&mut self, net: &mut Net, id: &str) { self.set = id.to_string(); self.from = 0; self.msg.clear(); self.refresh(net); }
    pub fn set_show(&mut self, net: &mut Net, show: &str) { self.show = show.to_string(); self.from = 0; self.refresh(net); }
    pub fn page(&mut self, net: &mut Net, forward: bool) {
        let found = self.view["found"].as_u64().unwrap_or(0) as usize;
        self.from = if forward { (self.from + PAGE).min(found.saturating_sub(1) / PAGE * PAGE) } else { self.from.saturating_sub(PAGE) };
        self.refresh(net);
    }
    /// Marks one example "right", "wrong" or "clear" (POST /api/lab/filter/mark).
    pub fn mark(&mut self, net: &mut Net, key: &str, mark: &str) {
        self.msg.clear();
        let why = self.why.get(key).cloned().unwrap_or_default();
        net.post(&format!("mark:{key}"), "/api/lab/filter/mark", json!({ "id": self.set, "key": key, "mark": mark, "why": why }));
    }
    /// Marks the open dataset never train, or clears the mark.
    pub fn never_train(&mut self, net: &mut Net, on: bool) {
        self.msg.clear();
        net.post("never", "/api/lab/filter/never-train", json!({ "id": self.set, "on": on, "why": self.never_why.trim() }));
    }
    pub fn is_never(&self) -> bool { kit::b(&self.view["set"], "neverTrain") }

    fn counts(&self, ui: &mut Ui) {
        let c = &self.view["counts"];
        let n = |k: &str| c[k].as_u64().unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            badge(ui, Status::Ok, &format!("{} passed", n("passed")));
            badge(ui, Status::Bad, &format!("{} failed", n("failed")));
            badge(ui, Status::Off, &format!("{} not scored", n("unscored")));
            if n("heldOut") > 0 { badge(ui, Status::Warn, &format!("{} match held-out jobs", n("heldOut"))); }
            kit::muted(ui, &format!("of {}. Reviewed by hand: {} right, {} wrong.", plural(n("total"), "example", "examples"), n("right"), n("wrong")));
        });
    }

    fn checks(&self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            kit::muted(ui, "Checks:");
            for c in kit::arr(&self.view, "checks") {
                let r = if kit::b(c, "ready") { badge(ui, Status::Ok, kit::s(c, "label")) } else { badge(ui, Status::Off, &format!("{} (rule not added yet)", kit::s(c, "label"))) };
                if !kit::s(c, "note").is_empty() { r.on_hover_text(kit::s(c, "note")); }
            }
        });
        let held = self.view["heldOutJobs"].as_u64().unwrap_or(0);
        kit::muted(ui, &if held == 0 { format!("No held-out test jobs listed yet ({}), so nothing is checked against them.", kit::s(&self.view, "heldOutFile")) } else { format!("Checked against {}.", plural(held, "held-out test job", "held-out test jobs")) });
    }

    fn guard(&mut self, ui: &mut Ui, net: &mut Net) {
        kit::card(ui, |ui| {
            let on = self.is_never();
            ui.horizontal(|ui| {
                ui.label(widgets::strong("Never train", BODY));
                if on { badge(ui, Status::Warn, "On"); } else { badge(ui, Status::Off, "Off"); }
            });
            if on {
                let why = kit::s(&self.view["set"], "neverTrainWhy");
                kit::muted(ui, &format!("Training refuses this dataset. You can still view, test and export it.{}", if why.is_empty() { String::new() } else { format!(" Reason: {why}") }));
                if kit::act(ui, Kind::Secondary, "Allow training", net.busy("never")) { self.never_train(net, false); }
            } else {
                kit::muted(ui, "Mark a dataset you must never train on (for example, one found to be poisoned). Training refuses it until you clear the mark.");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.never_why).hint_text("Reason (optional)").desired_width(320.0));
                    if kit::act(ui, Kind::Secondary, "Mark never train", net.busy("never")) { self.never_train(net, true); }
                });
            }
        });
    }

    fn example(&mut self, ui: &mut Ui, net: &mut Net, l: &Value) {
        let key = kit::s(l, "key").to_string();
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                match kit::s(l, "state") { "passed" => badge(ui, Status::Ok, "Passed"), "failed" => badge(ui, Status::Bad, "Failed"), _ => badge(ui, Status::Off, "Not scored") };
                match kit::s(l, "mark") { "right" => { badge(ui, Status::Ok, "Marked right"); } "wrong" => { badge(ui, Status::Bad, "Marked wrong"); } _ => {} }
                let job = kit::s(l, "job"); if !job.is_empty() { kit::muted(ui, job); }
                kit::muted(ui, &key);
            });
            for r in kit::strs(l, "reasons") { kit::error(ui, &r); }
            ui.label(widgets::strong("Prompt", SMALL));
            ui.label(kit::s(l, "ask"));
            let tools = kit::arr(l, "tools").iter().filter_map(Value::as_str).collect::<Vec<_>>();
            if !tools.is_empty() { kit::muted(ui, &format!("Tool calls: {}", tools.join(", "))); }
            ui.label(widgets::strong("Response", SMALL));
            let a = kit::s(l, "answer");
            if a.is_empty() { kit::muted(ui, "(no text response)"); } else { ui.label(a); }
            ui.horizontal_wrapped(|ui| {
                let busy = net.busy(&format!("mark:{key}"));
                let mark = kit::s(l, "mark");
                if mark != "right" && kit::act(ui, Kind::Secondary, "Right", busy) { self.mark(net, &key, "right"); }
                if mark != "wrong" && kit::act(ui, Kind::Secondary, "Wrong", busy) { self.mark(net, &key, "wrong"); }
                if !mark.is_empty() && kit::act(ui, Kind::Ghost, "Clear mark", busy) { self.mark(net, &key, "clear"); }
                let why = self.why.entry(key.clone()).or_default();
                ui.add(egui::TextEdit::singleline(why).hint_text("Why it is wrong (optional)").desired_width(280.0));
            });
        });
    }
}

impl Tool for Filter {
    fn id(&self) -> &'static str { "filter" }
    fn title(&self) -> &'static str { "Dataset filter" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "check" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => self.view = v,
            ("view", Err(e)) => self.msg = e,
            ("never", Ok(_)) => { self.never_why.clear(); self.refresh(net); net.reload_lab = true; }
            (t, Ok(_)) if t.starts_with("mark:") => self.refresh(net),
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::title(ui, "Dataset filter", "Keep only good training examples. Each example is scored by the checks below; review examples by hand to mark them right or wrong. Training uses your marks and refuses datasets marked never train.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Loading..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let sets = kit::arr(&self.view, "sets").to_vec();
        if sets.is_empty() { kit::muted(ui, "No datasets yet. Make or add one in Datasets."); return; }
        let items: Vec<(String, String)> = sets.iter().map(|s| (kit::s(s, "id").to_string(), format!("{} ({}){}", kit::s(s, "name"), kit::num_text(&s["count"]), if kit::b(s, "neverTrain") { ", never train" } else { "" }))).collect();
        let mut pick = self.set.clone();
        ui.horizontal(|ui| {
            ui.label("Dataset");
            if kit::pick(ui, "filter-set", &mut pick, &items, "Pick a dataset") { self.open(net, &pick.clone()); }
            if button(ui, Kind::Ghost, None, "Refresh").clicked() { self.refresh(net); }
        });
        self.checks(ui);
        if self.set.is_empty() || self.view["set"].is_null() { kit::error(ui, &self.msg); return; }
        self.counts(ui);
        self.guard(ui, net);

        heading(ui, "Review by hand");
        let mut show = self.show.clone();
        let shows = [("unreviewed", "Not reviewed"), ("failed", "Failed"), ("unscored", "Not scored"), ("passed", "Passed"), ("all", "All")];
        ui.horizontal_wrapped(|ui| {
            for (id, label) in shows { ui.radio_value(&mut show, id.to_string(), label); }
        });
        if show != self.show { self.set_show(net, &show); }
        kit::muted(ui, "Your marks are saved as you go. Clean reads them: examples marked wrong move to the rejected side used for preference pairs.");
        kit::error(ui, &self.msg);
        let found = self.view["found"].as_u64().unwrap_or(0) as usize;
        let lessons = kit::arr(&self.view, "lessons").to_vec();
        if lessons.is_empty() { kit::muted(ui, "No examples in this view."); }
        for l in &lessons { self.example(ui, net, l); ui.add_space(SPACE[1]); }
        if found > PAGE {
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Ghost, "Previous", self.from == 0) { self.page(net, false); }
                kit::muted(ui, &format!("{} to {} of {}", self.from + 1, (self.from + PAGE).min(found), found));
                if kit::act(ui, Kind::Ghost, "Next", self.from + PAGE >= found) { self.page(net, true); }
            });
        }
    }
}
