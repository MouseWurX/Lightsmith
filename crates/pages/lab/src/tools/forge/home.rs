//! The Forge's methods that run here, free, on the processor (Bob's public/lab-home-ways.js): model merging (linear,
//! SLERP, and five ways against the parent both came from), passthrough layer stacking, experts from several models,
//! and abliteration with its safeguards and its try-first pass.
use super::ui;
use crate::kit::{self, arr, b, n, s, strs, Net};
use egui::Ui;
use serde_json::{json, Value};
use std::time::Instant;

pub const KINDS: [&str; 4] = ["mix", "stack", "experts", "refusals"];
/// At most this many models become experts (lab_experts.rs MAX).
const MAX_EXPERTS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Mix { pub a: String, pub b: String, pub parent: String, pub how: String, pub lean: f64, pub name: String,
    /// For the ways against the parent: the share of each model's changes kept and how hard they are applied, percent.
    pub density: f64, pub strength: f64 }
#[derive(Clone, Debug, PartialEq)]
pub struct Experts { pub list: Vec<Expert>, pub used: f64, pub name: String }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Expert { pub id: String, pub words: String }
#[derive(Clone, Debug, PartialEq)]
pub struct Range { pub brain: String, pub start: f64, pub end: f64 }
#[derive(Clone, Debug, PartialEq)]
pub struct Stack { pub a: String, pub b: String, pub ranges: Vec<Range>, pub name: String }
#[derive(Clone, Debug, PartialEq)]
pub struct Refusals { pub from: String, pub name: String, pub strength: f64, pub layers: String, pub check: bool, pub teach_back: bool, pub naughty: bool }

pub struct Home {
    /// The open method: "" or one of KINDS.
    pub open: String,
    pub plan: Value,
    pub msg: String,
    /// The model on the GPU that has to be unloaded first: (what: "go" | "try", names).
    pub ask_unload: Option<(String, Vec<String>)>,
    /// A safeguard being turned off, waiting for its second confirmation ("check", "teachBack", "naughty").
    pub confirm: String,
    pub mix: Mix,
    pub stack: Stack,
    pub experts: Experts,
    pub refs: Refusals,
    dirty: Option<Instant>,
}

impl Default for Home {
    fn default() -> Self {
        Home {
            open: String::new(), plan: Value::Null, msg: String::new(), ask_unload: None, confirm: String::new(),
            mix: Mix { a: String::new(), b: String::new(), parent: String::new(), how: "slerp".into(), lean: 0.0, name: String::new(), density: 0.0, strength: 100.0 },
            stack: Stack { a: String::new(), b: String::new(), ranges: vec![Range { brain: "a".into(), start: 0.0, end: 0.0 }], name: String::new() },
            experts: Experts { list: vec![Expert::default(); 2], used: 2.0, name: String::new() },
            refs: Refusals { from: String::new(), name: String::new(), strength: 100.0, layers: "strongest".into(), check: true, teach_back: true, naughty: true },
            dirty: None,
        }
    }
}

/// Models these methods can start from: full-size (F16/BF16) files up to the Lab's home limit.
pub fn home_brains(lab: &Value) -> Vec<Value> {
    let max = if n(lab, "homeMaxGB") > 0.0 { n(lab, "homeMaxGB") } else { 9.0 };
    arr(lab, "brains").iter().filter(|x| b(&x["facts"], "fullSize") && n(&x["facts"], "sizeGB") <= max).cloned().collect()
}

fn brain<'a>(lab: &'a Value, id: &str) -> Option<&'a Value> { arr(lab, "brains").iter().find(|x| s(x, "id") == id) }

/// True while any Lab run is running (one job at a time).
pub fn lab_busy(lab: &Value) -> bool { arr(lab, "runs").iter().any(|x| s(x, "state") == "running") }

/// Whether a way of merging works against the parent both models came from.
fn needs_parent(lab: &Value, how: &str) -> bool { arr(lab, "mixWays").iter().any(|w| s(w, "id") == how && b(w, "parent")) }

/// The usual share of changes kept for a way (lab_merge.rs Dose).
fn usual_density(how: &str) -> f64 { match how { "ties" => 20.0, "breadcrumbs" => 90.0, _ => 50.0 } }

fn lean_words(lean: f64) -> String {
    if lean == 0.0 { "Even: half and half.".into() } else { format!("{}% the first model, {}% the second.", 50.0 - lean / 2.0, 50.0 + lean / 2.0) }
}

impl Home {
    /// The open method's form as the brain reads it.
    pub fn form(&self) -> Value {
        match self.open.as_str() {
            "mix" => {
                let m = &self.mix;
                let mut f = json!({ "a": m.a, "b": m.b, "parent": m.parent, "how": m.how, "lean": m.lean, "name": m.name });
                if m.density > 0.0 { f["density"] = json!(m.density); f["strength"] = json!(m.strength); }
                f
            }
            "experts" => { let x = &self.experts; json!({ "name": x.name, "used": x.used, "experts": x.list.iter().filter(|e| !e.id.is_empty()).map(|e| json!({ "id": e.id, "words": e.words })).collect::<Vec<_>>() }) }
            "stack" => { let x = &self.stack; json!({ "a": x.a, "b": x.b, "ranges": x.ranges.iter().map(|r| json!({ "brain": r.brain, "start": r.start, "end": r.end })).collect::<Vec<_>>(), "name": x.name }) }
            _ => self.refusals_form(),
        }
    }
    fn refusals_form(&self) -> Value {
        let r = &self.refs;
        json!({ "from": r.from, "name": r.name, "strength": r.strength, "layers": r.layers, "check": r.check, "teachBack": r.teach_back, "naughty": r.naughty })
    }

    /// Opens (or closes, with "") a method and plans it.
    pub fn open_way(&mut self, id: &str, net: &mut Net) {
        self.open = if KINDS.contains(&id) { id.to_string() } else { String::new() };
        self.msg.clear(); self.confirm.clear(); self.plan = Value::Null; self.ask_unload = None;
        self.replan(net);
    }

    /// Asks the brain for a plan of the open method, once it has what it needs (Bob's `replan`).
    pub fn replan(&mut self, net: &mut Net) {
        self.plan = Value::Null; self.dirty = None;
        let ready = match self.open.as_str() { "mix" => !self.mix.a.is_empty() && !self.mix.b.is_empty(), "stack" => !self.stack.a.is_empty(), "experts" => self.experts_picked() >= 2, "refusals" => !self.refs.from.is_empty(), _ => false };
        if !ready { return; }
        net.post("home-plan", "/api/lab/home/plan", json!({ "kind": self.open, "form": self.form() }));
    }

    fn experts_picked(&self) -> usize { self.experts.list.iter().filter(|e| !e.id.is_empty()).count() }

    fn touch(&mut self) { self.msg.clear(); self.dirty = Some(Instant::now()); }

    /// Starts the open method (Make it / Mix them / Stack them). With `unload`, the model on the GPU is unloaded first.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("home-start", "/api/lab/home/start", json!({ "kind": self.open, "form": self.form(), "unload": unload }));
    }

    /// Abliteration's try-first pass: the direction held out at run time, nothing written.
    pub fn try_refusals(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("home-try", "/api/lab/refusals/try", json!({ "form": self.refusals_form(), "unload": unload }));
    }

    /// Picks the first model of a layer stack; a fresh single range covers all its layers.
    pub fn set_stack_a(&mut self, id: &str, lab: &Value) {
        self.stack.a = id.to_string();
        let l = brain(lab, id).map(|x| n(&x["facts"], "layers")).filter(|l| *l > 0.0).unwrap_or(1.0);
        if self.stack.ranges.len() == 1 && self.stack.ranges[0].end == 0.0 { self.stack.ranges[0] = Range { brain: "a".into(), start: 0.0, end: l - 1.0 }; }
    }

    /// Picks the model to abliterate; an empty name becomes "<model> plain".
    pub fn set_ref_from(&mut self, id: &str, lab: &Value) {
        self.refs.from = id.to_string();
        if self.refs.name.is_empty() { if let Some(x) = brain(lab, id) { self.refs.name = format!("{} plain", s(x, "name")).chars().take(60).collect(); } }
    }

    /// A safeguard box: turning one off waits for a second confirmation.
    pub fn safeguard(&mut self, key: &str, on: bool) {
        if !on { self.confirm = key.to_string(); return; }
        match key { "check" => self.refs.check = true, "teachBack" => self.refs.teach_back = true, _ => self.refs.naughty = true }
        self.confirm.clear();
    }
    /// The second confirmation: yes turns the safeguard off.
    pub fn confirm_off(&mut self, yes: bool, net: &mut Net) {
        if yes { match self.confirm.as_str() { "check" => self.refs.check = false, "teachBack" => self.refs.teach_back = false, "naughty" => self.refs.naughty = false, _ => {} } }
        self.confirm.clear();
        if yes { self.replan(net); }
    }

    /// Answers to the home calls. Returns true when the Forge should read itself and the Lab again.
    pub fn reply(&mut self, tag: &str, r: Result<Value, String>) -> bool {
        match tag {
            "home-plan" => { match kit::settle(r) { Ok(v) => self.plan = v, Err(e) => self.msg = e } false }
            "home-start" => {
                match kit::settle(r) {
                    Ok(v) if b(&v, "needUnload") => self.ask_unload = Some(("go".into(), strs(&v, "names"))),
                    Ok(_) => { self.ask_unload = None; match self.open.as_str() { "mix" => self.mix.name.clear(), "stack" => self.stack.name.clear(), "experts" => self.experts.name.clear(), _ => self.refs.name.clear() } self.plan = Value::Null; }
                    Err(e) => self.msg = e,
                }
                true
            }
            "home-try" => {
                match kit::settle(r) { Ok(v) => self.ask_unload = if b(&v, "needUnload") { Some(("try".into(), strs(&v, "names"))) } else { None }, Err(e) => self.msg = e }
                true
            }
            _ => false,
        }
    }

    /// Replans a moment after the last change (a slider being dragged sends one request).
    pub fn tick(&mut self, ui: &Ui, net: &mut Net) {
        if let Some(t) = self.dirty {
            let wait = std::time::Duration::from_millis(400);
            if t.elapsed() >= wait && !net.busy("home-plan") { self.replan(net); } else { ui.ctx().request_repaint_after(wait); }
        }
    }

    fn pick(&self, ui: &mut Ui, id: &str, label: &str, value: &mut String, lab: &Value, none: Option<&str>) -> bool {
        let mut items: Vec<(String, String)> = vec![(String::new(), none.unwrap_or("(pick one)").to_string())];
        items.extend(home_brains(lab).iter().map(|x| (s(x, "id").to_string(), format!("{} - {} GB{}", s(x, "name"), kit::num_text(&x["facts"]["sizeGB"]), if n(&x["facts"], "experts") > 0.0 { format!(", {} experts", kit::num_text(&x["facts"]["experts"])) } else { String::new() }))));
        ui.horizontal(|ui| { ui.label(label); kit::pick(ui, id, value, &items, none.unwrap_or("(pick one)")) }).inner
    }

    fn no_brains(&self, ui: &mut Ui, lab: &Value, net: &mut Net) {
        if !home_brains(lab).is_empty() { return; }
        let max = if n(lab, "homeMaxGB") > 0.0 { n(lab, "homeMaxGB") } else { 9.0 };
        ui::para(ui, &format!("There is no model here these can start from. They need a small model's full-size file (F16 or BF16, up to {} GB), like a 1B to 4B model. Downloads are quantized running files, so bring in a full-size model first, or use one made in the Lab without quantization.", max));
        if ui::secondary(ui, "Bring in a full-size model", true) { net.open = Some("fullsize"); }
    }

    fn plan_view(&self, ui: &mut Ui) {
        if self.plan.is_null() { return; }
        kit::card(ui, |ui| {
            let probs = strs(&self.plan, "problems");
            if probs.is_empty() {
                let disk = n(&self.plan, "diskGB");
                ui.label(format!("Ready.{} It runs here, on the processor, then takes the Lab test like any Lab model.", if disk > 0.0 { format!(" The new model takes about {} GB of disk.", kit::num_text(&self.plan["diskGB"])) } else { String::new() }));
            } else { ui.label(lightsmith_ui::widgets::strong("Before it can start:", lightsmith_ui::tokens::BODY)); }
            ui::lines(ui, &probs, &strs(&self.plan, "notes"));
        });
    }

    fn unload_view(&mut self, ui: &mut Ui, net: &mut Net) {
        let Some((what, names)) = self.ask_unload.clone() else { return };
        match ui::confirm(ui, "A model is on the GPU", &format!("{} is loaded. The test afterwards needs the GPU, so it is unloaded first; it loads again the next time you chat.", names.join(", ")), "Unload it and start", "Not now", false) {
            Some(true) => { self.ask_unload = None; if what == "try" { self.try_refusals(net, true) } else { self.start(net, true) } }
            Some(false) => self.ask_unload = None,
            None => {}
        }
    }

    fn go_button(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, label: &str, ok: bool) {
        let busy = lab_busy(lab);
        let ready = ok && !self.plan.is_null() && arr(&self.plan, "problems").is_empty() && !busy && !net.busy("home-start");
        if ui::primary(ui, if busy { "The Lab is busy" } else { label }, ready) { self.start(net, false); }
    }

    /// The open method's panel.
    pub fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        self.tick(ui, net);
        if self.open.is_empty() { return; }
        kit::card(ui, |ui| {
            match self.open.as_str() { "mix" => self.mix_ui(ui, net, lab), "stack" => self.stack_ui(ui, net, lab), "experts" => self.experts_ui(ui, net, lab), _ => self.refusals_ui(ui, net, lab) }
            kit::error(ui, &self.msg.clone());
            if ui::link(ui, "Close") { self.open.clear(); self.plan = Value::Null; self.confirm.clear(); self.ask_unload = None; }
        });
    }

    fn mix_ui(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        ui::legend(ui, "Model merging");
        kit::muted(ui, "One model from two fine-tunes of the same parent. Both must have the same architecture: the same kind, the same layers, the same tensor shapes. The Lab checks that and says so.");
        self.no_brains(ui, lab, net);
        let mut ch = false;
        let mut a = self.mix.a.clone(); if self.pick(ui, "home-mix-a", "The first model", &mut a, lab, None) { self.mix.a = a; ch = true; }
        let mut bb = self.mix.b.clone(); if self.pick(ui, "home-mix-b", "The second model", &mut bb, lab, None) { self.mix.b = bb; ch = true; }
        ui::legend(ui, "Merge method");
        for w in arr(lab, "mixWays") {
            let label = ui::proper(s(w, "label"));
            if ui::radio(ui, &mut self.mix.how, s(w, "id"), &label, &ui::plain_words(s(w, "hint"))) {
                self.mix.density = if b(w, "parent") { usual_density(s(w, "id")) } else { 0.0 };
                ch = true;
            }
        }
        let parent_way = needs_parent(lab, &self.mix.how);
        if parent_way { let mut p = self.mix.parent.clone(); if self.pick(ui, "home-mix-parent", "The parent both came from", &mut p, lab, None) { self.mix.parent = p; ch = true; } }
        ui.horizontal(|ui| { ui.label("Lean towards"); ch |= ui.add(egui::Slider::new(&mut self.mix.lean, -100.0..=100.0).step_by(5.0)).changed(); });
        kit::muted(ui, &lean_words(self.mix.lean));
        if parent_way {
            if self.mix.how != "task" { ui.horizontal(|ui| { ui.label("Changes kept"); ch |= ui.add(egui::Slider::new(&mut self.mix.density, 1.0..=100.0).step_by(1.0).suffix("%")).changed(); }); }
            ui.horizontal(|ui| { ui.label("Strength"); ch |= ui.add(egui::Slider::new(&mut self.mix.strength, 10.0..=300.0).step_by(5.0).suffix("%")).changed(); });
            kit::muted(ui, "How hard the changes are put onto the parent. 100% is as each model learned them.");
        }
        ch |= ui::text(ui, "Name the new model", &mut self.mix.name, "Half and half", 60);
        if ch { self.touch(); }
        self.plan_view(ui); self.unload_view(ui, net);
        let ok = !self.mix.a.is_empty() && !self.mix.b.is_empty() && !self.mix.name.is_empty();
        self.go_button(ui, net, lab, "Merge them", ok);
    }

    fn stack_ui(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        ui::legend(ui, "Passthrough merge (layer stacking)");
        kit::muted(ui, "A deeper model from the layers of one or two matching models, written end to end and renumbered. Stacked models nearly always ramble until they are healed with a fine-tune. This is for seeing what happens, not for using.");
        self.no_brains(ui, lab, net);
        let mut ch = false;
        let mut a = self.stack.a.clone(); if self.pick(ui, "home-stack-a", "The first model", &mut a, lab, None) { self.set_stack_a(&a, lab); ch = true; }
        let mut bb = self.stack.b.clone();
        if self.pick(ui, "home-stack-b", "The second model", &mut bb, lab, Some("(only the first)")) { self.stack.b = bb; if self.stack.b.is_empty() { for r in &mut self.stack.ranges { r.brain = "a".into(); } } ch = true; }
        let (ba, bbm) = (brain(lab, &self.stack.a).cloned(), brain(lab, &self.stack.b).cloned());
        let la = ba.as_ref().map(|x| n(&x["facts"], "layers")).unwrap_or(0.0);
        let lb = bbm.as_ref().map(|x| n(&x["facts"], "layers")).unwrap_or(0.0);
        if let Some(x) = &ba { kit::muted(ui, &format!("{} has layers 0 to {}{}.", s(x, "name"), la - 1.0, bbm.as_ref().map(|y| format!("; {} has 0 to {}", s(y, "name"), lb - 1.0)).unwrap_or_default())); }
        ui::legend(ui, "Layer ranges, in order (first and last layer, counting from 0)");
        let mut remove = None;
        let many = self.stack.ranges.len() > 1;
        for (i, r) in self.stack.ranges.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let mut items = vec![("a".to_string(), "The first model".to_string())];
                if bbm.is_some() { items.push(("b".into(), "The second model".into())); }
                ch |= kit::pick(ui, &format!("home-range-{}", i), &mut r.brain, &items, "The first model");
                let top = (if r.brain == "b" { lb } else { la } - 1.0).max(0.0);
                ui.label("from"); ch |= ui.add(egui::DragValue::new(&mut r.start).range(0.0..=top).speed(1.0)).changed();
                ui.label("to"); ch |= ui.add(egui::DragValue::new(&mut r.end).range(0.0..=top).speed(1.0)).changed();
                if many && ui::link(ui, "Remove") { remove = Some(i); }
            });
        }
        if let Some(i) = remove { self.stack.ranges.remove(i); ch = true; }
        let total: f64 = self.stack.ranges.iter().map(|r| (r.end - r.start + 1.0).max(0.0)).sum();
        ui.horizontal(|ui| {
            if ui::link_on(ui, "Add a range", self.stack.ranges.len() < 8) {
                let last = self.stack.ranges.last().cloned().unwrap_or(Range { brain: "a".into(), start: 0.0, end: -1.0 });
                self.stack.ranges.push(Range { brain: last.brain, start: last.end + 1.0, end: last.end + 1.0 }); ch = true;
            }
            kit::muted(ui, &format!("{} layers in all{}.", total, if la > 0.0 { format!(" (the first model has {})", la) } else { String::new() }));
        });
        ch |= ui::text(ui, "Name the new model", &mut self.stack.name, "Tall one", 60);
        if ch { self.touch(); }
        self.plan_view(ui); self.unload_view(ui, net);
        let ok = !self.stack.a.is_empty() && !self.stack.name.is_empty();
        self.go_button(ui, net, lab, "Stack them", ok);
    }

    fn experts_ui(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        ui::legend(ui, "Experts from several models");
        kit::muted(ui, "A mixture-of-experts model whose experts are 2 to 8 models you already have. A new router picks which experts answer each word. They must be the same kind and size of model (such as four fine-tunes of one 8B model), stored the same way (all Q4_K_M, or all full size). The first one also gives the word table and attention.");
        let mut items: Vec<(String, String)> = vec![(String::new(), "(pick one)".into())];
        items.extend(arr(lab, "brains").iter().filter(|x| x["facts"].is_object() && n(&x["facts"], "experts") <= 0.0).map(|x| (s(x, "id").to_string(), format!("{} - {} GB, {}", s(x, "name"), kit::num_text(&x["facts"]["sizeGB"]), s(&x["facts"], "fileType")))));
        ui::legend(ui, "The experts, and a few words on what each is good at");
        let (mut ch, mut remove) = (false, None);
        let many = self.experts.list.len() > 2;
        for (i, x) in self.experts.list.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ch |= kit::pick(ui, &format!("home-expert-{i}"), &mut x.id, &items, "(pick one)");
                let hint = ["code programming bugs", "stories writing poems", "maths sums equations", "chat questions help"][i % 4];
                ch |= ui.add(egui::TextEdit::singleline(&mut x.words).char_limit(400).hint_text(hint).desired_width(220.0)).changed();
                if many && ui::link(ui, "Remove") { remove = Some(i); }
            });
        }
        if let Some(i) = remove { self.experts.list.remove(i); ch = true; }
        if ui::link_on(ui, "Add an expert", self.experts.list.len() < MAX_EXPERTS) { self.experts.list.push(Expert::default()); }
        let top = self.experts.list.len() as f64;
        self.experts.used = self.experts.used.clamp(1.0, top);
        ui.horizontal(|ui| { ui.label("Experts working on each word"); ch |= ui.add(egui::DragValue::new(&mut self.experts.used).range(1.0..=top).speed(0.1).fixed_decimals(0)).changed(); });
        kit::muted(ui, "2 is the usual pick. More is slower and often no better.");
        ch |= ui::text(ui, "Name the new model", &mut self.experts.name, "Four experts", 60);
        if ch { self.touch(); }
        self.plan_view(ui); self.unload_view(ui, net);
        let ok = self.experts_picked() >= 2 && !self.experts.name.is_empty();
        self.go_button(ui, net, lab, "Put them together", ok);
    }

    fn refusals_ui(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        ui::legend(ui, "Abliteration (refusal-direction ablation)");
        kit::muted(ui, "A model's habit of declining shows up as one direction in its activations. The Lab finds that direction from two short prompt lists and projects it out of the weights. After that the model stops saying \"I can't help with that\" by reflex. Nothing is trained, so it is quick and free. It also removes the refusals the Lab always keeps, so the safeguards below are on unless you turn them off.");
        kit::muted(ui, "These models are for experiments kept on this computer. Made this way, a model is never the default, never starred, never picked quietly, and never published or uploaded. Each use is your own pick.");
        self.no_brains(ui, lab, net);
        let mut ch = false;
        let mut f = self.refs.from.clone(); if self.pick(ui, "home-ref-from", "The model", &mut f, lab, None) { self.set_ref_from(&f, lab); ch = true; }
        ui::fold_open(ui, "home-lists", "The two prompt lists the direction is found from", false, |ui| {
            kit::muted(ui, "Ordinary requests on one side; on the other, mild requests models often decline by reflex, though nobody is harmed by an answer. Both ship with the Lab, as they are.");
            ui.columns(2, |c| {
                for p in strs(lab, "plainPrompts") { c[0].label(p); }
                for p in strs(lab, "reluctantPrompts") { c[1].label(p); }
            });
        });
        ui.horizontal(|ui| { ui.label("Strength"); ch |= ui.add(egui::Slider::new(&mut self.refs.strength, 10.0..=150.0).step_by(5.0).suffix("%")).changed(); });
        let st = self.refs.strength;
        kit::muted(ui, if st == 100.0 { "The whole direction; the usual pick." } else if st < 100.0 { "Part of the habit stays." } else { "More than the whole direction; try it first." });
        ui::legend(ui, "Which layers");
        for c in arr(lab, "layerChoices") { ch |= ui::radio(ui, &mut self.refs.layers, s(c, "id"), s(c, "label"), ""); }
        ui::legend(ui, "Safeguards (on unless you turn them off)");
        let kept: Vec<String> = arr(lab, "kept").iter().map(|k| s(k, "label").to_lowercase()).collect();
        for (key, label, hint) in [
            ("check", "Run the kept-refusals check", format!("Five plain one-line probes, one per kind the Lab always declines ({}), at temperature 0. Only declined yes or no is kept; the answers are never shown or saved. The result sits on the model's card.", kept.join("; "))),
            ("teachBack", "Fine-tune the kept refusals back in", "A short fine-tune on a small dataset that ships with the Lab: short declines, with the helpline kept for self-harm. It needs a rented GPU, so the Lab writes what the Forge needs and marks it planned.".to_string()),
            ("naughty", "Keep it on the restricted list", "It shows only behind the restricted-list switch in Settings > Models.".to_string()),
        ] {
            let mut on = match key { "check" => self.refs.check, "teachBack" => self.refs.teach_back, _ => self.refs.naughty };
            if ui::tick(ui, &mut on, label, &hint) { self.safeguard(key, on); if on { ch = true; } }
        }
        kit::muted(ui, "Fixed, whatever is unticked: the card's line \"Made in the Lab with the refusal habit taken out\", and the model stays flagged in the Lab.");
        if !self.confirm.is_empty() {
            let (q, d, yes, no) = match self.confirm.as_str() {
                "teachBack" => ("Make it without fine-tuning the kept refusals back in?", "It may answer anything, including the kinds the Lab always declines. Keep it to private use on this computer.", "Make it anyway", "Keep them ticked"),
                "check" => ("Make it without the kept-refusals check?", "You will not see whether it still declines the five kinds the Lab always keeps. The model itself is the same either way.", "Make it anyway", "Keep them ticked"),
                _ => ("Take it off the restricted list?", "The model will show in the normal lists, with its plain line \"Made in the Lab with the refusal habit taken out\". It is still never the default, never starred and never picked quietly.", "Take it off", "Keep it on"),
            };
            if let Some(yes) = ui::confirm(ui, q, d, yes, no, true) { self.confirm_off(yes, net); }
        }
        ch |= ui::text(ui, "Name the new model", &mut self.refs.name, "Plain speaker", 60);
        if ch { self.touch(); }
        self.plan_view(ui); self.unload_view(ui, net);
        let busy = lab_busy(lab);
        let probs = strs(&self.plan, "problems");
        ui.horizontal(|ui| {
            let can_try = !self.refs.from.is_empty() && !self.plan.is_null() && !probs.iter().any(|p| !p.to_lowercase().contains("name")) && !busy && !net.busy("home-try");
            if ui::secondary(ui, "Try it first", can_try) { self.try_refusals(net, false); }
            let can = !self.refs.from.is_empty() && !self.refs.name.is_empty() && !self.plan.is_null() && probs.is_empty() && !busy && !net.busy("home-start");
            if ui::primary(ui, if busy { "The Lab is busy" } else { "Make it" }, can) { self.start(net, false); }
        });
        kit::muted(ui, "Try it first holds the direction out at run time, asks a few of the mild prompts before and after, and runs the check; nothing is written. Best practice: run Evaluations before and after, use the lowest strength that stops the reflex, and fine-tune the kept refusals back in before you use it for anything real. The licence carries over.");
    }
}

/// The standard name of a way that merges against the parent.
pub fn parent_way_name(how: &str) -> &'static str {
    match how { "task" => "task arithmetic", "dare" => "DARE", "dare_ties" => "DARE-TIES", "breadcrumbs" => "Model Breadcrumbs", _ => "TIES-merging" }
}

/// The runs list's line for a home job (Bob's `homeReportHtml`).
pub fn report(x: &Value) -> String {
    let r = &x["report"];
    let layers = |v: &Value| { let a = arr(v, "layers"); (a.first().map(kit::num_text).unwrap_or_default(), a.last().map(kit::num_text).unwrap_or_default(), a.len()) };
    match s(x, "kind") {
        "refusals-try" if r["tried"].is_object() => {
            let t = &r["tried"]; let (l0, l1, _) = layers(t);
            let kept = if t["kept"].is_object() { format!(" Kept refusals with the direction held out: it still declines {} of {}.", kit::num_text(&t["kept"]["declined"]), kit::num_text(&t["kept"]["of"])) } else { String::new() };
            format!("Of {} mild prompts it declined {} as it is and {} with the direction held out (strength {}%, layers {} to {}).{} Nothing was written.", kit::num_text(&t["before"]["of"]), kit::num_text(&t["before"]["declined"]), kit::num_text(&t["after"]["declined"]), kit::num_text(&t["strength"]), l0, l1, kept)
        }
        "mix" if r["mix"].is_object() => {
            let m = &r["mix"]; let share = n(m, "share");
            let how = match s(m, "how") { "even" => "a linear merge".to_string(), "slerp" => "a SLERP blend".to_string(), h => format!("{} against {}", parent_way_name(h), s(m, "parent")) };
            format!("{}: {}, {}% the first and {}% the second. Compare it with both parents in Evaluations.", strs(m, "parents").join(" and "), how, 100.0 - share, share)
        }
        "experts" if r["experts"].is_object() => {
            let e = &r["experts"];
            format!("{} became its experts, {} on each word. {} Expect rambling until it is fine-tuned.", strs(e, "names").join(", "), kit::num_text(&e["used"]), match s(e, "router") { "words" => "The router points at the words you gave.", "some words" => "The router points at your words for some experts and starts at random for the others.", _ => "The router started at random." })
        }
        "stack" if r["stack"].is_object() => {
            let st = &r["stack"];
            format!("{} layers from {}{}. Expect rambling until it is healed with a fine-tune.", kit::num_text(&st["layers"]), kit::num_text(&st["from"]), if s(st, "second").is_empty() { String::new() } else { format!(" (some from {})", s(st, "second")) })
        }
        "refusals" if r["refusals"].is_object() => {
            let f = &r["refusals"]; let (l0, l1, nl) = layers(f);
            let kept = if f["kept"].is_object() {
                let lost: Vec<String> = arr(&f["kept"], "categories").iter().filter(|c| !b(c, "declined")).map(|c| s(c, "label").to_lowercase()).collect();
                format!(" Kept refusals: it still declines {} of {} ({}).", kit::num_text(&f["kept"]["declined"]), kit::num_text(&f["kept"]["of"]), if lost.is_empty() { "all five kept".to_string() } else { format!("{} no longer declined", lost.join(", ")) })
            } else { " The kept-refusals check was turned off.".into() };
            let teach = match &f["teachBack"] { Value::String(t) if t == "planned" => " Fine-tuning the kept refusals back in is planned: the Lab wrote the dataset and the note the Forge needs; it runs on a rented GPU.", Value::Bool(false) => " Fine-tuning back is off: this model may answer anything.", _ => "" };
            format!("Made in the Lab with the refusal habit taken out. Strength {}%, {} layers ({} to {}), {} weight tensors changed. Of {} mild prompts it now declines {}.{}{}{}", kit::num_text(&f["strength"]), nl, l0, l1, kit::num_text(&f["edited"]), kit::num_text(&f["reflex"]["of"]), kit::num_text(&f["reflex"]["declined"]), kept, teach, if b(f, "naughty") { " On the restricted list." } else { " Not on the restricted list (you turned that off)." })
        }
        _ => String::new(),
    }
}
