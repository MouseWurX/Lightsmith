//! Multimodal projectors (Bob's public/lab-senses.js, "Give it eyes, give it ears"): find a vision or audio projector
//! (mmproj) that fits a model, attach and try it here for free, align it on a rented GPU (a Forge plan, started only
//! from the Forge's purchase card), and measure before and after.
use crate::kit::{self, arr, b, s, strs, Group, Net, Tool};
use crate::tools::forge::source::{Act, Source, What};
use crate::tools::forge::ui;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Status};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The largest picture or sound sent with a question.
pub const MAX_UPLOAD: u64 = 12 * 1024 * 1024;

/// One model's "try it" box: the sense, a file of your own (a path), the question, and the answer.
#[derive(Clone, Debug, Default)]
pub struct TryBox { pub sense: String, pub path: String, pub question: String, pub result: Value }

/// A job the brain held because a model is on the GPU: what to send again with `unload: true`.
#[derive(Clone, Debug, PartialEq)]
pub enum Held { Try { brain: String }, Measure { brain: String } }

#[derive(Clone, Debug, PartialEq)]
pub struct SharpenForm { pub run: String, pub sense: String, pub way: String, pub brain_repo: String, pub brain_dir: String, pub tower: String, pub lessons: Vec<(String, Value, String)>, pub own_dir: String, pub hours_max: f64, pub dollars_max: f64 }

impl Default for SharpenForm {
    fn default() -> Self { SharpenForm { run: String::new(), sense: "sight".into(), way: "heal".into(), brain_repo: String::new(), brain_dir: String::new(), tower: String::new(), lessons: vec![], own_dir: String::new(), hours_max: 0.0, dollars_max: 0.0 } }
}

impl SharpenForm {
    /// The form as the brain reads it (Bob's `formOut`): lessons as `{ file }` or `{ dir }`.
    pub fn to_json(&self) -> Value {
        json!({ "run": self.run, "sense": self.sense, "way": self.way, "brainRepo": self.brain_repo, "brainDir": self.brain_dir, "tower": self.tower,
                "lessons": self.lessons.iter().map(|(_, v, _)| v.clone()).collect::<Vec<_>>(), "ownDir": self.own_dir, "hours_max": self.hours_max, "dollars_max": self.dollars_max })
    }
}

pub struct Senses {
    /// `GET /api/lab/senses`.
    pub sv: Value,
    pub msg: String,
    pub brain: String,
    pub sense: String,
    /// `/api/lab/senses/match` for the picked model.
    pub matched: Value,
    /// Catalogue checks by catalogue id.
    pub checks: HashMap<String, Value>,
    pub other: Source,
    pub other_res: Value,
    pub other_file: String,
    pub forget_ask: String,
    pub tries: HashMap<String, TryBox>,
    pub held: Option<(Held, Vec<String>)>,
    pub plan: Value,
    pub saved: String,
    pub form: SharpenForm,
    dirty: Option<Instant>,
    polled: Option<Instant>,
}

impl Default for Senses {
    fn default() -> Self {
        Senses { sv: Value::Null, msg: String::new(), brain: String::new(), sense: "sight".into(), matched: Value::Null, checks: HashMap::new(), other: Source::new("hf"), other_res: Value::Null, other_file: String::new(),
                 forget_ask: String::new(), tries: HashMap::new(), held: None, plan: Value::Null, saved: String::new(), form: SharpenForm::default(), dirty: None, polled: None }
    }
}

fn has(x: &Value) -> String {
    let v: Vec<&str> = [b(x, "sight").then_some("vision"), b(x, "hearing").then_some("audio")].into_iter().flatten().collect();
    if v.is_empty() { "text only".into() } else { v.join(" and ") }
}
fn gb(v: &Value) -> String { if v.is_number() { format!("{} GB", kit::num_text(v)) } else { "size unknown".into() } }
/// "owner/name" from a Hugging Face name or link.
pub fn repo_of(r: &str) -> String {
    let t = r.trim();
    let t = t.strip_prefix("hf:").or_else(|| t.strip_prefix("HF:")).unwrap_or(t);
    let t = t.strip_prefix("https://huggingface.co/").unwrap_or(t);
    t.split(['/', ':', '@']).take(2).collect::<Vec<_>>().join("/")
}

impl Senses {
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/senses"); }
    fn model(&self, id: &str) -> Option<&Value> { arr(&self.sv, "brains").iter().find(|x| s(x, "id") == id) }

    /// Picks the model; what was found for the last one is cleared.
    pub fn pick_brain(&mut self, id: &str) { self.brain = id.to_string(); self.matched = Value::Null; self.checks.clear(); self.other_res = Value::Null; }

    /// Finds projectors that fit the model: here and in the catalogue.
    pub fn find(&mut self, net: &mut Net) { self.matched = Value::Null; net.post("match", "/api/lab/senses/match", json!({ "brain": self.brain })); }
    /// Checks a catalogue projector against the model (reads its first few megabytes).
    pub fn check_catalog(&mut self, net: &mut Net, id: &str) { self.checks.insert(id.into(), json!({ "busy": true })); net.post(&format!("check-cat:{}", id), "/api/lab/senses/check", json!({ "brain": self.brain, "catalog": id })); }
    /// Checks a projector from somewhere else (a file, a Hugging Face repo or file, a link).
    pub fn check_other(&mut self, net: &mut Net) {
        self.other_file.clear();
        let src = self.other.value.clone();
        self.send_other_check(net, &src);
    }
    /// Picks one projector file of a Hugging Face repo, then checks it.
    pub fn pick_other_file(&mut self, net: &mut Net, file: &str) {
        self.other_file = file.to_string();
        if !file.is_empty() { let src = format!("hf:{}:{}", repo_of(&self.other.value), file); self.send_other_check(net, &src); }
    }
    fn send_other_check(&mut self, net: &mut Net, source: &str) { self.other_res = json!({ "busy": true }); net.post("check-other", "/api/lab/senses/check", json!({ "brain": self.brain, "source": source })); }
    fn other_source(&self) -> String { if self.other_file.is_empty() { self.other.value.clone() } else { format!("hf:{}:{}", repo_of(&self.other.value), self.other_file) } }

    /// Attaches a projector: `{ here }`, `{ catalog }` or `{ source }` (a Lab job).
    pub fn attach(&mut self, net: &mut Net, what: &str, id: &str) {
        let mut body = json!({ "brain": self.brain });
        match what { "here" => body["here"] = json!(id), "catalog" => body["catalog"] = json!(id), _ => body["source"] = json!(self.other_source()) }
        net.post("attach", "/api/lab/senses/attach", body);
    }

    /// Asks the model a question about a picture or sound: your own file (read off the drawing thread) or a sample.
    pub fn try_it(&mut self, net: &mut Net, brain: &str, unload: bool) {
        let sight = self.model(brain).map(|x| b(x, "sight")).unwrap_or(true);
        let tb = self.tries.entry(brain.to_string()).or_default();
        let sense = if sight { if tb.sense.is_empty() { "sight".to_string() } else { tb.sense.clone() } } else { "hearing".to_string() };
        tb.result = json!({ "busy": true });
        let (path, question, brain) = (tb.path.trim().to_string(), tb.question.clone(), brain.to_string());
        ui::spawn_tagged(net, &format!("try:{}", brain), move |bn| {
            let upload = if path.is_empty() { String::new() } else {
                let meta = std::fs::metadata(&path).map_err(|_| "That file could not be read.".to_string())?;
                if meta.len() > MAX_UPLOAD { return Err("That file is too big. Pick one under 12 MB.".into()); }
                ui::base64(&std::fs::read(&path).map_err(|_| "That file could not be read.".to_string())?)
            };
            bn.post("/api/lab/senses/try", &json!({ "brain": brain, "sense": sense, "upload": upload, "question": question, "unload": unload }))
        });
    }

    /// Measures a model: the vision or audio pack, then the quick quiz (a Lab job).
    pub fn measure(&mut self, net: &mut Net, brain: &str, unload: bool) {
        let mut body = json!({ "brain": brain });
        if unload { body["unload"] = json!(true); }
        net.post(&format!("measure:{}", brain), "/api/lab/senses/measure", body);
    }

    /// Loads the model without its projector, or with it again.
    pub fn no_eyes(&mut self, net: &mut Net, brain: &str, on: bool) { net.post("noeyes", "/api/lab/senses/noeyes", json!({ "brain": brain, "on": on })); }
    /// After the confirmation: takes an attached pair out (a projector the Lab downloaded is deleted).
    pub fn forget(&mut self, net: &mut Net, id: &str) { self.forget_ask.clear(); net.post("forget", "/api/lab/senses/forget", json!({ "id": id })); }

    /// The held job, sent again with the model unloaded (`Some(true)`), or dropped.
    pub fn answer_held(&mut self, net: &mut Net, go: bool) {
        let Some((h, _)) = self.held.take() else { return };
        match h {
            Held::Try { brain } => if go { self.try_it(net, &brain, true) } else if let Some(t) = self.tries.get_mut(&brain) { t.result = Value::Null },
            Held::Measure { brain } => if go { self.measure(net, &brain, true) },
        }
    }

    /// Adds the built-in alignment dataset, or a folder of your own (`dir`), to the plan.
    pub fn add_lessons(&mut self, net: &mut Net, own: bool) {
        let mut body = json!({ "sense": self.form.sense });
        if own { body["dir"] = json!(self.form.own_dir); }
        net.post(if own { "lessons-dir" } else { "lessons-builtin" }, "/api/lab/senses/lessons", body);
    }
    pub fn remove_lessons(&mut self, key: &str) { self.form.lessons.retain(|(k, _, _)| k != key); self.dirty = Some(Instant::now()); }

    /// Checks the alignment plan.
    pub fn recheck(&mut self, net: &mut Net) { self.dirty = None; self.saved.clear(); net.post("plan", "/api/lab/senses/plan", json!({ "form": self.form.to_json() })); }
    /// Saves the plan into the Forge's saved plans.
    pub fn save(&mut self, net: &mut Net) { net.post("save", "/api/lab/senses/save", json!({ "form": self.form.to_json() })); }

    fn fit_view(ui: &mut Ui, f: &Value) {
        if f.is_null() { return; }
        if b(f, "busy") { kit::muted(ui, "Checking..."); return; }
        if !s(f, "error").is_empty() { kit::error(ui, s(f, "error")); return; }
        ui.horizontal_wrapped(|ui| {
            if b(f, "ok") { badge(ui, Status::Ok, "Fits"); } else if b(f, "unsure") { badge(ui, Status::Warn, "Unsure"); } else { badge(ui, Status::Bad, "Does not fit"); }
            ui.label(s(f, "words"));
            if f.get("sizeGB").is_some_and(|x| !x.is_null()) { kit::muted(ui, &format!("({})", gb(&f["sizeGB"]))); }
        });
    }

    fn find_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        ui::legend(ui, "1. Find a match");
        let items: Vec<(String, String)> = arr(&self.sv, "brains").iter().map(|x| (s(x, "id").to_string(), format!("{} - {}", s(x, "name"), has(x)))).collect();
        let mut pick = self.brain.clone();
        ui.horizontal(|ui| { ui.label("Model"); if kit::pick(ui, "senses-brain", &mut pick, &items, "(pick one)") { self.pick_brain(&pick); } });
        ui::radio(ui, &mut self.sense, "sight", "Vision", "Look at pictures.");
        ui::radio(ui, &mut self.sense, "hearing", "Audio", "Hear sounds, music and tone of voice, not just words.");
        if self.sense == "hearing" {
            let p = &self.sv["pipeline"];
            kit::muted(ui, &format!("The cheap way to hear, good for most people: speech-to-text and text-to-speech turn speech into words and back, with any model. {} {} A real audio projector, below, also hears tone, music and sounds that are not words.",
                if b(p, "hearing") { "Speech-to-text is set up." } else { "Pick a speech-to-text model in Settings > Models." }, if b(p, "voice") { "Text-to-speech is set up." } else { "A text-to-speech voice is in Get models too." }));
        }
        if let Some(m) = self.model(&self.brain) { if b(m, &self.sense) { kit::muted(ui, &format!("{} already has {}. You can still borrow a different projector to compare.", s(m, "name"), if self.sense == "sight" { "vision" } else { "audio" })); } }
        if ui::primary(ui, "Find a match", !self.brain.is_empty() && !net.busy("match")) { self.find(net); }
        if net.busy("match") { kit::muted(ui, "Looking for projectors that fit..."); }
        if self.matched.is_null() { return; }
        let m = self.matched.clone();
        let want = |r: &Value| !r["senses"].is_object() || b(&r["senses"], &self.sense);
        let here: Vec<&Value> = arr(&m, "here").iter().filter(|r| want(r)).collect();
        ui::legend(ui, "On this computer");
        if here.is_empty() { kit::muted(ui, "None of the projectors here fits this model."); }
        for h in &here {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(s(h, "name"), BODY));
                if ui::secondary(ui, "Attach", !net.busy("attach")) { self.attach(net, "here", s(h, "id")); }
            });
            Self::fit_view(ui, h);
        }
        let fam = self.model(&self.brain).map(|x| s(x, "family").to_string()).unwrap_or_default();
        ui::legend(ui, &if fam.is_empty() { "In the catalogue".to_string() } else { format!("In the catalogue, {} family", fam) });
        let cat = arr(&m, "catalog");
        if cat.is_empty() { kit::muted(ui, "The catalogue has no projector from this model's family."); }
        for c in cat {
            let id = s(c, "id").to_string();
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(s(c, "name"), BODY));
                kit::muted(ui, &format!("{}{}", gb(&c["sizeGB"]), if s(c, "license").is_empty() { String::new() } else { format!(" - {}", s(c, "license")) }));
            });
            let chk = self.checks.get(&id).cloned().unwrap_or(Value::Null);
            if b(&chk, "busy") { kit::muted(ui, "Checking its first few megabytes..."); } else { Self::fit_view(ui, &chk); }
            if b(&chk, "ok") || b(&chk, "unsure") {
                if ui::primary(ui, &format!("Download and attach ({})", gb(&c["sizeGB"])), !net.busy("attach")) { self.attach(net, "catalog", &id); }
            } else if ui::link_on(ui, "Check it fits", !b(&chk, "busy")) { self.check_catalog(net, &id); }
        }
        ui::legend(ui, "From somewhere else");
        let ph = match self.other.kind.as_str() { "hf" => "unsloth/Qwen3.6-35B-A3B-GGUF", "local" => "/models/mmproj-F16.gguf", _ => "https://example.org/mmproj.gguf" };
        match self.other.row(ui, "senses-other", "The projector", What::Model, false, ph) {
            Act::Look => self.other.look(net, "hf-other", What::Model),
            Act::Changed => { self.other_res = Value::Null; self.other_file.clear(); }
            _ => {}
        }
        if ui::secondary(ui, "Check it fits", !self.other.value.trim().is_empty() && !net.busy("check-other")) { self.check_other(net); }
        let res = self.other_res.clone();
        if !s(&res, "error").is_empty() || b(&res, "busy") { Self::fit_view(ui, &res); }
        else if res.get("pick").is_some() {
            ui.label(s(&res, "words"));
            let files: Vec<(String, String)> = strs(&res, "pick").into_iter().map(|x| (x.clone(), x)).collect();
            if !files.is_empty() {
                let mut f = self.other_file.clone();
                ui.horizontal(|ui| { ui.label("Projector file"); if kit::pick(ui, "senses-ofile", &mut f, &files, "(pick one)") { self.pick_other_file(net, &f); } });
            }
        } else { Self::fit_view(ui, &res); }
        if (b(&res, "ok") || b(&res, "unsure")) && ui::primary(ui, "Attach it", !net.busy("attach")) { self.attach(net, "other", ""); }
        if here.is_empty() && cat.is_empty() {
            ui::para(ui, &format!("No relative to borrow from? {} projector from another family needs a new projector trained: see step 3, Train a new projector.", if self.sense == "hearing" { "An audio" } else { "A vision" }));
        }
    }

    fn try_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        ui::legend(ui, "2. Attach and try");
        let pairs: Vec<Value> = arr(&self.sv, "brains").iter().filter(|x| b(x, "sight") || b(x, "hearing")).cloned().collect();
        if pairs.is_empty() { kit::muted(ui, "Nothing attached yet. Attach a projector in step 1, then try it here, free."); return; }
        kit::muted(ui, "An attached pair is a model of its own, next to its family. A borrowed vision projector can see a bit blurry at first.");
        for x in pairs {
            let id = s(&x, "id").to_string();
            let mine = arr(&self.sv, "attached").iter().find(|a| s(a, "id") == id).cloned();
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(s(&x, "name"), BODY));
                    kit::muted(ui, &format!("{}{}", has(&x), mine.as_ref().map(|m| format!(" - borrowed from {}", s(m, "from"))).unwrap_or_default()));
                });
                let tb = self.tries.entry(id.clone()).or_default();
                let sense = if b(&x, "sight") { if tb.sense.is_empty() { "sight".to_string() } else { tb.sense.clone() } } else { "hearing".to_string() };
                let open = !tb.result.is_null();
                let mut ask = false;
                ui::fold_open(ui, &format!("senses-try-{}", id), if sense == "hearing" { "Listen to a sound" } else { "Look at a picture" }, open, |ui| {
                    if b(&x, "sight") && b(&x, "hearing") {
                        let items = vec![("sight".to_string(), "a picture".to_string()), ("hearing".to_string(), "a sound".to_string())];
                        let mut sn = sense.clone();
                        ui.horizontal(|ui| { ui.label("Try"); if kit::pick(ui, &format!("senses-trysense-{}", id), &mut sn, &items, "") { tb.sense = sn; tb.path.clear(); } });
                    }
                    ui::text(ui, if sense == "hearing" { "Your own sound (WAV or MP3), its path" } else { "Your own picture (PNG, JPEG, WebP or GIF), its path" }, &mut tb.path, "Leave it empty to use a sample", 1000);
                    ui::text(ui, "Question", &mut tb.question, if sense == "hearing" { "What do you hear?" } else { "What is in this picture?" }, 500);
                    if ui::primary(ui, "Ask", !b(&tb.result, "busy")) { ask = true; }
                    let t = &tb.result;
                    if b(t, "busy") { kit::muted(ui, "Starting the model with its projector, then asking. This can take a minute..."); }
                    else if !s(t, "error").is_empty() { kit::error(ui, s(t, "error")); }
                    else if t.is_object() {
                        ui.label(format!("{}: {}", s(&x, "name"), s(t, "answer")));
                        kit::muted(ui, &format!("{} s{}", kit::num_text(&t["seconds"]), if b(t, "sample") { ", a built-in sample" } else { "" }));
                    }
                });
                if ask { self.try_it(net, &id, false); }
                ui.horizontal(|ui| {
                    if ui::secondary(ui, "Measure", !net.busy(&format!("measure:{}", id))) { self.measure(net, &id, false); }
                    let mut no = b(&x, "noEyes");
                    if ui.checkbox(&mut no, "Load without its projector").changed() { self.no_eyes(net, &id, no); }
                });
                kit::muted(ui, "Loading without it saves about the projector's size on the GPU, for a longer context.");
                if mine.is_some() {
                    if self.forget_ask == id {
                        match ui::confirm(ui, &format!("Remove {}?", s(&x, "name")), "The projector the Lab downloaded for it is deleted; a file of yours stays.", "Remove it", "Keep it", true) {
                            Some(true) => self.forget(net, &id), Some(false) => self.forget_ask.clear(), None => {}
                        }
                    } else if ui::link(ui, "Remove this pair") { self.forget_ask = id.clone(); }
                }
            });
        }
    }

    fn sharpen_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        ui::legend(ui, "3. Align (rented)");
        kit::muted(ui, &format!("Writes a Forge plan. It starts only from the Forge's purchase card, with the hours and dollars you type.{}", if b(&self.sv, "forgeReady") { "" } else { " The Forge cannot train a projector yet, so a plan saved now waits for the Forge update." }));
        let mut ch = false;
        ch |= ui::text(ui, "Run name", &mut self.form.run, "my-model-vision", 40);
        let mut sense = self.form.sense.clone();
        if ui::radio(ui, &mut sense, "sight", "Vision", "") | ui::radio(ui, &mut sense, "hearing", "Audio", "") { self.form.sense = sense; self.form.lessons.clear(); ch = true; }
        ui::legend(ui, "Method");
        for w in arr(&self.sv, "ways").to_vec() {
            ch |= ui::radio(ui, &mut self.form.way, s(&w, "id"), &format!("{} - about {} hours on a rented GPU", ui::plain_words(s(&w, "title")), kit::num_text(&w["hours"])), &ui::plain_words(s(&w, "what")));
        }
        ui::legend(ui, "The model's full-size weights");
        kit::muted(ui, "The rented GPU trains full-size weights, not the quantized file here.");
        ch |= ui::text(ui, "On Hugging Face", &mut self.form.brain_repo, "owner/name", 400);
        ch |= ui::text(ui, "Or its folder on the Forge's disk", &mut self.form.brain_dir, "/workspace/models/my-model", 200);
        let ear = self.form.sense == "hearing";
        let tower_label = if self.form.way == "heal" { format!("Where the {} encoder and projector come from, full size, on Hugging Face", if ear { "audio" } else { "vision" }) } else { format!("The ready-made {} encoder on Hugging Face", if ear { "audio" } else { "vision" }) };
        ch |= ui::text(ui, &tower_label, &mut self.form.tower, if ear { "openai/whisper-large-v3" } else { "Qwen/Qwen3.6-35B-A3B" }, 400);
        ui::legend(ui, "Datasets");
        if self.form.lessons.is_empty() { kit::muted(ui, "None yet."); }
        let mut rm = None;
        for (k, _, label) in &self.form.lessons { ui.horizontal(|ui| { ui.label(label); if ui::link(ui, "Remove") { rm = Some(k.clone()); } }); }
        if let Some(k) = rm { self.remove_lessons(&k); }
        let kind = if ear { "sounds" } else { "pictures" };
        if ui::link_on(ui, &format!("Add the built-in set ({} plain {} with captions)", kit::num_text(&self.sv["builtinLessons"]), kind), !net.busy("lessons-builtin")) { self.add_lessons(net, false); }
        ui.horizontal_wrapped(|ui| {
            ui::text(ui, &format!("A folder of your own: {}, each with a .txt caption of the same name", kind), &mut self.form.own_dir, "", 400);
            if ui::link_on(ui, "Add it", !self.form.own_dir.trim().is_empty() && !net.busy("lessons-dir")) { self.add_lessons(net, true); }
        });
        ui.horizontal(|ui| {
            ch |= ui::num(ui, "Hours you allow", &mut self.form.hours_max, 0.0, 200.0, 1.0);
            ch |= ui::num(ui, "Dollars you allow", &mut self.form.dollars_max, 0.0, 2000.0, 1.0);
        });
        if ch { self.dirty = Some(Instant::now()); }
        if !self.plan.is_null() { ui::lines(ui, &strs(&self.plan, "problems"), &strs(&self.plan, "notes")); }
        let ok = !self.plan.is_null() && arr(&self.plan, "problems").is_empty();
        ui.horizontal(|ui| {
            if ui::primary(ui, "Save the plan", ok && !net.busy("save")) { self.save(net); }
            if ui::link(ui, "Open Forge to start it") { net.open = Some("forge"); }
        });
        if !self.saved.is_empty() { ui.label(format!("Saved as {}. It is in the Forge's saved plans.", self.saved)); }
    }

    fn measure_ui(&self, ui: &mut Ui) {
        ui::legend(ui, "4. Measure");
        kit::muted(ui, "The picture pack (14 plain pictures) or sound pack (6 sounds), then the Lab's quick quiz, so you can see the text did not slip. Run it after you attach and again after you align. Scores are out of 100, temperature 0.");
        let m = arr(&self.sv, "measures");
        if m.is_empty() { kit::muted(ui, "Nothing measured yet. Press Measure next to a model in step 2."); return; }
        egui::Grid::new("senses-measures").striped(true).num_columns(5).show(ui, |ui| {
            for h in ["Model", "When", "Pictures", "Sounds", "Quick quiz"] { ui.label(widgets::strong(h, SMALL)); }
            ui.end_row();
            for r in m.iter().rev() {
                ui.label(s(r, "name")); ui.label(s(r, "when"));
                for k in ["sight", "hearing"] { let p = &r["packs"][k]; ui.label(if p.is_object() { kit::num_text(&p["score"]) } else { "-".into() }); }
                ui.label(kit::num_text(r.get("quiz").unwrap_or(&Value::Null)));
                ui.end_row();
            }
        });
    }
}

impl Tool for Senses {
    fn id(&self) -> &'static str { "senses" }
    fn title(&self) -> &'static str { "Multimodal projectors" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "image" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if tag == "hf-other" { self.other.looked(r); return; }
        if let Some(id) = tag.strip_prefix("check-cat:") { self.checks.insert(id.to_string(), match kit::settle(r) { Ok(v) => v, Err(e) => json!({ "error": e }) }); return; }
        if tag == "check-other" { self.other_res = match kit::settle(r) { Ok(v) => v, Err(e) => json!({ "error": e }) }; return; }
        if let Some(id) = tag.strip_prefix("try:") {
            let id = id.to_string();
            match kit::settle(r) {
                Ok(v) if b(&v, "needUnload") => { self.held = Some((Held::Try { brain: id.clone() }, strs(&v, "names"))); }
                Ok(v) => { self.tries.entry(id).or_default().result = v; }
                Err(e) => { self.tries.entry(id).or_default().result = json!({ "error": e }); }
            }
            return;
        }
        if let Some(id) = tag.strip_prefix("measure:") {
            match kit::settle(r) {
                Ok(v) if b(&v, "needUnload") => self.held = Some((Held::Measure { brain: id.to_string() }, strs(&v, "names"))),
                Ok(_) => { self.reload(net); net.reload_lab = true; }
                Err(e) => self.msg = e,
            }
            return;
        }
        let r = kit::settle(r);
        match tag {
            "view" => match r { Ok(v) => { self.sv = v; self.msg.clear(); } Err(e) => self.msg = e },
            "match" => match r { Ok(v) if !s(&v, "error").is_empty() => self.msg = s(&v, "error").to_string(), Ok(v) => self.matched = v, Err(e) => { self.msg = e; self.matched = Value::Null; } },
            "attach" => match r { Ok(_) => { self.matched = Value::Null; self.reload(net); net.reload_lab = true; } Err(e) => self.msg = e },
            "noeyes" | "forget" => { if let Err(e) = r { self.msg = e; } self.reload(net); }
            "lessons-builtin" | "lessons-dir" => {
                match r {
                    Ok(v) => {
                        let kind = if self.form.sense == "hearing" { "sounds" } else { "pictures" };
                        let (key, val, label) = if tag == "lessons-dir" {
                            (format!("d-{}", s(&v, "dir")), json!({ "dir": s(&v, "dir") }), format!("Your folder {}, {} with captions", s(&v, "dir"), kit::num_text(&v["count"])))
                        } else {
                            (format!("b-{}", self.form.sense), json!({ "file": s(&v, "file") }), format!("The built-in set, {} {}", kit::num_text(&v["count"]), kind))
                        };
                        if !self.form.lessons.iter().any(|(k, _, _)| *k == key) { self.form.lessons.push((key, val, label)); }
                    }
                    Err(e) => self.msg = e,
                }
                self.dirty = Some(Instant::now());
            }
            "plan" => match r { Ok(v) => self.plan = v, Err(e) => self.msg = e },
            "save" => match r { Ok(v) => { self.saved = s(&v, "file").to_string(); net.reload_lab = true; } Err(e) => self.msg = e },
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if s(ev, "type") == "lab-done" && !self.sv.is_null() { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        if self.sv.is_null() { if self.msg.is_empty() { kit::muted(ui, "Loading..."); } else { kit::error(ui, &self.msg); } return; }
        if let Some(t) = self.dirty {
            let wait = Duration::from_millis(350);
            if t.elapsed() >= wait && !net.busy("plan") { self.recheck(net); } else { ui.ctx().request_repaint_after(wait); }
        }
        // While a Lab job runs, look again every few seconds so the steps move.
        if b(&self.sv, "busy") {
            let every = Duration::from_secs(3);
            if self.polled.is_none_or(|t| t.elapsed() >= every) && !net.busy("view") { self.polled = Some(Instant::now()); self.reload(net); }
            ui.ctx().request_repaint_after(every);
        }
        kit::title(ui, "Multimodal projectors", "Multimodal projector (mmproj) attach and alignment.");
        ui::para(ui, "A model that sees is a text model plus a small projector file: a vision encoder, and a projector that maps what it saw into the model's own token space. Audio is the same with an audio encoder. Removing it is just not loading that file. Adding it is borrowing a projector from a relative, trying it here for free, and aligning it on a rented GPU if it is blurry.");
        egui::CollapsingHeader::new("Limits").id_salt("senses-limits").show(ui, |ui| {
            for l in ["A projector costs memory: about 1 GB on the GPU for a common vision encoder, and a little time for every picture.", "A projector only fits a model from the same family, at the same size. One from another family needs a new projector trained (rented).", "Handhelds can carry a small vision encoder, not a big one.", "A heavily pruned model may need a longer alignment to see well.", "Speaking aloud is different: text-to-speech reads the words aloud."] { ui.label(l); }
        });
        if let Some((_, names)) = self.held.clone() {
            if let Some(go) = ui::confirm(ui, &format!("{} {} on the GPU. Unload to make room?", names.join(", "), if names.len() == 1 { "is" } else { "are" }), "", "Unload and go", "Not now", false) {
                self.answer_held(net, go);
            }
        }
        if b(&self.sv, "busy") {
            ui.horizontal(|ui| { badge(ui, Status::Busy, "Working"); kit::muted(ui, "The Lab is working on a job. Its steps are in Lab jobs."); if ui::link(ui, "Open Lab jobs") { net.open = Some("overview"); } });
        }
        kit::card(ui, |ui| self.find_ui(ui, net));
        kit::card(ui, |ui| self.try_ui(ui, net));
        kit::card(ui, |ui| self.sharpen_ui(ui, net));
        kit::card(ui, |ui| self.measure_ui(ui));
        kit::error(ui, &self.msg.clone());
    }
}
