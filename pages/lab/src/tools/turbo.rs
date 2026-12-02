//! Speculative decoding: Bob's Playground "Faster" page (public/lab-turbo.js). A draft model from the same family
//! (or the model's own multi-token prediction head) proposes a few tokens and the main model verifies them in one
//! pass. The run measures the same fixed prompt with speculative decoding off, then on at several draft lengths:
//! tokens a second, acceptance rate, and whether the output stayed identical (the check that it is lossless).
//! Routes: GET /api/lab/turbo, POST /api/lab/turbo/plan, /start, /use.
use super::ladder::common::{self, Watch};
use crate::kit::{self, arr, b, n, s, Group, Net, Tool};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

pub struct Turbo {
    /// The brain's `/api/lab/turbo` view.
    pub view: Value,
    /// The main model.
    pub from: String,
    /// "own" (its MTP head) or "draft".
    pub guesser: String,
    pub draft: String,
    /// Draft lengths to try.
    pub guess: Vec<u64>,
    /// "code" or "prose".
    pub prompt: String,
    pub plan: Value,
    /// Only the answer to the latest plan request is kept.
    plan_seq: u64,
    pub msg: String,
    pub used: String,
    pub unload: Option<Vec<String>>,
    /// Per shown result, the slider's index into its "on" rows.
    pub pick: HashMap<usize, usize>,
    watch: Watch,
}

impl Default for Turbo {
    fn default() -> Self {
        Turbo { view: Value::Null, from: String::new(), guesser: String::new(), draft: String::new(), guess: vec![2, 4, 8, 16], prompt: "code".into(), plan: Value::Null, plan_seq: 0, msg: String::new(), used: String::new(), unload: None, pick: HashMap::new(), watch: Watch::default() }
    }
}

/// A run row's label in standard terms ("Off", "Draft 4").
fn row_label(r: &Value) -> String { let g = n(r, "guess"); if g > 0.0 { format!("Draft {}", g as u64) } else { "Off".into() } }

impl Turbo {
    fn main(&self) -> Option<&Value> { arr(&self.view, "brains").iter().find(|x| s(x, "id") == self.from) }

    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/turbo"); }

    /// Picks the main model: its own MTP head when it has one, else the first draft that fits.
    pub fn select(&mut self, net: &mut Net, id: &str) {
        self.from = id.to_string();
        let m = self.main().cloned().unwrap_or(Value::Null);
        self.guesser = if b(&m, "mtp") { "own".into() } else { "draft".into() };
        self.draft = arr(&m, "drafts").iter().find(|d| b(d, "fits")).map(|d| s(d, "id").to_string()).unwrap_or_default();
        self.used.clear();
        self.replan(net);
    }

    /// Picks who drafts: "own", or "draft:<id>".
    pub fn set_guesser(&mut self, net: &mut Net, v: &str) {
        match v.strip_prefix("draft:") { Some(id) => { self.guesser = "draft".into(); self.draft = id.to_string(); } None => self.guesser = "own".into() }
        self.replan(net);
    }
    pub fn set_prompt(&mut self, net: &mut Net, p: &str) { self.prompt = p.to_string(); self.replan(net); }
    pub fn toggle_guess(&mut self, net: &mut Net, k: u64, on: bool) {
        if on { if !self.guess.contains(&k) { self.guess.push(k); } self.guess.sort_unstable(); } else { self.guess.retain(|x| *x != k); }
        self.replan(net);
    }

    pub fn replan(&mut self, net: &mut Net) {
        self.plan = Value::Null;
        if self.from.is_empty() { return; }
        self.plan_seq += 1;
        net.post(&format!("plan:{}", self.plan_seq), "/api/lab/turbo/plan", json!({ "brain": self.from, "guesser": self.guesser, "draft": self.draft, "guess": self.guess, "prompt": self.prompt }));
    }

    /// Starts the run; `unload` answers the GPU offer.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("start", "/api/lab/turbo/start", json!({ "brain": self.from, "guesser": self.guesser, "draft": self.draft, "guess": self.guess, "prompt": self.prompt, "unload": unload }));
    }

    /// Turns speculative decoding on for result `i`'s model, with its drafter and draft length `guess`.
    pub fn apply(&mut self, net: &mut Net, i: usize, guess: u64) {
        let Some(rec) = self.shown().get(i).cloned() else { return };
        let g = rec.get("guesser").cloned().unwrap_or(Value::Null);
        net.post("use", "/api/lab/turbo/use", json!({ "brain": rec.get("brain").map(|x| s(x, "id")).unwrap_or(""), "guesser": if b(&g, "own") { "own" } else { "draft" }, "draft": s(&g, "id"), "guess": guess }));
    }

    /// Turns speculative decoding off for the picked model.
    pub fn turn_off(&mut self, net: &mut Net) { net.post("use", "/api/lab/turbo/use", json!({ "brain": self.from, "off": true })); }

    pub fn not_now(&mut self) { self.unload = None; }
    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }

    /// Results for the picked model (all when none is picked).
    fn shown(&self) -> Vec<Value> { arr(&self.view, "runs").iter().filter(|r| self.from.is_empty() || r.get("brain").map(|x| s(x, "id")) == Some(self.from.as_str())).cloned().collect() }

    fn drafter(&mut self, ui: &mut Ui, net: &mut Net, m: &Value) {
        let name = s(m, "name");
        ui.label(widgets::strong("Draft model", BODY));
        let mut pick = None;
        if b(m, "mtp") {
            ui.horizontal(|ui| {
                if ui.radio(self.guesser == "own", "Built-in MTP head").clicked() && self.guesser != "own" { pick = Some("own".to_string()); }
                kit::muted(ui, &format!("{} carries a multi-token prediction head, so nothing else needs to load.", name));
            });
        }
        let drafts = arr(m, "drafts");
        for d in drafts {
            let fits = b(d, "fits");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(fits, |ui| {
                    let on = self.guesser == "draft" && self.draft == s(d, "id");
                    if ui.radio(on, RichText::new(format!("{} ({} GB)", s(d, "name"), common::plain(n(d, "sizeGB"))))).clicked() && !on { pick = Some(format!("draft:{}", s(d, "id"))); }
                });
                let need = common::plain(n(d, "needGB"));
                kit::muted(ui, &if fits { format!("Both fit on the GPU (about {} GB).", need) } else { format!("Not enough room next to {}: both need about {} GB. Try a smaller draft or a smaller quantization of {} (the quantization ladder shows them).", name, need, name) });
            });
        }
        if drafts.is_empty() && !b(m, "mtp") {
            ui.label(format!("There is no smaller model from the {} family here to draft for it. The smallest model of the same family is the best draft model; download one first.", name));
        }
        if let Some(v) = pick { self.set_guesser(net, &v); }
    }

    fn result_view(&mut self, ui: &mut Ui, net: &mut Net, i: usize, rec: &Value) {
        let t = widgets::theme(ui);
        let rows = arr(rec, "rows");
        let on: Vec<&Value> = rows.iter().filter(|r| n(r, "guess") > 0.0).collect();
        let best = rec.get("best").map(|x| n(x, "guess")).unwrap_or(-1.0);
        let at = self.pick.get(&i).copied().unwrap_or_else(|| on.iter().position(|r| n(r, "guess") == best).unwrap_or(0)).min(on.len().saturating_sub(1));
        let off = rows.first();
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let g = rec.get("guesser").cloned().unwrap_or(Value::Null);
                let drafter = if b(&g, "own") { "built-in MTP head".to_string() } else { s(&g, "name").to_string() };
                ui.label(widgets::strong(&format!("{}, {} drafting", rec.get("brain").map(|x| s(x, "name")).unwrap_or(""), drafter), SUBTITLE));
                kit::muted(ui, &format!("{} - {} prompt", s(rec, "when"), s(rec, "prompt")));
            });
            egui::Grid::new(format!("tb-t-{}", i)).striped(true).num_columns(4).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                for h in ["Speculative decoding", "Tokens/s", "Acceptance rate", "Output identical"] { ui.label(widgets::strong(h, SMALL)); }
                ui.end_row();
                for r in rows {
                    ui.label(RichText::new(row_label(r)).size(SMALL));
                    ui.label(RichText::new(common::cell(r.get("tps").unwrap_or(&Value::Null), "")).size(SMALL));
                    ui.label(RichText::new(common::cell(r.get("accept").unwrap_or(&Value::Null), "%")).size(SMALL));
                    ui.label(RichText::new(if b(r, "same") { "Yes" } else { "Some tokens differed" }).size(SMALL));
                    ui.end_row();
                }
            });
            let top = rows.iter().map(|r| n(r, "tps")).fold(1.0, f64::max);
            egui::Grid::new(format!("tb-bars-{}", i)).num_columns(2).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
                for r in rows { ui.label(RichText::new(row_label(r)).size(SMALL)); common::bar(ui, n(r, "tps") / top, 240.0, t.accent); ui.end_row(); }
            });
            let sel = on.get(at).copied();
            if on.len() > 1 {
                if let Some(sel) = sel {
                    let mut k = at;
                    ui.horizontal(|ui| {
                        ui.label(format!("Draft length: {} tokens ahead", n(sel, "guess") as u64));
                        if ui.add(egui::Slider::new(&mut k, 0..=on.len() - 1).show_value(false)).changed() { self.pick.insert(i, k); }
                    });
                    ui.label(RichText::new(format!(
                        "At {} tokens ahead the main model accepted {} of the draft tokens and generated {} tokens/s ({} with speculative decoding off). Longer drafts are cheap to verify but more of them are rejected, so each pair has a best length.",
                        n(sel, "guess") as u64, common::cell(sel.get("accept").unwrap_or(&Value::Null), "%"), common::cell(sel.get("tps").unwrap_or(&Value::Null), ""),
                        off.map(|o| common::cell(o.get("tps").unwrap_or(&Value::Null), "")).unwrap_or_else(|| "-".into()))).size(SMALL));
                }
            }
            let saw = s(rec, "saw");
            if !saw.is_empty() { ui.label(RichText::new(format!("Summary: {}", saw)).size(BODY)); }
            let g = sel.map(|x| n(x, "guess") as u64).filter(|g| *g > 0).unwrap_or(8);
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, "Apply to model settings", net.busy("use")) { self.apply(net, i, g); }
            });
        });
    }
}

impl Tool for Turbo {
    fn id(&self) -> &'static str { "turbo" }
    fn title(&self) -> &'static str { "Speculative decoding" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "timer" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "view" => match r { Ok(v) => self.view = v, Err(e) => self.msg = e },
            t if t.strip_prefix("plan:").and_then(|x| x.parse::<u64>().ok()) == Some(self.plan_seq) => self.plan = match r { Ok(v) => v, Err(e) => json!({ "problems": [e], "notes": [] }) },
            "use" => match r { Ok(v) => { self.used = s(&v, "line").to_string(); self.reload(net); } Err(e) => self.used = e },
            "start" => {
                match r { Ok(v) => self.unload = common::need_unload(&v), Err(e) => self.msg = e }
                self.reload(net);
                net.reload_lab = true;
            }
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.watch.finished(lab, &["turbo"]) { self.reload(net); }
        kit::title(ui, "Speculative decoding", "A draft model proposes the next few tokens and the main model verifies them all in one pass. Accepted tokens are free speed; the output is exactly what the main model would generate alone.");
        if common::runs(ui, lab, &["turbo"], net.busy("stop")) { self.stop(net); }
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let models = arr(&self.view, "brains").to_vec();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Main model", BODY));
            if models.is_empty() { crate::kit::get_models(ui, net, "There are no models here yet. Download one first."); }
            let mut pick = None;
            for x in &models {
                ui.horizontal(|ui| {
                    if ui.radio(self.from == s(x, "id"), RichText::new(s(x, "name")).size(BODY)).clicked() && self.from != s(x, "id") { pick = Some(s(x, "id").to_string()); }
                    let fit = arr(x, "drafts").iter().filter(|d| b(d, "fits")).count();
                    let extra = if b(x, "mtp") { ", built-in MTP head".to_string() } else if fit > 0 { format!(", {} draft model{} fit next to it", fit, if fit == 1 { "" } else { "s" }) } else { String::new() };
                    kit::muted(ui, &format!("{} GB{}", common::plain(n(x, "sizeGB")), extra));
                    if x.get("saved").map(|v| b(v, "on")).unwrap_or(false) { widgets::badge(ui, widgets::Status::Ok, "On in settings"); }
                });
            }
            if let Some(id) = pick { self.select(net, &id); }
        });
        ui.add_space(SPACE[1]);
        if let Some(m) = self.main().cloned() {
            kit::card(ui, |ui| {
                self.drafter(ui, net, &m);
                ui.add_space(SPACE[1]);
                ui.label(widgets::strong("Draft lengths to try", BODY));
                let lens: Vec<u64> = arr(&self.view, "guess").iter().filter_map(Value::as_u64).collect();
                let mut flip = None;
                ui.horizontal_wrapped(|ui| {
                    for k in lens { let mut on = self.guess.contains(&k); if ui.checkbox(&mut on, format!("{} tokens", k)).changed() { flip = Some((k, on)); } }
                });
                if let Some((k, on)) = flip { self.toggle_guess(net, k, on); }
                ui.label(widgets::strong("Test prompt", BODY));
                let mut pp = None;
                ui.horizontal(|ui| {
                    for (id, label) in [("code", "Code generation"), ("prose", "Plain explanation")] {
                        if ui.radio(self.prompt == id, label).clicked() && self.prompt != id { pp = Some(id); }
                    }
                });
                if let Some(p) = pp { self.set_prompt(net, p); }
                kit::muted(ui, "Speculative decoding helps most on code and plain writing, least on creative writing at a high temperature, and not at all if the draft model does not fit next to the main one.");
                common::plan_status(ui, &self.plan, "Ready. The model is loaded once per run, so this takes a few minutes.");
                if let Some(names) = self.unload.clone() {
                    if let Some(go) = common::unload_offer(ui, &names, net.busy("start")) { if go { self.start(net, true); } else { self.not_now(); } }
                }
                let busy = common::lab_busy(lab);
                ui.horizontal(|ui| {
                    if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Run it" }, !common::plan_ok(&self.plan) || busy || net.busy("start")) { self.start(net, false); }
                    if m.get("saved").map(|v| b(v, "on")).unwrap_or(false) && kit::act(ui, Kind::Secondary, "Turn off for this model", net.busy("use")) { self.turn_off(net); }
                });
            });
            ui.add_space(SPACE[1]);
        }
        kit::error(ui, &self.msg);
        if !self.used.is_empty() { ui.label(RichText::new(&self.used).size(SMALL)); }
        for (i, rec) in self.shown().iter().enumerate() { self.result_view(ui, net, i, rec); ui.add_space(SPACE[1]); }
    }
}
