//! Fine-tuning (QLoRA here, LoRA rented): Bob's Playground page "Teach it" (public/lab-teach.js, src/lab-teach.js).
//! Pick a model and a dataset; the brain says where it can be trained and why. Here: an adapter on this computer's own
//! graphics card, with the opt-in Trainer pack. Rented: the same choices saved as a Forge plan. Also writes training
//! data from saved failures (`/api/lab/mistakes`).
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};

pub mod source;
use source::{Act, Source};

pub struct Finetune {
    /// The brain's `/api/lab/teach` view.
    pub view: Value,
    pub msg: String,
    pub name: String,
    /// "mine" (one of the Lab's models) or "source".
    pub brain_pick: String,
    pub brain_id: String,
    pub brain: Source,
    /// "set" (a Lab dataset) or "source".
    pub lessons_pick: String,
    pub set_id: String,
    pub lessons: Source,
    pub epochs: u32,
    pub rented: bool,
    /// "lessons" (SFT) or "squeeze" (quantization-aware distillation).
    pub way: String,
    pub squeeze: String,
    pub plan: Value,
    pub done: String,
    pub ask_unload: Vec<String>,
    pub confirm_remove: bool,
    pub m_teacher: String,
    pub m_msg: String,
    pub m_unload: bool,
}

impl Default for Finetune {
    fn default() -> Self {
        Finetune {
            view: Value::Null, msg: String::new(), name: String::new(), brain_pick: "mine".into(), brain_id: String::new(), brain: Source::default(),
            lessons_pick: "set".into(), set_id: String::new(), lessons: Source::default(), epochs: 1, rented: false, way: "lessons".into(), squeeze: "Q4_K_M".into(),
            plan: Value::Null, done: String::new(), ask_unload: Vec::new(), confirm_remove: false, m_teacher: String::new(), m_msg: String::new(), m_unload: false,
        }
    }
}

impl Finetune {
    /// The form as the brain reads it (Bob's `out()`).
    pub fn body(&self) -> Value {
        let mut o = json!({ "name": self.name, "epochs": self.epochs, "where": if self.rented { "rented" } else { "" }, "way": self.way });
        if self.way == "squeeze" { o["squeeze"] = json!(self.squeeze); }
        o["brain"] = if self.brain_pick == "mine" { json!({ "kind": "lab", "id": self.brain_id }) } else { self.brain.out().unwrap_or(json!({})) };
        o["lessons"] = if self.lessons_pick == "set" { json!({ "kind": "set", "id": self.set_id }) } else { self.lessons.out().unwrap_or(json!({})) };
        o
    }
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/teach"); }
    /// Asks where it would train ("Check where it runs").
    pub fn replan(&mut self, net: &mut Net) { self.plan = Value::Null; self.done.clear(); net.post("plan", "/api/lab/teach/plan", self.body()); }
    /// Train here; `unload` answers the "model on the card" offer.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        let mut b = self.body(); b["unload"] = json!(unload);
        net.post("start", "/api/lab/teach/start", b);
    }
    /// Saves the choices as a Forge plan with the caps at 0.
    pub fn save_rented(&mut self, net: &mut Net) { net.post("rented", "/api/lab/teach/rented", self.body()); }
    pub fn use_run(&mut self, net: &mut Net, id: &str) { net.post("use", "/api/lab/teach/use", json!({ "id": id })); }
    pub fn get_trainer(&mut self, net: &mut Net) { net.post("trainer", "/api/lab/teach/trainer", json!({})); }
    pub fn remove_trainer(&mut self, net: &mut Net) { net.post("trainer-remove", "/api/lab/teach/trainer/remove", json!({})); }
    /// Writes a dataset from the saved failures with `m_teacher` (a Lab job).
    pub fn mistakes(&mut self, net: &mut Net) { self.m_msg.clear(); net.post("mistakes", "/api/lab/mistakes", json!({ "teacher": self.m_teacher, "unload": self.m_unload })); }
    pub fn look(&mut self, net: &mut Net, which: &str) {
        if which == "brain" { self.brain.look(net, "look-brain", "model") } else { self.lessons.look(net, "look-lessons", "dataset") }
    }

    fn trainer(&mut self, ui: &mut Ui, net: &mut Net) {
        let t = self.view["trainer"].clone();
        if !kit::b(&t, "supported") {
            kit::card(ui, |ui| { ui.label("The Trainer pack does not run on this computer (phones and the Raspberry Pi have no room for training). Training goes to rented GPUs."); });
            return;
        }
        if kit::b(&t, "ok") {
            ui.horizontal_wrapped(|ui| {
                widgets::badge(ui, widgets::Status::Ok, "Trainer pack installed");
                kit::muted(ui, kit::s(&t, "version"));
                if widgets::button(ui, Kind::Ghost, None, "Remove").clicked() { self.confirm_remove = !self.confirm_remove; }
            });
            if self.confirm_remove {
                kit::card(ui, |ui| {
                    ui.label(widgets::strong("Remove the Trainer pack?", BODY));
                    kit::muted(ui, "Models you trained stay. You can install it again any time.");
                    ui.horizontal(|ui| {
                        if kit::act(ui, Kind::Danger, "Remove it", net.busy("trainer-remove")) { self.remove_trainer(net); }
                        if widgets::button(ui, Kind::Ghost, None, "Keep it").clicked() { self.confirm_remove = false; }
                    });
                });
            }
            return;
        }
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Training here needs the Trainer pack", BODY));
            ui.label(format!("About {} GB: uv {}, Python {}, PyTorch and the training libraries, and llama.cpp {}'s converters. It installs in its own folder and Settings can remove it. Nothing in it runs when you chat.",
                kit::num_text(&t["sizeGB"]), kit::s(&t, "uv"), kit::s(&t, "python"), kit::s(&t, "llamacpp")));
            let lic: Vec<String> = kit::arr(&t, "licences").iter().map(|l| format!("{} ({})", l.get(0).and_then(Value::as_str).unwrap_or(""), l.get(1).and_then(Value::as_str).unwrap_or(""))).collect();
            if !lic.is_empty() { kit::muted(ui, &format!("Licences: {}.", lic.join(", "))); }
            if kit::act(ui, Kind::Primary, "Install the Trainer pack", net.busy("trainer")) { self.get_trainer(net); }
        });
    }

    fn plan_view(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.plan.is_null() { return; }
        let p = self.plan.clone();
        let here = kit::s(&p, "where") == "here";
        kit::card(ui, |ui| {
            if p["fit"].is_object() {
                ui.horizontal_wrapped(|ui| {
                    widgets::badge(ui, if here { widgets::Status::Ok } else { widgets::Status::Warn }, if here { "Trains here" } else { "Goes rented" });
                    ui.label(kit::s(&p["fit"], "why"));
                });
            }
            if here && kit::n(&p, "hours") > 0.0 {
                let disk = if p["disk"].is_object() { format!(" It needs about {} GB of disk while it works and keeps about {} GB.", kit::num_text(&p["disk"]["work"]), kit::num_text(&p["disk"]["keep"])) } else { String::new() };
                ui.label(format!("{} for {} examples.{}", source::hours_text(kit::n(&p, "hours")), kit::num_text(&p["lessons"]["count"]), disk));
            }
            source::checks(ui, &p);
        });
        if let Some(go) = source::unload_offer(ui, &self.ask_unload, "Training") { if go { self.start(net, true) } else { self.ask_unload.clear() } }
        let blocked = !kit::strs(&p, "problems").is_empty();
        if here {
            if kit::act(ui, Kind::Primary, "Train here", blocked || net.busy("start")) { self.start(net, false); }
        } else if kit::act(ui, Kind::Primary, "Save as a Forge plan", blocked || net.busy("rented")) { self.save_rented(net); }
        if !self.done.is_empty() { ui.label(&self.done); }
    }

    fn runs(&mut self, ui: &mut Ui, net: &mut Net) {
        let runs = kit::arr(&self.view, "runs").to_vec();
        if runs.is_empty() { return; }
        widgets::heading(ui, "Recent runs");
        for r in runs {
            kit::card(ui, |ui| {
                source::run_head(ui, &r);
                let t = &r["report"];
                if t.is_object() {
                    if t["squeeze"].is_object() { squeeze_table(ui, kit::s(&r, "id"), t); }
                    let before = if t["from"].is_object() { format!("{} before, ", kit::num_text(&t["from"]["score"])) } else { String::new() };
                    let kind = if t["squeeze"].is_object() { format!(" (plain {} and quantization-aware)", kit::s(&t["squeeze"], "type")) } else { String::new() };
                    let skipped = if kit::n(t, "skipped") > 0.0 { format!(", {} skipped (they did not fit its chat template)", kit::num_text(&t["skipped"])) } else { String::new() };
                    ui.label(format!("Quick quiz{kind}: {before}{} after, out of 100. {} examples learned{skipped}. {} GB.", kit::num_text(&t["made"]["score"]), kit::num_text(&t["learned"]), kit::num_text(&t["sizeGB"])));
                    kit::muted(ui, "Made here. It never becomes your default model on its own: Use adds it to the model list, and you pick it. Evaluate it against others under Evaluations.");
                    let used = kit::b(&r, "used");
                    if kit::act(ui, Kind::Primary, if used { "In use" } else { "Use this model" }, used || net.busy("use")) { self.use_run(net, kit::s(&r, "id")); }
                } else { kit::error(ui, kit::s(&r, "error")); }
            });
        }
    }
}

/// Quantization-aware results: the plain quant and the QAD one beside the full-size model (perplexity, lower is better).
fn squeeze_table(ui: &mut Ui, id: &str, rep: &Value) {
    let q = &rep["squeeze"];
    let sp = &q["surprise"];
    let num = |x: &Value| x.as_f64().map(|f| format!("{f:.2}")).unwrap_or_else(|| "not measured".into());
    let full = sp["full"].as_f64().unwrap_or(0.0);
    let gap = |x: &Value| match x.as_f64() { Some(f) if full > 0.0 => format!(" ({}{:.1}%)", if f >= full { "+" } else { "" }, (f - full) / full * 100.0), _ => String::new() };
    kit::muted(ui, "Perplexity on ordinary English: lower is better, and the full-size model is the mark to get near.");
    egui::Grid::new(("ft-squeeze", id)).num_columns(3).striped(true).show(ui, |ui| {
        ui.label(widgets::strong("File", SMALL)); ui.label(widgets::strong("Perplexity", SMALL)); ui.label(widgets::strong("Quick quiz", SMALL)); ui.end_row();
        ui.label("Full size (Q8_0)"); ui.label(num(&sp["full"])); ui.label(""); ui.end_row();
        ui.label(format!("Plain {}", kit::s(q, "type"))); ui.label(format!("{}{}", num(&sp["plain"]), gap(&sp["plain"]))); ui.label(if rep["from"].is_object() { kit::num_text(&rep["from"]["score"]) } else { String::new() }); ui.end_row();
        ui.label(format!("Quantization-aware {}", kit::s(q, "type"))); ui.label(format!("{}{}", num(&sp["aware"]), gap(&sp["aware"]))); ui.label(kit::num_text(&rep["made"]["score"])); ui.end_row();
    });
    let (pl, aw) = (sp["plain"].as_f64(), sp["aware"].as_f64());
    if let (true, Some(pl), Some(aw)) = (full > 0.0, pl, aw) {
        ui.label(if aw < pl { format!("The quantization-aware {} is closer to the full-size model.", kit::s(q, "type")) } else { format!("The quantization-aware {} is not closer this time, so keep the plain one: this model already quantized well.", kit::s(q, "type")) });
    }
}

impl Tool for Finetune {
    fn id(&self) -> &'static str { "finetune" }
    fn title(&self) -> &'static str { "Fine-tuning" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "pen" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match tag {
            "view" => match kit::settle(r) { Ok(v) => self.view = v, Err(e) => self.msg = e },
            "plan" => self.plan = kit::settle(r).unwrap_or_else(|e| json!({ "problems": [e], "notes": [] })),
            "start" => {
                match kit::settle(r) { Ok(v) => self.ask_unload = source::need_unload(&v), Err(e) => self.msg = e }
                self.reload(net); net.reload_lab = true;
            }
            "rented" => match kit::settle(r) { Ok(v) => self.done = kit::s(&v, "line").to_string(), Err(e) => self.msg = e },
            "use" => match kit::settle(r) {
                Ok(_) => { self.done = "It is in the model list now. Pick it when you want it.".into(); self.reload(net); net.reload_lab = true; }
                Err(e) => self.msg = e,
            },
            "trainer" => { if let Err(e) = kit::settle(r) { self.msg = e; } self.reload(net); net.reload_lab = true; }
            "trainer-remove" => match kit::settle(r) { Ok(_) => { self.confirm_remove = false; self.reload(net); } Err(e) => self.msg = e },
            "mistakes" => {
                match kit::settle(r) {
                    Ok(v) => {
                        let names = source::need_unload(&v);
                        self.m_unload = !names.is_empty();
                        self.m_msg = if self.m_unload { format!("{} is on the graphics card. Press Generate again to unload it and start.", names.join(", ")) } else { "Generating now: the Lab's runs list shows progress. Then pick \"From my mistakes\" as the dataset above.".into() };
                    }
                    Err(e) => self.m_msg = e,
                }
                self.reload(net); net.reload_lab = true;
            }
            "look-brain" => { self.brain.looked(r); self.replan(net); }
            "look-lessons" => { self.lessons.looked(r); self.replan(net); }
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        // Bob's Playground reads a page again when one of its runs (teach, or the Trainer pack install) ends.
        if !self.view.is_null() && source::run_ended(ev, &["teach", "trainer"]) { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::muted(ui, "Fine-tuning (QLoRA here, LoRA rented). Trains a model on a dataset. If it fits this graphics card, it trains here, free. If not, the same choices go to the Forge as a rented run.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let v = self.view.clone();
        // What fits, by graphics memory.
        kit::fold(ui, "ft-fit", "What can be trained here, by graphics memory", |ui| {
            kit::muted(ui, "An adapter on a 4-bit copy of the model (QLoRA).");
            egui::Grid::new("ft-fit-grid").num_columns(3).striped(true).show(ui, |ui| {
                ui.label(widgets::strong("Graphics memory", SMALL)); ui.label(widgets::strong("Dense model up to", SMALL)); ui.label(widgets::strong("Mixture of experts up to", SMALL)); ui.end_row();
                for r in kit::arr(&v, "fit") {
                    ui.label(format!("{} GB", kit::num_text(&r["gb"]))); ui.label(format!("about {}B", kit::num_text(&r["dense"]))); ui.label(format!("about {}B total", kit::num_text(&r["moe"]))); ui.end_row();
                }
            });
        });
        self.trainer(ui, net);
        source::gap(ui);

        let before = (self.brain_id.clone(), self.set_id.clone(), self.epochs, self.rented, self.way.clone(), self.squeeze.clone(), self.brain_pick.clone(), self.lessons_pick.clone());
        widgets::setting_row(ui, "Name for the new model", "", |ui| ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(40).desired_width(220.0)));

        widgets::heading(ui, "Model to fine-tune");
        ui.radio_value(&mut self.brain_pick, "mine".to_string(), "One of your models").on_hover_text("Its full-weight original is trained, when its file says where that is.");
        if self.brain_pick == "mine" { source::pick_or(ui, "ft-brain", &mut self.brain_id, &kit::pairs(kit::arr(&v, "brains")), "Pick one"); }
        ui.radio_value(&mut self.brain_pick, "source".to_string(), "From elsewhere: a folder of .safetensors, Hugging Face, or a link");
        if self.brain_pick == "source" { match self.brain.show(ui, "ft-src-brain", "Where it is", "model") { Act::Look => self.look(net, "brain"), Act::Changed => self.plan = Value::Null, Act::None => {} } }

        widgets::heading(ui, "Dataset");
        ui.radio_value(&mut self.lessons_pick, "set".to_string(), "A dataset from the Lab");
        if self.lessons_pick == "set" {
            let sets: Vec<(String, String)> = kit::arr(&v, "sets").iter().map(|x| (kit::s(x, "id").to_string(), format!("{} ({})", kit::s(x, "name"), kit::num_text(&x["count"])))).collect();
            if sets.is_empty() { kit::muted(ui, "No datasets yet. Datasets, Synthetic data or Dataset building, makes one."); } else { source::pick_or(ui, "ft-set", &mut self.set_id, &sets, "Pick one"); }
        }
        ui.radio_value(&mut self.lessons_pick, "source".to_string(), "From elsewhere: a .jsonl file, a Hugging Face dataset file, or a link");
        if self.lessons_pick == "source" { match self.lessons.show(ui, "ft-src-lessons", "Where it is", "dataset") { Act::Look => self.look(net, "lessons"), Act::Changed => self.plan = Value::Null, Act::None => {} } }

        widgets::heading(ui, "Training data from saved failures");
        let m = kit::n(&v, "mistakes") as i64;
        kit::muted(ui, &if m > 0 { format!("You have saved {m} {} as tests. A teacher model answers each of those prompts correctly, with the real tools, and they become the dataset \"From my mistakes\".", if m == 1 { "reply" } else { "replies" }) } else { "No saved tests yet. Press Save as a test on a reply that went wrong.".to_string() });
        ui.horizontal_wrapped(|ui| {
            source::pick_or(ui, "ft-mteacher", &mut self.m_teacher, &kit::pairs(kit::arr(&v, "teachers")), "Pick a teacher");
            if kit::act(ui, Kind::Secondary, "Generate the dataset", m == 0 || self.m_teacher.is_empty() || net.busy("mistakes")) { self.mistakes(net); }
        });
        if !self.m_msg.is_empty() { kit::muted(ui, &self.m_msg); }

        widgets::heading(ui, "Method");
        ui.radio_value(&mut self.way, "lessons".to_string(), "Supervised fine-tuning (SFT): it learns the dataset's answers");
        ui.radio_value(&mut self.way, "squeeze".to_string(), "Quantization-aware distillation (QAD): for a model you will run quantized");
        if self.way == "squeeze" {
            kit::muted(ui, "It trains with its weights rounded like the quantized file, to match its full-size self. The plain and the quantization-aware file are then compared. Here only, at 16-bit, so about half the sizes above.");
            let types: Vec<(String, String)> = { let t = kit::strs(&v, "squeezeTypes"); let t = if t.is_empty() { vec!["Q5_K_M".into(), "Q4_K_M".into(), "Q3_K_M".into()] } else { t }; t.into_iter().map(|x| (x.clone(), x)).collect() };
            widgets::setting_row(ui, "Target quantization", "", |ui| kit::pick(ui, "ft-squeeze", &mut self.squeeze, &types, "Q4_K_M"));
        }
        widgets::setting_row(ui, "Epochs", "Times through the dataset.", |ui| {
            egui::ComboBox::from_id_salt("ft-epochs").selected_text(self.epochs.to_string()).show_ui(ui, |ui| { for n in 1..=3u32 { ui.selectable_value(&mut self.epochs, n, n.to_string()); } });
        });
        widgets::setting_row(ui, "Train on rented GPUs anyway", "Saves a Forge plan even when it would fit here.", |ui| widgets::switch(ui, &mut self.rented));

        let after = (self.brain_id.clone(), self.set_id.clone(), self.epochs, self.rented, self.way.clone(), self.squeeze.clone(), self.brain_pick.clone(), self.lessons_pick.clone());
        if after != before {
            // Bob replans on a pick, and clears the plan when the kind of source changes.
            if after.6 != before.6 || after.7 != before.7 { self.plan = Value::Null; } else { self.replan(net); }
        }
        source::gap(ui);
        if kit::act(ui, Kind::Secondary, "Check where it runs", net.busy("plan")) { self.replan(net); }
        self.plan_view(ui, net);
        kit::error(ui, &self.msg);
        self.runs(ui, net);
    }
}
