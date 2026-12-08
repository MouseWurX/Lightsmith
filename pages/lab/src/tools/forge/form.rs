//! The New Forge run form (Bob's lab-forge.js formHtml): the model to start from, the models to make, skills to
//! protect, running files, datasets and the dataset library, reasoning traces and personality, the protocol's extra
//! training methods, healing fine-tune settings and the caps. Every change rechecks the plan with the brain.
use super::data;
use super::source::{Act, Source, What};
use super::ui;
use super::Forge;
use crate::kit::{self, arr, b, s, strs, Net};
use egui::Ui;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Rung { pub name: String, pub nickname: String, pub how: String, pub keep: f64, pub keep_file: String, pub fold: bool }

impl Default for Rung { fn default() -> Self { Rung { name: String::new(), nickname: String::new(), how: "number".into(), keep: 128.0, keep_file: String::new(), fold: false } } }

/// The rented ways that wait on the Forge's own steps (blend, stitch, fewer experts). Each is off until ticked.
#[derive(Clone, Debug, PartialEq)]
pub struct MoreWays {
    pub blend: bool, pub blend_with: String, pub blend_share: f64,
    pub stitch: bool, pub stitch_picked: Vec<String>, pub stitch_more: String,
    pub fewer: bool, pub fewer_k: f64, pub fewer_check: String,
}

impl Default for MoreWays {
    fn default() -> Self {
        MoreWays { blend: false, blend_with: String::new(), blend_share: 0.5, stitch: false, stitch_picked: vec![], stitch_more: String::new(), fewer: false, fewer_k: 4.0, fewer_check: String::new() }
    }
}

impl MoreWays {
    /// The models to stitch: the Forge's ticked ones, then the typed Hugging Face names (comma or line separated).
    pub fn stitch_experts(&self) -> Vec<String> {
        let mut v = self.stitch_picked.clone();
        v.extend(self.stitch_more.split([',', '\n']).map(str::trim).filter(|x| !x.is_empty()).map(String::from));
        v
    }
    pub fn check_at(&self) -> Vec<f64> { self.fewer_check.split([',', ' ']).filter_map(|x| x.trim().parse::<f64>().ok()).collect() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heal { pub experts: String, pub epochs: f64, pub learn: String, pub thinking_weight: f64, pub odds_cover: String }

/// "Train the whole model first" (the plan's train_teacher): off unless ticked.
#[derive(Clone, Debug, PartialEq)]
pub struct Train { pub on: bool, pub name: String, pub nickname: String, pub experts: String, pub epochs: f64, pub hours: f64 }

impl Default for Train { fn default() -> Self { Train { on: false, name: String::new(), nickname: String::new(), experts: "full".into(), epochs: 1.0, hours: 0.0 } } }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Parts { pub off_categories: Vec<String>, pub off_sources: Vec<String>, pub off_thinking: Vec<String>, pub path_name: String }

#[derive(Clone, Debug, PartialEq)]
pub struct Target { pub name: String, pub jobs: String, pub weight: f64 }

#[derive(Clone, Debug, PartialEq)]
pub struct Ways { pub pref: String, pub pairs: String, pub onpolicy: f64, pub grpo: bool, pub grpo_hours: f64, pub targets: Vec<Target>, pub surgery: String }

#[derive(Clone, Debug, PartialEq)]
pub struct Thinking { pub mode: String, pub shares: Vec<(String, f64)>, pub own: String, pub own_share: f64, pub personality: BTreeMap<String, BTreeMap<String, f64>> }

#[derive(Clone, Debug, PartialEq)]
pub struct ForgeForm {
    pub base: String,
    pub run: String,
    pub rungs: Vec<Rung>,
    pub strong: Vec<String>,
    pub quants: Vec<String>,
    pub heal: Heal,
    pub teach: BTreeMap<String, f64>,
    pub thinking: Thinking,
    pub hours_max: f64,
    pub dollars_max: f64,
    pub note: String,
    pub brain_pick: String,
    pub brain_source: Source,
    pub lesson_sets: Vec<String>,
    pub lesson_parts: BTreeMap<String, Parts>,
    pub lessons: Vec<Source>,
    pub ways: Ways,
    pub more: MoreWays,
    pub train: Train,
    /// Ergo only: measure the experts (picks, REAP scores, output similarity) on the whole model and make nothing.
    pub ergo_measure: bool,
}

impl Default for ForgeForm {
    fn default() -> Self {
        let personality = ["alignment", "rules", "mood"].iter().map(|k| (k.to_string(), BTreeMap::new())).collect();
        ForgeForm {
            base: String::new(), run: String::new(), rungs: vec![Rung::default()], strong: vec![], quants: vec!["Q4_K_M".into()],
            heal: Heal { experts: "lora".into(), epochs: 1.0, learn: "answer".into(), thinking_weight: 0.5, odds_cover: "answer".into() },
            teach: BTreeMap::new(),
            thinking: Thinking { mode: "blend".into(), shares: vec![], own: String::new(), own_share: 0.0, personality },
            hours_max: 0.0, dollars_max: 0.0, note: String::new(), brain_pick: String::new(), brain_source: Source::new("hf"),
            lesson_sets: vec![], lesson_parts: BTreeMap::new(), lessons: vec![],
            ways: Ways { pref: "off".into(), pairs: String::new(), onpolicy: 0.0, grpo: false, grpo_hours: 1.5, targets: vec![], surgery: String::new() },
            more: MoreWays::default(),
            train: Train::default(),
            ergo_measure: false,
        }
    }
}

impl ForgeForm {
    pub fn share(&self, name: &str) -> f64 { self.thinking.shares.iter().find(|(k, _)| k == name).map(|x| x.1).unwrap_or(0.0) }
    pub fn set_share(&mut self, name: &str, v: f64) {
        if let Some(x) = self.thinking.shares.iter_mut().find(|(k, _)| k == name) { x.1 = v; } else { self.thinking.shares.push((name.into(), v)); }
    }
    pub fn teach_of(&self, id: &str) -> f64 { self.teach.get(id).copied().unwrap_or(0.0) }

    /// Starts the thinking from a bundle (Bob's `forge-bundle`).
    pub fn use_bundle(&mut self, i: usize) {
        let Some(bd) = data::bundles().get(i) else { return };
        self.thinking.shares = bd.shares.clone();
        if bd.switch { self.thinking.mode = "switch".into(); }
        if !bd.mood.is_empty() { self.thinking.personality.insert("mood".into(), BTreeMap::from([(bd.mood.to_lowercase(), 100.0)])); }
        if self.teach_of("thinking") <= 0.0 { self.teach.insert("thinking".into(), 50.0); }
    }

    /// Adds a model made from the last one (Bob's "Add a brain made from the last one").
    pub fn add_rung(&mut self) {
        if self.rungs.len() >= 4 { return; }
        let last = self.rungs.last().map(|r| r.keep).unwrap_or(128.0);
        let last = if last > 0.0 { last } else { 128.0 };
        self.rungs.push(Rung { how: "cover".into(), keep: (last * 0.7).round().max(8.0), ..Rung::default() });
    }

    /// The form as the brain reads it (Bob's `sendForm`).
    pub fn to_json(&self) -> Value {
        let num_map = |m: &BTreeMap<String, f64>| Value::Object(m.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<Map<_, _>>());
        let mut v = json!({
            "base": self.base, "run": self.run,
            "rungs": self.rungs.iter().map(|r| { let mut o = json!({ "name": r.name, "nickname": r.nickname, "how": r.how, "keep": r.keep, "keepFile": r.keep_file }); if r.fold { o["fold"] = json!(true); } o }).collect::<Vec<_>>(),
            "strong": self.strong, "quants": self.quants,
            "ergo": { "measure": self.ergo_measure },
            "train": { "on": self.train.on, "name": self.train.name, "nickname": self.train.nickname, "experts": self.train.experts, "epochs": self.train.epochs, "hours": self.train.hours },
            "heal": { "experts": self.heal.experts, "epochs": self.heal.epochs, "learn": self.heal.learn, "thinking_weight": self.heal.thinking_weight, "odds_cover": self.heal.odds_cover },
            "teach": num_map(&self.teach),
            "thinking": {
                "mode": self.thinking.mode,
                "paths": self.thinking.shares.iter().filter(|(_, v)| *v > 0.0).map(|(k, v)| json!({ "name": k, "share": v })).collect::<Vec<_>>(),
                "own": self.thinking.own, "ownShare": self.thinking.own_share,
                "personality": Value::Object(self.thinking.personality.iter().map(|(k, m)| (k.clone(), num_map(m))).collect()),
            },
            "hours_max": self.hours_max, "dollars_max": self.dollars_max, "note": self.note,
            "brain": { "pick": self.brain_pick, "source": if self.brain_pick == "source" { self.brain_source.out() } else { Value::Null } },
            "lessonSets": self.lesson_sets,
            "lessonParts": Value::Object(self.lesson_parts.iter().map(|(k, p)| (k.clone(), json!({ "offCategories": p.off_categories, "offSources": p.off_sources, "offThinking": p.off_thinking, "pathName": p.path_name }))).collect()),
            "lessons": self.lessons.iter().map(Source::out).filter(|v| !v.is_null()).collect::<Vec<_>>(),
            "ways": { "pref": self.ways.pref, "pairs": self.ways.pairs, "onpolicy": self.ways.onpolicy, "grpo": self.ways.grpo, "grpoHours": self.ways.grpo_hours,
                      "targets": self.ways.targets.iter().map(|t| json!({ "name": t.name, "jobs": t.jobs, "weight": t.weight })).collect::<Vec<_>>(), "surgery": self.ways.surgery },
        });
        // The ways that wait on the Forge go only when ticked, so a form without them reads as before.
        let m = &self.more;
        if m.blend { v["blend"] = json!({ "with": m.blend_with, "share": m.blend_share }); }
        if m.stitch { v["stitch"] = json!({ "experts": m.stitch_experts() }); }
        if m.fewer { v["fewer"] = json!({ "top_k": m.fewer_k, "check_at": m.check_at() }); }
        v
    }
}

/// How many lessons of a set are left with the picked parts ticked off.
pub fn left_of(parts: &Value, pk: &Parts) -> f64 {
    let Some(cells) = parts.get("cells").and_then(Value::as_object) else { return 0.0 };
    cells.iter().fold(0.0, |acc, (k, v)| {
        let mut it = k.split('\t');
        let (c, so, t) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
        if pk.off_categories.iter().any(|x| x == c) || pk.off_sources.iter().any(|x| x == so) || pk.off_thinking.iter().any(|x| x == t) { acc } else { acc + v.as_f64().unwrap_or(0.0) }
    })
}

const QUANTS: [(&str, &str); 4] = [("Q4_K_M", "Q4_K_M (recommended)"), ("Q3_K_M", "Q3_K_M (for 8 GB or less)"), ("Q5_K_M", "Q5_K_M"), ("Q6_K", "Q6_K")];

impl Forge {
    /// The form, drawn. Changes mark the plan for a recheck.
    pub(super) fn form_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let r = ui.label(kit_title("New Forge run"));
        if std::mem::take(&mut self.scroll_form) { r.scroll_to_me(Some(egui::Align::TOP)); }
        kit::muted(ui, "Fill this in and the Lab writes the plan the Forge reads. Saving a plan costs nothing and rents nothing.");
        let mut changed = false;
        kit::card(ui, |ui| { changed |= self.brain_ui(ui, net); });
        changed |= ui::text(ui, "Run name", &mut self.form.run, "my-first-run", 40);
        let rungs = self.form.rungs.len();
        let mut remove = None;
        for i in 0..rungs { kit::card(ui, |ui| { let (c, rm) = self.rung_ui(ui, i); changed |= c; if rm { remove = Some(i); } }); }
        if let Some(i) = remove { self.form.rungs.remove(i); changed = true; }
        if rungs < 4 && ui::link(ui, "Add a model made from the last one") { self.form.add_rung(); changed = true; }

        let skills = kit::strs(&self.fv, "skills");
        if !skills.is_empty() {
            ui::legend(ui, "Skills to protect most (whole run)");
            let items: Vec<(String, String)> = skills.iter().map(|k| (k.clone(), k.clone())).collect();
            changed |= kit::checks(ui, &items, &mut self.form.strong);
        }
        ui::legend(ui, "Running files (quantization)");
        let items: Vec<(String, String)> = QUANTS.iter().map(|(a, l)| (a.to_string(), l.to_string())).collect();
        changed |= kit::checks(ui, &items, &mut self.form.quants);

        kit::card(ui, |ui| { changed |= self.lessons_ui(ui, net); });
        kit::card(ui, |ui| { changed |= self.thinking_ui(ui); });
        kit::card(ui, |ui| { changed |= self.ways_ui(ui, net); });
        kit::card(ui, |ui| { changed |= self.more_ways_ui(ui); });
        if self.check.get("ergo").is_some_and(|v| v.is_object()) { kit::card(ui, |ui| { changed |= self.ergo_ui(ui); }); }
        kit::card(ui, |ui| { changed |= self.train_ui(ui); });
        kit::card(ui, |ui| {
            ui::legend(ui, "Healing fine-tune (teaching back)");
            let h = &mut self.form.heal.experts;
            changed |= ui::radio(ui, h, "lora", "LoRA (recommended)", "Light: trains small adapters on every layer and the experts.");
            changed |= ui::radio(ui, h, "full", "Full fine-tune", "Trains every weight of each cut model. The Forge fits this on one card, so keep it for small cuts; to train every expert of a big model, use Train the whole model first.");
            changed |= ui::radio(ui, h, "frozen", "Experts frozen", "Only the rest of the model is trained.");
            changed |= ui::num_hint(ui, "Epochs", &mut self.form.heal.epochs, 0.25, 3.0, 0.25, "One full epoch is the rule. The Lab sets each model's time limit a third above the estimate, so an epoch is never cut short.");
        });
        kit::card(ui, |ui| {
            ui::legend(ui, "Caps");
            ui.horizontal(|ui| {
                changed |= ui::num(ui, "Hours, at most", &mut self.form.hours_max, 0.0, 72.0, 0.5);
                changed |= ui::num(ui, "Dollars, at most", &mut self.form.dollars_max, 0.0, 500.0, 1.0);
            });
            kit::muted(ui, "They start at 0, and the Lab never suggests a number. A plan with a 0 cap can be saved and read, but never started.");
        });
        if changed { self.touch(); }

        if !self.check.is_null() {
            kit::card(ui, |ui| {
                let probs = strs(&self.check, "problems");
                if probs.is_empty() { ui.label(format!("Ready to save. Healing takes about {} hours on the GPU.", kit::num_text(self.check.get("hours").unwrap_or(&Value::Null)))); }
                else { ui.label(kit_strong("Before it can be saved:")); }
                ui::lines(ui, &probs, &strs(&self.check, "notes"));
            });
        }
        ui.horizontal(|ui| {
            let ok = !self.check.is_null() && arr(&self.check, "problems").is_empty();
            if ui::primary(ui, "Save the plan", ok && !net.busy("save")) { self.save(net); }
            if ui::link(ui, if self.show_plan { "Hide the plan" } else { "Show the plan" }) { self.toggle_plan(net); }
        });
        if !self.saved.is_empty() { kit::muted(ui, &format!("Saved as {} in the Lab's forge-plans folder.", self.saved)); }
        if self.show_plan {
            let t = s(&self.check, "text");
            ui::pre(ui, "forge-plan-text", if t.is_empty() { "Choose a Forge plan to start from first." } else { t }, 320.0);
        }
    }

    /// Ergo (shown only when the model to start from is Ergo): the cards it rents, how big a cut its heal fits, and the
    /// measure-only run whose counts the cuts and merges are made from.
    fn ergo_ui(&mut self, ui: &mut Ui) -> bool {
        let e = self.check["ergo"].clone();
        ui::legend(ui, "Amazon Ergo");
        kit::muted(ui, &format!("Ergo runs on {} cards of {} GB on one machine, about ${} an hour. A BF16 heal fits cuts keeping up to {} experts a layer (edge layers included); wider cuts heal with the experts frozen in 4 bits.",
            kit::num_text(&e["cards"]), s(&e, "card"), kit::num_text(&e["perHour"]), kit::num_text(&e["maxKeep"])));
        ui::tick(ui, &mut self.form.ergo_measure, "Measure the experts only", "Counts every expert's picks, REAP scores and how alike their outputs are, on the whole model, and makes nothing. Cut and merge from those counts in the next run.")
    }

    /// "Train the whole model first": every weight of every expert, sized onto rented cards by the brain.
    fn train_ui(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui::legend(ui, "Train the whole model first");
        let t = &mut self.form.train;
        changed |= ui::tick(ui, &mut t.on, "Train the whole model on every lesson before anything else", "It becomes the teacher for the rest of the run. With no models to make above, the run ends when it comes home.");
        if t.on {
            changed |= ui::text(ui, "Name of the trained model", &mut t.name, "35Bob", 24);
            changed |= ui::text(ui, "Nickname (optional)", &mut t.nickname, "", 24);
            let h = &mut t.experts;
            changed |= ui::radio(ui, h, "full", "Every weight, every expert", "Trains the whole model, each expert included. Big mixture-of-experts models need several rented cards; the Lab sizes them below.");
            changed |= ui::radio(ui, h, "lora", "Light (LoRA)", "Small add-ons on every layer and the experts. Fits on one card.");
            changed |= ui::radio(ui, h, "frozen", "Experts left alone", "Only the rest of the model is trained.");
            changed |= ui::num_hint(ui, "Epochs", &mut t.epochs, 0.25, 3.0, 0.25, "One full epoch is the rule.");
            changed |= ui::num_hint(ui, "Hours, at least", &mut t.hours, 0.0, 72.0, 0.5, "0 lets the Lab set it: a third above its estimate, so an epoch is never cut short.");
            kit::muted(ui, "Lessons teach skills and style. Facts come from lookup, never from training.");
            if let Some(tr) = self.check.get("train").filter(|v| v.is_object()) { need_ui(ui, tr); }
        }
        changed
    }

    fn brain_ui(&mut self, ui: &mut Ui, net: &mut Net) -> bool {
        let mut changed = false;
        ui::legend(ui, "The model to start from");
        let mut items: Vec<(String, String)> = vec![(String::new(), "(choose a model)".into())];
        for m in arr(&self.fv, "brains") {
            let files = strs(m, "files");
            items.push((format!("forge:{}", s(m, "name")), format!("{} (made by the Forge){}", s(m, "name"), if files.is_empty() { String::new() } else { format!(" - {}", files.join(", ")) })));
        }
        items.push(("source".into(), "Another model: on this computer, on Hugging Face, or at a link".into()));
        changed |= kit::pick(ui, "forge-brain", &mut self.form.brain_pick, &items, "(choose a model)");
        if self.form.brain_pick == "source" {
            match self.form.brain_source.row(ui, "forge-brainsrc", "Where it is", What::Model, false, "") {
                Act::Look => self.look(net, None),
                Act::Changed => changed = true,
                _ => {}
            }
        }
        kit::muted(ui, "A model from Hugging Face or a link is downloaded on the rented GPU, never here. One from this computer is uploaded to the GPU first, so a small one is quicker. A model the Forge made can only start a run when its full weights are on the Forge's drive; Start says if they are not.");
        let plans: Vec<(String, String)> = arr(&self.fv, "plans").iter().map(|p| (s(p, "id").to_string(), format!("{} - {}", s(p, "id"), strs(p, "rungs").join(", ")))).collect();
        ui.horizontal(|ui| { ui.label("Forge settings to copy"); changed |= kit::pick(ui, "forge-base", &mut self.form.base, &plans, "(no Forge plans)"); });
        kit::muted(ui, "The skills list, the dataset mix and the GPU settings come from this Forge plan. Everything on this page is yours.");
        changed
    }

    fn rung_ui(&mut self, ui: &mut Ui, i: usize) -> (bool, bool) {
        let files = arr(&self.fv, "keepFiles").to_vec();
        let prev = if i > 0 { let p = &self.form.rungs[i - 1].name; if p.is_empty() { format!("model {}", i) } else { p.clone() } } else { String::new() };
        let r = &mut self.form.rungs[i];
        let mut changed = false;
        ui::legend(ui, &if i == 0 { format!("Model {}, pruned from the teacher", i + 1) } else { format!("Model {}, made from {}", i + 1, prev) });
        ui.horizontal(|ui| {
            changed |= ui::text(ui, "Name", &mut r.name, "model-20b", 24);
            changed |= ui::text(ui, "Nickname", &mut r.nickname, "optional", 24);
        });
        changed |= ui::radio(ui, &mut r.how, "number", "Keep a number of experts in each layer", "");
        changed |= ui::radio(ui, &mut r.how, "cover", "Keep every skill covered", "Coverage-based expert pruning.");
        changed |= ui::radio_on(ui, &mut r.how, "file", "Use a keep file from the Lab", if files.is_empty() { "None yet: prune or map a model in the Lab first." } else { "" }, !files.is_empty());
        if r.how == "file" {
            let items: Vec<(String, String)> = files.iter().map(|k| (s(k, "id").to_string(), format!("{} - {} experts, {} layers", s(k, "name"), kit::num_text(&k["experts"]), kit::num_text(&k["layers"])))).collect();
            ui.horizontal(|ui| { ui.label("Keep file"); changed |= kit::pick(ui, &format!("forge-r-{}-file", i), &mut r.keep_file, &items, "(pick one)"); });
        } else {
            changed |= ui::num(ui, if r.how == "cover" { "At most this many experts" } else { "Experts in each layer" }, &mut r.keep, 4.0, 256.0, 1.0);
        }
        changed |= ui::tick(ui, &mut r.fold, "Fold the dropped experts in (expert merging)", "Each expert the cut drops is blended into the kept expert most like it, instead of thrown away. Unproven in our lab, as we have yet to test: make one model both ways and compare.");
        let rm = self.form.rungs.len() > 1 && ui::link(ui, "Remove this model");
        (changed, rm)
    }

    fn lessons_ui(&mut self, ui: &mut Ui, net: &mut Net) -> bool {
        let mut changed = false;
        ui::legend(ui, "Datasets to train on");
        kit::muted(ui, "The plan's own datasets are always used. Add more here.");
        let sets = arr(&self.fv, "lessonSets").to_vec();
        if sets.is_empty() { kit::muted(ui, "No datasets in the Lab yet. Datasets writes them, or add one below."); }
        for x in &sets {
            let id = s(x, "id").to_string();
            let mut on = self.form.lesson_sets.contains(&id);
            let detail = format!("{} lessons, {}", kit::num_text(&x["count"]), if b(x, "added") {
                format!("added from {}{}", if s(x, "source").is_empty() { "elsewhere" } else { s(x, "source") }, if s(x, "license").is_empty() { ", no licence: keep what you make private".to_string() } else { format!(", licence {}", s(x, "license")) })
            } else { "written or built in the Lab".into() });
            if ui::tick(ui, &mut on, s(x, "name"), &detail) {
                changed = true;
                if on { self.form.lesson_sets.push(id.clone()); } else { self.form.lesson_sets.retain(|v| v != &id); }
            }
            let parts = &x["parts"];
            if on && parts.is_object() { changed |= self.parts_ui(ui, &id, parts); }
        }
        // The dataset library: add a set from a file here or from Hugging Face.
        ui::fold_open(ui, "forge-lib", "Add a dataset to the Lab", !self.lib.msg.is_empty(), |ui| {
            kit::muted(ui, "A file on this computer (.jsonl or .json), or one file of a Hugging Face dataset, like owner/name:data/train.jsonl. The Lab converts it to its own format and breaks it into parts by what it teaches, where it came from, and whether it shows its reasoning. Nothing is uploaded.");
            ui::text(ui, "Where it is", &mut self.lib.from, "/lessons/set.jsonl or owner/name:file.jsonl", 400);
            ui::text(ui, "Name", &mut self.lib.name, "(from the file)", 60);
            let busy = net.busy("lib-add");
            if ui::primary(ui, if busy { "Adding..." } else { "Add it" }, !busy) { self.library_add(net); }
            if !self.lib.msg.is_empty() { ui.label(&self.lib.msg); }
        });
        let mut remove = None;
        for i in 0..self.form.lessons.len() {
            match self.form.lessons[i].row(ui, &format!("forge-lesson-{}", i), &format!("Dataset {}", i + 1), What::Dataset, true, "") {
                Act::Look => self.look(net, Some(i)),
                Act::Remove => remove = Some(i),
                Act::Changed => changed = true,
                Act::None => {}
            }
        }
        if let Some(i) = remove { self.form.lessons.remove(i); changed = true; }
        if self.form.lessons.len() < 4 && ui::link(ui, "Add a dataset from somewhere else") { self.form.lessons.push(Source::new("hf")); }
        kit::muted(ui, "Datasets from Hugging Face or a link are downloaded here and converted to the Lab's format before the run. Formats read: chat messages, instruction and output, prompt and response, question and answer; files .jsonl, .json, .csv and .parquet.");
        changed
    }

    fn parts_ui(&mut self, ui: &mut Ui, id: &str, parts: &Value) -> bool {
        let mut changed = false;
        let open = self.lib.open.contains(id);
        let pk = self.form.lesson_parts.entry(id.to_string()).or_default();
        ui.horizontal(|ui| {
            if ui::link(ui, if open { "Hide its parts" } else { "Pick its parts" }) { if open { self.lib.open.remove(id); } else { self.lib.open.insert(id.to_string()); } }
            kit::muted(ui, &format!("{} of {} lessons picked", kit::num_text(&json!(left_of(parts, pk))), kit::num_text(&parts["total"])));
        });
        if !open { return false; }
        for (axis, title) in [("categories", "What it teaches"), ("sources", "Where it came from"), ("thinking", "Reasoning")] {
            let list = arr(parts, axis);
            if list.is_empty() { continue; }
            ui::legend(ui, title);
            ui.horizontal_wrapped(|ui| {
                for p in list {
                    let pid = s(p, "id").to_string();
                    let off = match axis { "categories" => &mut pk.off_categories, "sources" => &mut pk.off_sources, _ => &mut pk.off_thinking };
                    let mut on = !off.contains(&pid);
                    if ui.checkbox(&mut on, format!("{} ({})", s(p, "label"), kit::num_text(&p["count"]))).changed() {
                        changed = true;
                        if on { off.retain(|x| x != &pid); } else { off.push(pid); }
                    }
                }
            });
        }
        changed |= ui::text(ui, "Train its reasoning as a path called", &mut pk.path_name, "(leave empty to blend it in)", 40);
        kit::muted(ui, "With a name, the lessons that show their reasoning are tagged \"Think: name\", so the model reasons this way only when a chat asks for it. Lessons that answer straight away are trained with reasoning off.");
        changed
    }

    fn thinking_ui(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui::legend(ui, "What to train (shares of the dataset)");
        for (id, label, hint) in data::teach() {
            let mut v = self.form.teach_of(id);
            if ui::num_hint(ui, label, &mut v, 0.0, 100.0, 5.0, hint) { self.form.teach.insert(id.clone(), v); changed = true; }
        }
        kit::muted(ui, "Thinking and Voice are each out of 100. Answers, tools, coding and writing share the dataset between them. 0 leaves it out.");
        if self.form.teach_of("thinking") > 0.0 {
            ui::legend(ui, "Reasoning traces (chain-of-thought SFT)");
            let names: Vec<(String, String)> = data::bundles().iter().enumerate().map(|(i, bd)| (i.to_string(), format!("{}{}", bd.name, if bd.switch { " (as a switch)" } else { "" }))).collect();
            let mut pick = String::new();
            ui.horizontal(|ui| { ui.label("Start from a set"); if kit::pick(ui, "forge-bundle", &mut pick, &names, "(none)") { if let Ok(i) = pick.parse() { self.form.use_bundle(i); changed = true; } } });
            let m = &mut self.form.thinking.mode;
            changed |= ui::radio(ui, m, "blend", "Blend", "One mixed habit, always on.");
            changed |= ui::radio(ui, m, "switch", "Switch", "Each path trained on its own, picked at chat time (\"Think: critical\").");
            changed |= ui::radio(ui, m, "both", "Both", "A blended habit, and each path on call.");
            let picked = self.form.thinking.shares.iter().filter(|(_, v)| *v > 0.0).count();
            kit::muted(ui, &format!("{} thought path{} picked. Give each a share; 0 leaves it out.", picked, if picked == 1 { "" } else { "s" }));
            if self.form.thinking.mode == "blend" {
                for (a, c) in data::clashes(&self.form.thinking.shares) { kit::muted(ui, &format!("{} and {} pull against each other above 30 in a blend; fine as a switch.", a, c)); }
            }
            for (gi, g) in data::groups().iter().enumerate() {
                let n = g.paths.iter().filter(|p| self.form.share(&p.name) > 0.0).count();
                let title = if n > 0 { format!("{} ({} picked)", g.title, n) } else { g.title.clone() };
                egui::CollapsingHeader::new(title).id_salt(("forge-group", gi)).default_open(n > 0).show(ui, |ui| {
                    if !g.note.is_empty() { kit::muted(ui, &g.note); }
                    for p in &g.paths {
                        let mut v = self.form.share(&p.name);
                        let label = format!("{}{}", p.name, if p.kind == "switch" { " (best as a switch)" } else { "" });
                        let hint = if p.like.is_empty() { p.style.clone() } else { format!("{}. {}", p.like, p.style) };
                        if ui::num_hint(ui, &label, &mut v, 0.0, 100.0, 5.0, &hint) { self.form.set_share(&p.name, v); changed = true; }
                    }
                });
            }
            ui.horizontal(|ui| {
                changed |= ui::text(ui, "Your own path", &mut self.form.thinking.own, "One line: how should it think?", 200);
                changed |= ui::num(ui, "Share", &mut self.form.thinking.own_share, 0.0, 100.0, 5.0);
            });
            ui::legend(ui, "Personality");
            kit::muted(ui, "Tone and character, crossed with the paths above.");
            for (key, title, rows) in data::personality() {
                egui::CollapsingHeader::new(*title).id_salt(("forge-pers", *key)).show(ui, |ui| {
                    for (id, label, hint) in rows {
                        let m = self.form.thinking.personality.entry(key.to_string()).or_default();
                        let mut v = m.get(id).copied().unwrap_or(0.0);
                        if ui::num_hint(ui, label, &mut v, 0.0, 100.0, 5.0, hint) { m.insert(id.clone(), v); changed = true; }
                    }
                });
            }
        }
        ui::legend(ui, "Learn from");
        let l = &mut self.form.heal.learn;
        changed |= ui::radio(ui, l, "answer", "The answers", "How it has always worked.");
        changed |= ui::radio(ui, l, "thinking", "The reasoning", "The steps before the answer.");
        changed |= ui::radio(ui, l, "both", "Both", "The reasoning counts half as much by default, so the answers are not drowned out.");
        if self.form.heal.learn != "answer" { changed |= ui::num(ui, "Reasoning loss weight", &mut self.form.heal.thinking_weight, 0.05, 2.0, 0.05); }
        let mut both = self.form.heal.odds_cover == "both";
        if ui::tick(ui, &mut both, "Distil the teacher's token probabilities during reasoning too", "Teaches far more, but the teacher's scoring takes much longer and starts over.") {
            self.form.heal.odds_cover = if both { "both".into() } else { "answer".into() }; changed = true;
        }
        changed
    }

    fn ways_ui(&mut self, ui: &mut Ui, net: &mut Net) -> bool {
        let mut changed = false;
        ui::legend(ui, "Extra training methods");
        kit::muted(ui, "Each is off until you pick it, and each is measured on the held-out chats: a method only stays if it does better.");
        let prefs: Vec<(String, String)> = [("off", "Off"), ("orpo", "ORPO: mixed into the healing fine-tune"), ("dpo", "DPO: a short pass after it"), ("kto", "KTO: from marked answers, no pairs needed")].iter().map(|(a, l)| (a.to_string(), l.to_string())).collect();
        ui.horizontal(|ui| { ui.label("Preference pairs"); changed |= kit::pick(ui, "forge-w-pref", &mut self.form.ways.pref, &prefs, "Off"); });
        let mut pairs: Vec<(String, String)> = vec![(String::new(), if self.pairs.is_empty() { "(none yet: make them in Training protocol)".into() } else { "(pick)".into() })];
        pairs.extend(self.pairs.iter().map(|x| (s(x, "id").to_string(), format!("{} - {} pairs, {} marked", s(x, "id"), kit::num_text(&x["pairs"]), kit::num_text(&x["marked"])))));
        ui.horizontal(|ui| {
            ui.label("Pairs to learn from");
            changed |= kit::pick(ui, "forge-w-pairs", &mut self.form.ways.pairs, &pairs, "(pick)");
            if ui::link(ui, "Training protocol") { net.open = Some("protocol"); }
        });
        changed |= ui::num_hint(ui, "On-policy distillation, % of lessons", &mut self.form.ways.onpolicy, 0.0, 50.0, 5.0, "The student writes its own answer and the teacher scores it. 0 is off.");
        changed |= ui::tick(ui, &mut self.form.ways.grpo, "GRPO reward pass on tool calls", "After the healing fine-tune. Kept only if no target drops.");
        changed |= ui::num(ui, "Reward pass hours per model", &mut self.form.ways.grpo_hours, 0.25, 6.0, 0.25);
        ui::legend(ui, "Targets");
        kit::muted(ui, "Groups of lesson kinds, each with its own weight and its own grade. None means one target, everything.");
        let mut remove = None;
        for (i, t) in self.form.ways.targets.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                changed |= ui::text(ui, "Target", &mut t.name, "facts", 24);
                changed |= ui::text(ui, "Kinds of lesson (jobs)", &mut t.jobs, "straight-facts, knowledge", 300);
                changed |= ui::num(ui, "Weight", &mut t.weight, 0.0, 5.0, 0.25);
                if ui::link(ui, "Remove") { remove = Some(i); }
            });
        }
        if let Some(i) = remove { self.form.ways.targets.remove(i); changed = true; }
        if self.form.ways.targets.len() < 8 && ui::link(ui, "Add a target") { self.form.ways.targets.push(Target { name: String::new(), jobs: String::new(), weight: 1.0 }); changed = true; }
        changed |= ui::area(ui, "Model surgery edits to bake in (optional)", &mut self.form.ways.surgery, "[{\"layer\": 12, \"expert\": 37, \"scale\": 0.8}]", 8000, 3);
        kit::muted(ui, "Scale single neurons, whole experts or attention heads up or down in every model this run makes. Only bake what a live sweep showed helps and hurts nothing; pressing Start on the purchase card is your go.");
        changed
    }
}

impl Forge {
    /// The rented ways that wait on the Forge: each card says whether this Forge can run it yet.
    fn more_ways_ui(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui::legend(ui, "More ways to make a model");
        kit::muted(ui, "Each is off until you tick it. A plan with a way the Forge can't run yet can be saved, but its purchase card won't start it.");
        let methods = arr(&self.fv, "methods").to_vec();
        let waiting = |id: &str| methods.iter().find(|m| s(m, "id") == id).map(|m| !b(m, "ready")).unwrap_or(true);
        let made: Vec<(String, String)> = arr(&self.fv, "brains").iter().map(|m| (format!("forge:{}", s(m, "name")), format!("{} (made by the Forge)", s(m, "name")))).collect();
        let m = &mut self.form.more;

        changed |= ui::tick(ui, &mut m.blend, "Blend two models (shared-parent model blend)", "Keeps what both kept and mixes what both relearned. Both must be cut from the same parent.");
        if m.blend {
            if waiting("blend") { kit::muted(ui, "Waiting on the Forge: it can't blend yet."); }
            ui.horizontal(|ui| { ui.label("Blend with"); changed |= kit::pick(ui, "forge-blend-with", &mut m.blend_with, &made, "(no models made by the Forge yet)"); });
            changed |= ui::num_hint(ui, "Share of the second model", &mut m.blend_share, 0.1, 0.9, 0.05, "0.5 is an even blend.");
        }

        changed |= ui::tick(ui, &mut m.stitch, "Stitch models in as experts (Branch-Train-MiX)", "A new mixture-of-experts model whose experts are whole models, with a new router. It is always taught back after the stitch.");
        if m.stitch {
            if waiting("stitch") { kit::muted(ui, "Waiting on the Forge: it can't stitch yet."); }
            if !made.is_empty() { changed |= kit::checks(ui, &made, &mut m.stitch_picked); }
            changed |= ui::text(ui, "Models on Hugging Face (comma separated)", &mut m.stitch_more, "hf:owner/model-a, hf:owner/model-b", 600);
            kit::muted(ui, "Two to eight models, with the same layer shapes.");
        }

        changed |= ui::tick(ui, &mut m.fewer, "Teach it to need fewer experts (reduced top-k routing fine-tune)", "Keeps a model sharp when a handheld runs it with only a few experts per word.");
        if m.fewer {
            if waiting("fewer") { kit::muted(ui, "Waiting on the Forge: it can't teach this yet."); }
            changed |= ui::num(ui, "Experts per word to teach for", &mut m.fewer_k, 1.0, 64.0, 1.0);
            changed |= ui::text(ui, "Also check it at (comma separated)", &mut m.fewer_check, "2, 4, 8", 40);
        }
        changed
    }
}

/// What the brain worked out for training the whole model: whether the Forge can do it yet, and the cards it needs.
fn need_ui(ui: &mut Ui, tr: &Value) {
    use lightsmith_ui::widgets::{badge, Status};
    ui.horizontal_wrapped(|ui| {
        let (st, word) = if b(tr, "ready") { (Status::Ok, "Trainable") } else { (Status::Off, "Not yet trainable") };
        badge(ui, st, word);
        kit::muted(ui, &format!("{} ({})", s(tr, "familyName"), s(tr, "wayName")));
    });
    if kit::n(tr, "cards") > 0.0 {
        kit::muted(ui, &format!("About {} GB of card memory: {} x {}{}, about ${} an hour.", kit::num_text(&tr["memory_gb"]), kit::num_text(&tr["cards"]), s(tr, "cardName"), if kit::n(tr, "cards") == 1.0 { "" } else { "s" }, kit::num_text(&tr["perHour"])));
    }
}

fn kit_title(t: &str) -> egui::RichText { lightsmith_ui::widgets::strong(t, lightsmith_ui::tokens::SUBTITLE) }
fn kit_strong(t: &str) -> egui::RichText { lightsmith_ui::widgets::strong(t, lightsmith_ui::tokens::BODY) }

