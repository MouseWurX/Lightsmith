//! Training protocol (Bob's public/lab-protocol.js): the order every Forge run follows, and its free steps here:
//! clean a dataset into a new version, make preference pairs, and sweep a running model's live expert settings per
//! target. The rented steps are the extra training methods of the Forge form. Nothing here rents or changes a model.
use crate::kit::{self, arr, b, s, strs, Group, Net, Tool};
use crate::tools::forge::ui;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Status};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The form every free step reads (Bob's `f`).
#[derive(Clone, Debug, PartialEq)]
pub struct ProtoForm { pub tool: String, pub set: String, pub review: String, pub light_weight: f64, pub kind: String, pub url: String, pub used: String, pub scales: String, pub sample: f64 }

impl Default for ProtoForm {
    fn default() -> Self {
        ProtoForm { tool: "clean".into(), set: String::new(), review: "v4".into(), light_weight: 0.5, kind: "bob".into(), url: "http://127.0.0.1:8090".into(), used: "-2,+2,+4".into(), scales: "0.8,1.2".into(), sample: 60.0 }
    }
}

impl ProtoForm {
    pub fn to_json(&self) -> Value {
        json!({ "tool": self.tool, "set": self.set, "review": self.review, "lightWeight": self.light_weight, "kind": self.kind, "url": self.url, "used": self.used, "scales": self.scales, "sample": self.sample })
    }
}

#[derive(Default)]
pub struct Protocol {
    /// `GET /api/lab/protocol`.
    pub pv: Value,
    pub msg: String,
    pub check: Value,
    pub f: ProtoForm,
    dirty: Option<Instant>,
    polled: Option<Instant>,
}

const TOOLS: [(&str, &str, &str); 3] = [
    ("clean", "Clean a dataset", "A new version without made-up tool calls or repeated questions; lessons the hand review marked wrong go to the rejected side."),
    ("pairs", "Make preference pairs", "Chosen and rejected answers from a set, for preference training (DPO, ORPO, KTO) on the Forge."),
    ("sweep", "Sweep a running model", "Try fewer or more experts per token and layers scaled up or down, live, and score every kind of lesson on its own."),
];

fn tool_name(t: &str) -> &str { TOOLS.iter().find(|x| x.0 == t).map(|x| x.1).unwrap_or(t) }
fn where_words(w: &str) -> &str { match w { "here" => "Here, free", "rented" => "Rented GPU", "both" => "Here, or a rented GPU", o => o } }

impl Protocol {
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/protocol"); }

    /// Checks the picked step (`/api/lab/protocol/check`).
    pub fn recheck(&mut self, net: &mut Net) {
        self.dirty = None; self.check = Value::Null;
        net.post("check", "/api/lab/protocol/check", json!({ "tool": self.f.tool, "form": self.f.to_json() }));
    }
    /// Runs the picked step here.
    pub fn run(&mut self, net: &mut Net) { self.msg.clear(); net.post("run", "/api/lab/protocol/run", json!({ "tool": self.f.tool, "form": self.f.to_json() })); }
    /// Stops the running step.
    pub fn stop(&mut self, net: &mut Net) { self.msg.clear(); net.post("stop", "/api/lab/protocol/stop", json!({})); }

    fn running(&self) -> bool { s(&self.pv["job"], "state") == "running" }

    fn tool_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let mut ch = false;
        ui::legend(ui, "Free steps, on this computer");
        let tools = self.pv["tools"].clone();
        for (v, l, h) in TOOLS {
            let have = b(&tools, v);
            let label = if have { l.to_string() } else { format!("{} (not in this copy's model-lab folder)", l) };
            ch |= ui::radio_on(ui, &mut self.f.tool, v, &label, h, have);
        }
        let sets = arr(&self.pv, "sets").to_vec();
        let items: Vec<(String, String)> = sets.iter().map(|x| (s(x, "id").to_string(), format!("{} - {} lessons{}", s(x, "name"), kit::num_text(&x["count"]), if b(x, "cleaned") { " - cleaned" } else { "" }))).collect();
        ui.horizontal(|ui| { ui.label("Dataset"); ch |= kit::pick(ui, "proto-set", &mut self.f.set, &items, "(no datasets yet)"); });
        match self.f.tool.as_str() {
            "clean" => {
                let mut on = self.f.review != "none";
                if ui::tick(ui, &mut on, "Use the hand review", "Lessons a person read and marked wrong.") { self.f.review = if on { "v4".into() } else { "none".into() }; ch = true; }
                ch |= ui::num_hint(ui, "Weight of chat, languages and formats when training the full model", &mut self.f.light_weight, 0.0, 2.0, 0.1, "The stock model already does these well. 1 is the same as the rest; healing after pruning always uses 1.");
            }
            "pairs" => {
                let kinds: Vec<(String, String)> = [("bob", "The Lab's own datasets"), ("style", "A style set (its own model)"), ("distill", "Another model's answers (distillation)")].iter().map(|(a, l)| (a.to_string(), l.to_string())).collect();
                ui.horizontal(|ui| { ui.label("Kind of set"); ch |= kit::pick(ui, "proto-kind", &mut self.f.kind, &kinds, ""); });
            }
            _ => {
                ch |= ui::text(ui, "Inference server address", &mut self.f.url, "", 40);
                kit::muted(ui, "The engine running the model to test, on this computer.");
                ch |= ui::text(ui, "Experts per token to try", &mut self.f.used, "", 60);
                kit::muted(ui, "Changes from the model's own count, like -2,+2,+4. Leave empty to skip.");
                ch |= ui::text(ui, "Scale layers up or down", &mut self.f.scales, "", 60);
                kit::muted(ui, "Each quarter of the layers, feed-forward and attention apart, like 0.8,1.2. Leave empty to skip.");
                ch |= ui::num_hint(ui, "Held-out chats per kind of lesson", &mut self.f.sample, 10.0, 200.0, 10.0, "More is steadier and slower.");
            }
        }
        if ch { self.dirty = Some(Instant::now()); }
        if !self.check.is_null() {
            kit::card(ui, |ui| {
                let probs = strs(&self.check, "problems");
                if probs.is_empty() { ui.label(widgets::strong("Ready.", BODY)); }
                ui::lines(ui, &probs, &strs(&self.check, "notes"));
            });
        }
        ui.horizontal(|ui| {
            let blocked = net.busy("run") || self.running() || !arr(&self.check, "problems").is_empty() || sets.is_empty();
            if ui::primary(ui, "Run it", !blocked) { self.run(net); }
            if self.running() && ui::danger(ui, "Stop it", !net.busy("stop")) { self.stop(net); }
            if ui::link(ui, "Refresh") { self.reload(net); }
        });
    }

    fn job_ui(&self, ui: &mut Ui) {
        let j = &self.pv["job"];
        if !j.is_object() { return; }
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                match s(j, "state") { "running" => badge(ui, Status::Busy, "Running"), "done" => badge(ui, Status::Ok, "Finished"), "failed" => badge(ui, Status::Bad, "Stopped with a problem"), "stopped" => badge(ui, Status::Off, "Stopped"), o => badge(ui, Status::Off, o) };
                ui.label(widgets::strong(tool_name(s(j, "tool")), BODY));
            });
            if !s(j, "message").is_empty() { ui.label(s(j, "message")); }
            let tail = strs(j, "tail");
            if !tail.is_empty() { ui::fold_open(ui, "proto-tail", "Last lines of its log", s(j, "state") == "failed", |ui| ui::pre(ui, "proto-tail-text", &tail.join("\n"), 240.0)); }
        });
    }

    fn results_ui(&self, ui: &mut Ui) {
        let cleaned: Vec<&Value> = arr(&self.pv, "sets").iter().filter(|x| !s(x, "changes").is_empty()).collect();
        if !cleaned.is_empty() {
            egui::CollapsingHeader::new(format!("Change lists of cleaned sets ({})", cleaned.len())).id_salt("proto-changes").show(ui, |ui| {
                for (i, x) in cleaned.iter().enumerate() { ui.label(widgets::strong(s(x, "name"), BODY)); ui::pre(ui, &format!("proto-ch-{}", i), s(x, "changes"), 200.0); }
            });
        }
        let pairs = arr(&self.pv, "pairs");
        if !pairs.is_empty() {
            egui::CollapsingHeader::new(format!("Pairs ready for the Forge ({})", pairs.len())).id_salt("proto-pairs").show(ui, |ui| {
                for x in pairs { ui.label(format!("{}: {} pairs, {} marked answers ({})", s(x, "id"), kit::num_text(&x["pairs"]), kit::num_text(&x["marked"]), s(x, "kind"))); }
            });
        }
        let sweeps = arr(&self.pv, "sweeps");
        if !sweeps.is_empty() {
            egui::CollapsingHeader::new(format!("Sweep reports ({})", sweeps.len())).id_salt("proto-sweeps").show(ui, |ui| {
                for (i, x) in sweeps.iter().enumerate() { ui.label(widgets::strong(s(x, "name"), BODY)); ui::pre(ui, &format!("proto-sw-{}", i), s(x, "text"), 240.0); }
            });
        }
    }
}

impl Tool for Protocol {
    fn id(&self) -> &'static str { "protocol" }
    fn title(&self) -> &'static str { "Training protocol" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "document" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "view" => match r {
                Ok(v) => {
                    if self.f.set.is_empty() { if let Some(x) = arr(&v, "sets").first() { self.f.set = s(x, "id").to_string(); } }
                    let first = self.pv.is_null();
                    self.pv = v;
                    if first && b(&self.pv, "found") { self.dirty = Some(Instant::now()); }
                }
                Err(e) => self.msg = e,
            },
            "check" => match r { Ok(v) => self.check = v, Err(e) => self.msg = e },
            "run" | "stop" => { if let Err(e) = r { self.msg = e; } self.reload(net); net.reload_lab = true; }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        if self.pv.is_null() { if self.msg.is_empty() { kit::muted(ui, "Loading..."); } else { kit::error(ui, &self.msg); } return; }
        if let Some(t) = self.dirty {
            let wait = Duration::from_millis(300);
            if t.elapsed() >= wait && !net.busy("check") { self.recheck(net); } else { ui.ctx().request_repaint_after(wait); }
        }
        if self.running() {
            let every = Duration::from_secs(3);
            if self.polled.is_none_or(|t| t.elapsed() >= every) && !net.busy("view") { self.polled = Some(Instant::now()); self.reload(net); }
            ui.ctx().request_repaint_after(every);
        }
        kit::title(ui, "Training protocol", "The order every run follows, with a benchmark after each step. Any step can be skipped. Nothing is pruned, trained or rented without your go, and a change to a model is tried live before it is baked in.");
        kit::card(ui, |ui| {
            for (i, st) in arr(&self.pv, "steps").iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(&format!("{}. {}", i + 1, ui::plain_words(s(st, "title"))), BODY));
                    kit::muted(ui, where_words(s(st, "where")));
                });
                ui.label(ui::plain_words(s(st, "what")));
            }
        });
        if b(&self.pv, "found") {
            kit::card(ui, |ui| self.tool_ui(ui, net));
            self.job_ui(ui);
            self.results_ui(ui);
        } else {
            let looked = strs(&self.pv, "looked");
            ui::para(ui, &format!("The Forge's tools were not found. They live in the model-lab folder of the source, and installs do not carry them.{}", if looked.is_empty() { String::new() } else { format!(" The Lab looked in {}. Put a copy of model-lab in one of them, or write its place in the brain's config.json as \"forgeDir\".", looked.join(", ")) }));
        }
        ui.horizontal(|ui| {
            kit::muted(ui, "Preference pairs and model surgery are used by the Forge form.");
            if ui::link(ui, "Open Forge") { net.open = Some("forge"); }
        });
        kit::error(ui, &self.msg.clone());
    }
}
