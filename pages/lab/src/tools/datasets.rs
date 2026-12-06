//! Datasets: the lesson-set parts of Bob's Make a brain, step 2 (public/lab.js; src/lab-lesson-jobs.js and
//! src/lab-forge-jobs.js). "Write a new lesson set" is synthetic data from a teacher model; "Build a new set from my
//! files" is dataset building (SFT data from your files) with a survey and sample examples before the full build;
//! then the built sets' viewer (search, filter, remove), export as a zip, and adding a dataset from a path or Hugging Face.
use crate::kit::{self, Group, Net, Tool};
use crate::tools::finetune::source;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

/// The synthetic-data form (Bob's `w`).
#[derive(Clone, Debug)]
pub struct WriteForm { pub name: String, pub teacher: String, pub skills: Vec<String>, pub count: i64, pub think: String }

/// One file or folder to learn from, with the skill name its examples get.
#[derive(Clone, Debug, PartialEq)]
pub struct Item { pub path: String, pub skill: String }

/// What "Not like this" on a sample example changed in the plan.
#[derive(Clone, Debug, Default)]
pub struct Feedback { pub drop_files: Vec<String>, pub not_kinds: BTreeMap<String, Vec<String>>, pub bad_ideas: Vec<String> }

/// The dataset-building form (Bob's `bld`).
#[derive(Clone, Debug)]
pub struct BuildForm { pub name: String, pub teacher: String, pub items: Vec<Item>, pub kinds: Vec<String>, pub count: i64, pub think: String, pub resay: bool, pub feedback: Feedback }

/// The viewer's search and filters (Bob's `vq`).
#[derive(Clone, Debug, Default)]
pub struct Query { pub q: String, pub skill: String, pub file: String, pub kind: String }

pub struct Datasets {
    pub w: WriteForm,
    pub writing: bool,
    pub wplan: Value,
    pub bld: BuildForm,
    pub building: bool,
    pub bplan: Value,
    pub bsurvey: Value,
    pub open_passage: HashSet<String>,
    pub not_like: String,
    pub kept: HashSet<String>,
    /// The open set (`/api/lab/set` answer), Null when closed.
    pub viewer: Value,
    pub vq: Query,
    /// `/api/lab/set/export` answer plus its `id`, Null when closed.
    pub export_info: Value,
    pub export_folder: String,
    pub typed_path: String,
    /// Names on the graphics card, and which start they hold up ("write", "sample" or "build").
    pub ask_unload: Vec<String>,
    pub unload_for: String,
    pub msg: String,
    pub lib_from: String,
    pub lib_name: String,
    pub lib_msg: String,
}

impl Default for Datasets {
    fn default() -> Self {
        Datasets {
            w: WriteForm { name: String::new(), teacher: String::new(), skills: vec!["tools".into(), "coding".into(), "chat".into()], count: 500, think: "half".into() },
            writing: false, wplan: Value::Null,
            bld: BuildForm { name: String::new(), teacher: String::new(), items: Vec::new(), kinds: vec!["material".into()], count: 300, think: "half".into(), resay: true, feedback: Feedback::default() },
            building: false, bplan: Value::Null, bsurvey: Value::Null, open_passage: HashSet::new(), not_like: String::new(), kept: HashSet::new(),
            viewer: Value::Null, vq: Query::default(), export_info: Value::Null, export_folder: String::new(), typed_path: String::new(),
            ask_unload: Vec::new(), unload_for: String::new(), msg: String::new(), lib_from: String::new(), lib_name: String::new(), lib_msg: String::new(),
        }
    }
}

fn plural(n: i64, one: &str, many: &str) -> String { format!("{n} {}", if n == 1 { one } else { many }) }
fn running(lab: &Value) -> bool { kit::arr(lab, "runs").iter().any(|r| kit::s(r, "state") == "running") }
fn teachers(lab: &Value) -> Vec<(String, String)> {
    kit::arr(lab, "brains").iter().filter(|b| b["facts"].is_object()).map(|b| {
        let lic = kit::s(b, "license");
        (kit::s(b, "id").to_string(), format!("{} ({} GB{})", kit::s(b, "name"), kit::num_text(&b["facts"]["sizeGB"]), if lic.is_empty() { String::new() } else { format!(", {lic}") }))
    }).collect()
}
fn kind_label(lab: &Value, id: &str) -> String { kit::arr(lab, "lessonKinds").iter().find(|k| kit::s(k, "id") == id).map(|k| kit::s(k, "label").to_string()).unwrap_or_else(|| id.to_string()) }

impl Datasets {
    pub fn write_body(&self) -> Value { json!({ "name": self.w.name, "teacher": self.w.teacher, "skills": self.w.skills, "count": self.w.count, "think": self.w.think }) }
    pub fn build_body(&self) -> Value {
        let b = &self.bld;
        json!({ "name": b.name, "teacher": b.teacher, "items": b.items.iter().map(|i| json!({ "path": i.path, "skill": i.skill })).collect::<Vec<_>>(),
            "kinds": b.kinds, "count": b.count, "think": b.think, "resay": b.resay,
            "feedback": { "dropFiles": b.feedback.drop_files, "notKinds": b.feedback.not_kinds, "badIdeas": b.feedback.bad_ideas } })
    }

    /// Plans whichever forms are open (Bob's `replan` for the two lesson forms).
    pub fn replan(&mut self, net: &mut Net) {
        if self.writing { net.post("wplan", "/api/lab/write/plan", json!({ "write": self.write_body() })); }
        if self.building { net.post("bplan", "/api/lab/build/plan", json!({ "build": self.build_body() })); }
    }
    pub fn open_write(&mut self, net: &mut Net) { self.writing = true; self.replan(net); }
    pub fn close_write(&mut self) { self.writing = false; self.wplan = Value::Null; }
    pub fn open_build(&mut self, net: &mut Net) { self.building = true; self.replan(net); }
    pub fn close_build(&mut self) { self.building = false; self.bplan = Value::Null; }

    /// Picks the teacher; an empty name becomes "Lessons from <teacher>" like Bob.
    pub fn set_write_teacher(&mut self, net: &mut Net, lab: &Value, id: &str) {
        self.w.teacher = id.to_string();
        if self.w.name.is_empty() {
            if let Some(t) = kit::arr(lab, "brains").iter().find(|b| kit::s(b, "id") == id) { self.w.name = format!("Lessons from {}", kit::s(t, "name")).chars().take(60).collect(); }
        }
        self.replan(net);
    }
    /// Starts generating (a Lab job); `unload` answers the "model on the card" offer.
    pub fn start_write(&mut self, net: &mut Net, unload: bool) { self.msg.clear(); net.post("write", "/api/lab/write", json!({ "write": self.write_body(), "unload": unload })); }

    /// Adds a file or folder (Bob's `addItem`): its skill is the name without the extension; the set gets a name.
    pub fn add_item(&mut self, p: &str) {
        let p = p.trim().trim_matches('"');
        if p.is_empty() || self.bld.items.iter().any(|i| i.path == p) { return; }
        let base = p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string();
        let stem = match base.rfind('.') { Some(i) if i > 0 => base[..i].to_string(), _ => base.clone() };
        let skill = stem.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        let shown = if skill.is_empty() { "My files".to_string() } else { let mut c = skill.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() };
        self.bld.items.push(Item { path: p.to_string(), skill: shown });
        if self.bld.name.is_empty() { self.bld.name = format!("Lessons from {}", if skill.is_empty() { "my files" } else { &skill }).chars().take(60).collect(); }
        self.bsurvey = Value::Null;
    }
    pub fn add_typed(&mut self, net: &mut Net) { let p = std::mem::take(&mut self.typed_path); self.add_item(&p); self.replan(net); }
    /// Asks the brain's own file dialog for a folder or a document to add.
    pub fn pick_item(&mut self, net: &mut Net, folder: bool) {
        if folder { net.post("pick-item", "/api/pick-folder", json!({ "purpose": "project" })) } else { net.post("pick-item", "/api/own-models/pick", json!({ "kind": "docs" })) }
    }
    pub fn remove_item(&mut self, net: &mut Net, i: usize) { if i < self.bld.items.len() { self.bld.items.remove(i); self.bsurvey = Value::Null; self.replan(net); } }
    pub fn survey(&mut self, net: &mut Net) { net.post("survey", "/api/lab/build/survey", json!({ "build": self.build_body() })); }
    pub fn start_sample(&mut self, net: &mut Net, unload: bool) { self.msg.clear(); net.post("sample", "/api/lab/build/sample", json!({ "build": self.build_body(), "unload": unload })); }
    pub fn start_build(&mut self, net: &mut Net, unload: bool) { self.msg.clear(); net.post("build", "/api/lab/build", json!({ "build": self.build_body(), "unload": unload })); }
    /// "Not like this": `how` is "file" (leave the file out), "kind" (not this kind for the file) or "idea" (wrong message).
    pub fn feedback(&mut self, net: &mut Net, how: &str, key: &str, file: &str, kind: &str) {
        let f = &mut self.bld.feedback;
        let add = |v: &mut Vec<String>, x: &str| if !v.iter().any(|y| y == x) { v.push(x.to_string()) };
        match how {
            "file" if !file.is_empty() => add(&mut f.drop_files, file),
            "kind" if !file.is_empty() => add(f.not_kinds.entry(file.to_string()).or_default(), kind),
            "idea" => add(&mut f.bad_ideas, key),
            _ => {}
        }
        self.not_like.clear(); self.bsurvey = Value::Null; self.replan(net);
    }

    /// Opens a built set in the viewer (or closes it when it is the open one).
    pub fn open_set(&mut self, net: &mut Net, id: &str) {
        if kit::s(&self.viewer, "id") == id { self.viewer = Value::Null; return; }
        self.vq = Query::default();
        self.load_viewer(net, id, false);
    }
    pub fn load_viewer(&mut self, net: &mut Net, id: &str, more: bool) {
        let from = if more && !self.viewer.is_null() { kit::n(&self.viewer, "from") as usize + kit::arr(&self.viewer, "cards").len() } else { 0 };
        net.post(if more { "viewer-more" } else { "viewer" }, "/api/lab/set", json!({ "id": id, "q": self.vq.q, "skill": self.vq.skill, "file": self.vq.file, "kind": self.vq.kind, "from": from }));
    }
    pub fn remove_lesson(&mut self, net: &mut Net, key: &str) { let id = kit::s(&self.viewer, "id").to_string(); net.post("remove", "/api/lab/set/remove", json!({ "id": id, "keys": [key] })); }
    pub fn remove_file(&mut self, net: &mut Net, file: &str) { let id = kit::s(&self.viewer, "id").to_string(); net.post("remove", "/api/lab/set/remove", json!({ "id": id, "file": file })); }
    /// Shows what export would change, without writing anything.
    pub fn export_check(&mut self, net: &mut Net, id: &str) { net.post("export-check", "/api/lab/set/export", json!({ "id": id, "check": true })); self.export_info = json!({ "id": id }); }
    pub fn export_to(&mut self, net: &mut Net, folder: &str) {
        let id = kit::s(&self.export_info, "id").to_string();
        net.post("export", "/api/lab/set/export", json!({ "id": id, "folder": folder }));
    }
    pub fn pick_export(&mut self, net: &mut Net) { net.post("pick-export", "/api/pick-folder", json!({ "purpose": "project" })); }
    /// Adds a dataset from a full path or a Hugging Face file (`owner/name:file.jsonl`).
    pub fn add_library(&mut self, net: &mut Net) { self.lib_msg.clear(); net.post("library", "/api/lab/library/add", json!({ "from": self.lib_from, "name": self.lib_name.chars().take(60).collect::<String>() })); }
    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }

    fn after_start(&mut self, which: &str, r: Result<Value, String>, net: &mut Net) {
        match kit::settle(r) {
            Ok(v) => {
                let names = source::need_unload(&v);
                if !names.is_empty() { self.ask_unload = names; self.unload_for = which.into(); return; }
                self.ask_unload.clear(); self.unload_for.clear();
                match which { "write" => self.close_write(), "build" => self.close_build(), _ => {} }
            }
            Err(e) => self.msg = e,
        }
        net.reload_lab = true;
        self.replan(net);
    }

    // ---- drawing ----

    fn plan_status(ui: &mut Ui, plan: &Value, ready: &str) {
        if plan.is_null() { return; }
        kit::card(ui, |ui| {
            if kit::arr(plan, "problems").is_empty() { widgets::badge(ui, widgets::Status::Ok, ready); }
            source::checks(ui, plan);
        });
    }

    fn unload(&mut self, ui: &mut Ui, net: &mut Net, which: &str) {
        if self.unload_for != which { return; }
        if let Some(go) = source::unload_offer(ui, &self.ask_unload, "This job") {
            if go { match which { "write" => self.start_write(net, true), "sample" => self.start_sample(net, true), _ => self.start_build(net, true) } }
            else { self.ask_unload.clear(); self.unload_for.clear(); }
        }
    }

    fn write_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        widgets::heading(ui, "Synthetic data from a teacher model");
        if !self.writing {
            kit::muted(ui, "Pick skills (tool use, coding, reasoning and more) and a teacher model on this computer, and the teacher writes the examples. It is a Lab job of its own and takes hours.");
            if widgets::button(ui, Kind::Secondary, None, "Generate a dataset").clicked() { self.open_write(net); }
            return;
        }
        kit::card(ui, |ui| {
            kit::muted(ui, "Prompts are made up for each skill, then the teacher answers each one with the assistant's real tools and instructions. Tool results are simulated by the teacher too: nothing is really run. Everything stays on this computer.");
            let mut replan = false;
            widgets::setting_row(ui, "Dataset name", "", |ui| { if ui.add(egui::TextEdit::singleline(&mut self.w.name).char_limit(60).desired_width(220.0)).lost_focus() { replan = true; } });
            let mut t = self.w.teacher.clone();
            widgets::setting_row(ui, "Teacher model", "", |ui| source::pick_or(ui, "ds-w-teacher", &mut t, &teachers(lab), "Pick one"));
            if t != self.w.teacher { self.set_write_teacher(net, lab, &t); }
            ui.label(widgets::strong("Skills", SMALL));
            for k in kit::arr(lab, "lessonSkills") {
                let id = kit::s(k, "id").to_string();
                let mut on = self.w.skills.contains(&id);
                if ui.checkbox(&mut on, kit::s(k, "label")).changed() { if on { self.w.skills.push(id) } else { self.w.skills.retain(|x| *x != id) } replan = true; }
                let hint = kit::s(k, "hint"); if !hint.is_empty() { kit::muted(ui, hint); }
            }
            let spl = { let x = kit::n(lab, "secondsPerLesson"); if x > 0.0 { x } else { 25.0 } };
            let hours = ((self.w.count as f64 * spl / 3600.0).round() as i64).max(1);
            widgets::setting_row(ui, "Examples", &format!("Roughly {}; the job shows the real pace.", plural(hours, "hour", "hours")), |ui| {
                let r = ui.add(egui::Slider::new(&mut self.w.count, 100..=20000).step_by(100.0));
                if r.drag_stopped() || (r.changed() && !r.dragged()) { replan = true; }
            });
            ui.label(widgets::strong("Reasoning traces", SMALL));
            for (id, l, h) in [("half", "Half with thinking, half without (recommended)", "So the model learns both ways. Maths and logic examples always think."), ("on", "All with thinking", "Slower to write, and the model learns to think first every time."), ("off", "None with thinking", "Quickest. Maths and logic examples still think.")] {
                if ui.radio_value(&mut self.w.think, id.to_string(), l).changed() { replan = true; }
                kit::muted(ui, h);
            }
            kit::muted(ui, "Not available yet: a pay-per-token API teacher, or a large teacher on rented GPUs.");
            if replan { self.replan(net); }
            Self::plan_status(ui, &self.wplan, "Ready to generate");
            self.unload(ui, net, "write");
            let busy = running(lab);
            let ready = !self.wplan.is_null() && kit::arr(&self.wplan, "problems").is_empty() && !busy;
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Generate the dataset" }, !ready || net.busy("write")) { self.start_write(net, false); }
                if widgets::button(ui, Kind::Ghost, None, "Close").clicked() { self.close_write(); }
            });
            kit::muted(ui, "The teacher writes as a stand-in assistant with its instructions and tools, and none of your chats, notes or names. Nothing it asks for is really run.");
        });
    }

    fn card_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, c: &Value, sample: bool) {
        let key = kit::s(c, "key").to_string();
        let src = &c["source"];
        let file = kit::s(src, "name").to_string();
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(if kit::s(c, "skill").is_empty() { "my files" } else { kit::s(c, "skill") }, SMALL));
                let mut bits = vec![kind_label(lab, kit::s(c, "kind"))];
                if kit::b(c, "think") { bits.push("thinking on".into()); }
                if !file.is_empty() { bits.push(format!("from {file}{}", if src["at"].is_null() { String::new() } else { format!(", passage {}", kit::num_text(&src["at"])) })); }
                kit::muted(ui, &bits.join(" | "));
            });
            ui.label(format!("Prompt: {}", kit::s(c, "user")));
            let read = kit::s(c, "read");
            if !read.is_empty() {
                let open = self.open_passage.contains(&key);
                ui.horizontal_wrapped(|ui| {
                    kit::muted(ui, &format!("Reads: {}", if file.is_empty() { "the passage" } else { &file }));
                    if widgets::button(ui, Kind::Ghost, None, if open { "Hide the passage" } else { "Show the passage" }).clicked() { if open { self.open_passage.remove(&key); } else { self.open_passage.insert(key.clone()); } }
                });
                if open { kit::card(ui, |ui| { ui.label(read); }); }
            }
            let th = kit::s(c, "thinking"); if !th.is_empty() { kit::muted(ui, &format!("Thinking (start): {th}")); }
            ui.label(format!("Answer: {}", kit::s(c, "answer")));
            if sample {
                let f = &self.bld.feedback;
                if f.bad_ideas.contains(&key) || (!file.is_empty() && f.drop_files.contains(&file)) {
                    kit::muted(ui, "Noted: the full build does this one differently.");
                } else {
                    ui.horizontal(|ui| {
                        let kept = self.kept.contains(&key);
                        if kit::act(ui, Kind::Ghost, if kept { "Kept" } else { "Keep" }, kept) { self.not_like.clear(); self.kept.insert(key.clone()); }
                        if widgets::button(ui, Kind::Ghost, None, "Not like this").clicked() { self.not_like = if self.not_like == key { String::new() } else { key.clone() }; }
                    });
                    if self.not_like == key {
                        ui.horizontal_wrapped(|ui| {
                            if widgets::button(ui, Kind::Secondary, None, "Leave this file out").clicked() { self.feedback(net, "file", &key, &file, ""); }
                            if widgets::button(ui, Kind::Secondary, None, "Not this kind of example for this file").clicked() { self.feedback(net, "kind", &key, &file, kit::s(c, "kind")); }
                            if widgets::button(ui, Kind::Secondary, None, "The prompt is wrong for this passage").clicked() { self.feedback(net, "idea", &key, &file, ""); }
                        });
                    }
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    if kit::act(ui, Kind::Ghost, "Remove this example", net.busy("remove")) { self.remove_lesson(net, &key); }
                    if !file.is_empty() && kit::act(ui, Kind::Ghost, &format!("Remove everything from {file}"), net.busy("remove")) { self.remove_file(net, &file); }
                });
            }
        });
    }

    fn survey_view(&self, ui: &mut Ui, net: &Net, lab: &Value) {
        if net.busy("survey") { kit::muted(ui, "Reading your files..."); return; }
        let sv = &self.bsurvey;
        if sv.is_null() { return; }
        kit::card(ui, |ui| {
            ui.label(widgets::strong("What the survey found", BODY));
            let files = kit::n(sv, "files") as i64;
            let kinds: Vec<String> = sv["byKind"].as_object().map(|m| m.iter().map(|(k, n)| { let n = n.as_i64().unwrap_or(0); format!("{n} {k}{}", if n == 1 { "" } else { "s" }) }).collect()).unwrap_or_default();
            let mut line = plural(files, "file", "files");
            if !kinds.is_empty() { line += &format!(" ({})", kinds.join(", ")); }
            if kit::b(sv, "over") { line += &format!(", stopped at {}", kit::num_text(&sv["maxFiles"])); }
            line += &format!(". About {} words of usable text in {}", kit::num_text(&sv["words"]), plural(kit::n(sv, "passages") as i64, "passage", "passages"));
            let ex = kit::n(sv, "exchanges") as i64; if ex > 0 { line += &format!(" and {} from chat logs", plural(ex, "exchange", "exchanges")); }
            if kit::n(sv, "estimated") > 0.0 { line += &format!(" ({} documents counted by size, read properly during the build)", kit::num_text(&sv["estimated"])); }
            ui.label(line + ".");
            let skipped = kit::arr(sv, "skipped");
            if !skipped.is_empty() { kit::fold(ui, "ds-sv-skipped", &format!("{} skipped", plural(skipped.len() as i64, "file", "files")), |ui| { for x in skipped.iter().take(200) { ui.label(format!("{}: {}", kit::s(x, "name"), kit::s(x, "why"))); } }); }
            let d = kit::n(sv, "dupes") as i64; if d > 0 { kit::muted(ui, &format!("{} left out.", plural(d, "repeated passage", "repeated passages"))); }
            let np = kit::n(sv, "notProse") as i64;
            if np > 0 { kit::muted(ui, &format!("{} mostly numbers or a table (a log, say). {} used for \"working with my material\", but not for \"writing in my voice\".", if np == 1 { "1 passage is".to_string() } else { format!("{np} passages are") }, if np == 1 { "It can be" } else { "They can be" })); }
            let held = kit::arr(sv, "held");
            if !held.is_empty() {
                kit::fold(ui, "ds-sv-held", &format!("Held back: {} that look like a password, key, card number, address or e-mail. They never reach the teacher.", plural(held.len() as i64, "passage", "passages")), |ui| {
                    for x in held.iter().take(200) { ui.label(format!("{}{}: {}. {}...", kit::s(x, "name"), if x["at"].is_null() { String::new() } else { format!(", passage {}", kit::num_text(&x["at"])) }, kit::s(x, "why"), kit::s(x, "peek"))); }
                });
            } else { kit::muted(ui, "Nothing looked like a password, key, address or e-mail. (A net, not a guarantee.)"); }
            if kit::b(sv, "otherPeople") { kit::muted(ui, "These include other people's words. Examples stay on this computer; if you share the set later, that is your call to make for them too."); }
            let supply: Vec<String> = sv["supply"].as_object().map(|m| m.iter().filter(|(k, _)| self.bld.kinds.contains(k)).map(|(k, n)| format!("{} {}", kind_label(lab, k), kit::num_text(n))).collect()).unwrap_or_default();
            let per: Vec<String> = sv["perSkill"].as_object().map(|m| if m.len() > 1 { m.iter().map(|(k, v)| format!("{k} {}", (kit::n(v, "passages") + kit::n(v, "exchanges")) as i64)).collect() } else { Vec::new() }).unwrap_or_default();
            ui.label(format!("Examples your files can supply: {}{}.", if supply.is_empty() { "tick a kind of example above".to_string() } else { supply.join(", ") }, if per.is_empty() { String::new() } else { format!("; by skill: {}", per.join(", ")) }));
            let samples = kit::arr(sv, "samples");
            if !samples.is_empty() {
                kit::fold(ui, "ds-sv-samples", "Ten passages that would be used", |ui| {
                    for x in samples { let t = kit::s(x, "text"); ui.label(format!("{}{}: {}{}", kit::s(x, "name"), if x["at"].is_null() { String::new() } else { format!(", passage {}", kit::num_text(&x["at"])) }, t, if t.chars().count() >= 400 { "..." } else { "" })); }
                });
            }
            let wl = kit::s(sv, "wouldLearn"); if !wl.is_empty() { ui.label(format!("What the model would learn: {wl}")); }
        });
    }

    fn build_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        widgets::heading(ui, "Dataset building (SFT data from your files)");
        if !self.building {
            kit::muted(ui, "Your own documents, notes and chat logs become training examples, here, with a teacher model you have. A survey and 12 sample examples come before anything big runs. Your files never leave this computer.");
            if widgets::button(ui, Kind::Secondary, None, "Build from my files").clicked() { self.open_build(net); }
            return;
        }
        let sample_n = { let x = kit::n(lab, "sampleCount") as i64; if x > 0 { x } else { 12 } };
        kit::card(ui, |ui| {
            kit::muted(ui, &format!("Add files or folders, tick what the model should learn from them, and pick a teacher model. First the survey, then {sample_n} sample examples, then the build. Files are read in place and never copied; only the passages that become examples are kept, in the Lab folder."));
            let mut replan = false;
            widgets::setting_row(ui, "Dataset name", "", |ui| { if ui.add(egui::TextEdit::singleline(&mut self.bld.name).char_limit(60).desired_width(220.0)).lost_focus() { replan = true; } });

            ui.label(widgets::strong("Sources", SMALL));
            if self.bld.items.is_empty() { kit::muted(ui, "Nothing added yet."); }
            let mut remove = None;
            for (i, it) in self.bld.items.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    kit::mono(ui, &it.path);
                    ui.label("skill");
                    let r = ui.add(egui::TextEdit::singleline(&mut it.skill).char_limit(40).desired_width(140.0));
                    if r.changed() { self.bsurvey = Value::Null; }
                    if r.lost_focus() { replan = true; }
                    if widgets::button(ui, Kind::Ghost, None, "Remove").clicked() { remove = Some(i); }
                });
            }
            if let Some(i) = remove { self.remove_item(net, i); }
            ui.horizontal_wrapped(|ui| {
                if kit::act(ui, Kind::Secondary, "Add a folder", net.busy("pick-item")) { self.pick_item(net, true); }
                if kit::act(ui, Kind::Secondary, "Add a file", net.busy("pick-item")) { self.pick_item(net, false); }
                let r = ui.add(egui::TextEdit::singleline(&mut self.typed_path).hint_text(if cfg!(windows) { "C:\\Notes" } else { "~/Notes" }).desired_width(220.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if widgets::button(ui, Kind::Ghost, None, "Add").clicked() || enter { self.add_typed(net); }
            });
            kit::muted(ui, &format!("Reads plain text, Markdown, web pages, Word, OpenDocument, RTF, e-books and PDFs{}; chat logs: the assistant's own sessions, a ChatGPT or Claude export (conversations.json), or a transcript with \"Name: line\" lines. Spreadsheets, code, pictures and sound come later.", if kit::b(lab, "officeOk") { "" } else { " (Word, PDF and the others need LibreOffice, Settings, Engines)" }));

            ui.label(widgets::strong("What the model should learn", SMALL));
            for k in kit::arr(lab, "lessonKinds") {
                let id = kit::s(k, "id").to_string();
                let mut on = self.bld.kinds.contains(&id);
                if ui.checkbox(&mut on, kit::s(k, "label")).changed() { if on { self.bld.kinds.push(id) } else { self.bld.kinds.retain(|x| *x != id) } self.bsurvey = Value::Null; replan = true; }
                let hint = kit::s(k, "hint"); if !hint.is_empty() { kit::muted(ui, hint); }
            }
            if self.bld.kinds.iter().any(|k| k == "chats") {
                if ui.checkbox(&mut self.bld.resay, "Rewrite other assistants' answers in this assistant's voice").changed() { replan = true; }
                kit::muted(ui, "Untick to keep their answers word for word.");
            }
            kit::muted(ui, "Not available yet: examples from your code (explain this function, fix this from the error).");

            let mut t = self.bld.teacher.clone();
            widgets::setting_row(ui, "Teacher model", "", |ui| source::pick_or(ui, "ds-b-teacher", &mut t, &teachers(lab), "Pick one"));
            if t != self.bld.teacher { self.bld.teacher = t; replan = true; }

            let supply = kit::n(&self.bsurvey, "supplyTotal") as i64;
            let bmax = { let x = kit::n(lab, "buildMax") as i64; if x > 0 { x } else { 5000 } };
            let max = 20.max(bmax.min(if supply > 0 { supply } else { bmax }));
            let spl = { let x = kit::n(lab, "secondsPerLesson"); if x > 0.0 { x } else { 25.0 } };
            // Bob shows the count within what the files can supply, and sends the count as set.
            let mut shown = self.bld.count.min(max);
            let hours = ((shown as f64 * spl / 3600.0).round() as i64).max(1);
            let note = format!("Roughly {}{}", plural(hours, "hour", "hours"), if supply > 0 { format!("; your files can supply about {supply}") } else { "; the survey says how many your files can supply".into() });
            widgets::setting_row(ui, "Examples", &note, |ui| {
                let r = ui.add(egui::Slider::new(&mut shown, 20..=max).step_by(10.0));
                if r.changed() { self.bld.count = shown; }
                if r.drag_stopped() || (r.changed() && !r.dragged()) { replan = true; }
            });
            ui.label(widgets::strong("Reasoning traces", SMALL));
            for (id, l, h) in [("half", "Half with thinking, half without (recommended)", "Writing-in-my-voice examples never think: the answer is yours as written."), ("on", "All with thinking", "Slower, and the model learns to think first every time."), ("off", "None with thinking", "Quickest.")] {
                if ui.radio_value(&mut self.bld.think, id.to_string(), l).changed() { replan = true; }
                kit::muted(ui, h);
            }
            kit::muted(ui, "Not available yet: a large teacher on rented GPUs (your passages would leave this computer).");
            if replan { self.replan(net); }

            if kit::act(ui, Kind::Secondary, if self.bsurvey.is_null() { "Survey my files" } else { "Survey my files again" }, self.bld.items.is_empty() || net.busy("survey")) { self.survey(net); }
            self.survey_view(ui, net, lab);
            Self::plan_status(ui, &self.bplan, "Ready");
            self.unload(ui, net, "sample");
            self.unload(ui, net, "build");
            let busy = running(lab);
            let ready = !self.bplan.is_null() && kit::arr(&self.bplan, "problems").is_empty() && !busy;
            ui.horizontal_wrapped(|ui| {
                if kit::act(ui, Kind::Primary, &if busy { "The Lab is busy".to_string() } else { format!("Generate {sample_n} sample examples") }, !ready || self.bsurvey.is_null() || net.busy("sample")) { self.start_sample(net, false); }
                if self.bsurvey.is_null() { kit::muted(ui, "Survey first, so you see what goes in."); }
            });
            let sample = kit::arr(&self.bplan, "sample").to_vec();
            if !sample.is_empty() {
                ui.label(widgets::strong("Sample examples", BODY));
                kit::muted(ui, &format!("{} examples made from your files. Keep the ones that look right; Not like this changes the plan, nothing is trained from the clicks.", sample.len()));
                for c in &sample { self.card_view(ui, net, lab, c, true); }
            }
            ui.horizontal_wrapped(|ui| {
                if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Build the dataset" }, !ready || sample.is_empty() || net.busy("build")) { self.start_build(net, false); }
                if widgets::button(ui, Kind::Ghost, None, "Close").clicked() { self.close_build(); }
                if sample.is_empty() { kit::muted(ui, "The sample comes first, so you see what an example from your files looks like."); }
            });
            kit::muted(ui, "Nothing is uploaded anywhere. The only way a dataset leaves the Lab is Export, below, which you press.");
        });
    }

    fn sets_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let sets = kit::arr(lab, "lessonSets").to_vec();
        widgets::heading(ui, "Your datasets");
        if sets.is_empty() { kit::muted(ui, "No datasets yet. Generate one, build one from your files, or add one below."); }
        for x in &sets {
            let id = kit::s(x, "id").to_string();
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(kit::s(x, "name"), BODY));
                let mut bits = vec![format!("{} examples", kit::num_text(&x["count"]))];
                let skills = kit::strs(x, "skills"); if !skills.is_empty() { bits.push(skills.join(", ")); }
                if !kit::s(x, "teacher").is_empty() { bits.push(format!("teacher {}", kit::s(x, "teacher"))); }
                if kit::b(x, "built") { bits.push("built from your files".into()); }
                if kit::b(x, "added") { bits.push(format!("added from {}{}", kit::s(x, "source"), if kit::s(x, "license").is_empty() { ", no licence".to_string() } else { format!(", {}", kit::s(x, "license")) })); }
                kit::muted(ui, &bits.join(" | "));
                if !kit::b(x, "done") { widgets::badge(ui, widgets::Status::Warn, "Not finished"); }
                if kit::b(x, "built") {
                    let open = kit::s(&self.viewer, "id") == id;
                    if kit::act(ui, Kind::Ghost, if open { "Close" } else { "Open" }, net.busy("viewer")) { self.open_set(net, &id); }
                    if kit::act(ui, Kind::Ghost, "Export", net.busy("export-check")) { self.export_check(net, &id); }
                }
            });
        }
        self.export_view(ui, net);
        self.viewer_view(ui, net, lab);
    }

    fn export_view(&mut self, ui: &mut Ui, net: &mut Net) {
        let x = self.export_info.clone();
        if x.is_null() || net.busy("export-check") { return; }
        let changes: Vec<String> = kit::arr(&x, "changes").iter().map(|c| format!("{} ({})", kit::s(c, "what"), kit::num_text(&c["n"]))).collect();
        kit::card(ui, |ui| {
            if !kit::s(&x, "file").is_empty() {
                widgets::badge(ui, widgets::Status::Ok, "Saved");
                ui.label(format!("{} ({} examples).", kit::s(&x, "file"), kit::num_text(&x["lessons"])));
                if !changes.is_empty() { kit::muted(ui, &format!("Changed: {}.", changes.join(", "))); }
                if widgets::button(ui, Kind::Ghost, None, "Close").clicked() { self.export_info = Value::Null; }
                return;
            }
            ui.label(format!("Before the zip is written, names and addresses are replaced: {}. The source files themselves are never in the zip.", if changes.is_empty() { "nothing to change in this set".to_string() } else { changes.join(", ") }));
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.export_folder).hint_text("Folder to save the zip in").desired_width(260.0));
                if kit::act(ui, Kind::Secondary, "Pick a folder", net.busy("pick-export")) { self.pick_export(net); }
                let f = self.export_folder.trim().to_string();
                if kit::act(ui, Kind::Primary, "Save the zip", f.is_empty() || net.busy("export")) { self.export_to(net, &f); }
                if widgets::button(ui, Kind::Ghost, None, "Not now").clicked() { self.export_info = Value::Null; }
            });
        });
    }

    fn viewer_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.viewer.is_null() { return; }
        let v = self.viewer.clone();
        let id = kit::s(&v, "id").to_string();
        let (found, total) = (kit::n(&v, "found") as i64, kit::n(&v, "total") as i64);
        kit::card(ui, |ui| {
            ui.label(widgets::strong(&format!("{}: {}", kit::s(&v, "name"), if found == total { format!("{total} examples") } else { format!("{found} of {total} examples") }), BODY));
            let mut reload = false;
            ui.horizontal_wrapped(|ui| {
                let r = widgets::search(ui, &mut self.vq.q, "Search");
                if r.lost_focus() { reload = true; }
                let filter = |ui: &mut Ui, key: &str, list: Vec<(String, String)>, val: &mut String| -> bool {
                    if list.len() < 2 { return false; }
                    source::pick_or(ui, key, val, &list, "all")
                };
                let skills: Vec<(String, String)> = kit::strs(&v, "skills").into_iter().map(|k| (k.clone(), k)).collect();
                let kinds: Vec<(String, String)> = kit::strs(&v, "kinds").into_iter().map(|k| (k.clone(), kind_label(lab, &k))).collect();
                let files: Vec<(String, String)> = kit::strs(&v, "files").into_iter().map(|k| (k.clone(), k)).collect();
                if filter(ui, "ds-v-skill", skills, &mut self.vq.skill) { reload = true; }
                if filter(ui, "ds-v-kind", kinds, &mut self.vq.kind) { reload = true; }
                if filter(ui, "ds-v-file", files, &mut self.vq.file) { reload = true; }
            });
            if reload { self.load_viewer(net, &id, false); }
            let held = kit::n(&v["sources"], "held") as i64;
            if held > 0 { kit::muted(ui, &format!("{} held back during the build, {} repeated.", plural(held, "passage", "passages"), kit::n(&v["sources"], "dupes") as i64)); }
            let cards = kit::arr(&v, "cards").to_vec();
            for c in &cards { self.card_view(ui, net, lab, c, false); }
            if found as usize > kit::n(&v, "from") as usize + cards.len() && kit::act(ui, Kind::Secondary, "Show more", net.busy("viewer-more")) { self.load_viewer(net, &id, true); }
        });
    }

    fn library_view(&mut self, ui: &mut Ui, net: &mut Net) {
        widgets::heading(ui, "Add a dataset to the Lab");
        kit::muted(ui, "A .jsonl or .json file on this computer (full path), or a file of a Hugging Face dataset (owner/name:file.jsonl, or its link). It is converted into the Lab's format and split into parts.");
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.lib_from).char_limit(400).hint_text(if cfg!(windows) { "C:\\lessons\\set.jsonl or owner/name:file.jsonl" } else { "~/lessons/set.jsonl or owner/name:file.jsonl" }).desired_width(320.0));
            ui.add(egui::TextEdit::singleline(&mut self.lib_name).char_limit(60).hint_text("Name (from the file)").desired_width(180.0));
            let busy = net.busy("library");
            if kit::act(ui, Kind::Primary, if busy { "Adding..." } else { "Add it" }, busy || self.lib_from.trim().is_empty()) { self.add_library(net); }
        });
        if !self.lib_msg.is_empty() { ui.label(&self.lib_msg); }
    }

    fn runs_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let runs: Vec<Value> = kit::arr(lab, "runs").iter().filter(|r| ["write", "build", "sample"].contains(&kit::s(r, "kind"))).cloned().collect();
        if runs.is_empty() { return; }
        widgets::heading(ui, "Dataset jobs");
        for x in runs {
            kit::run_row(ui, &x);
            let t = &x["report"];
            let what = match kit::s(&x, "kind") { "write" => "synthetic data", "sample" => "sample examples from your files", _ => "examples from your files" };
            kit::muted(ui, &format!("{what}, teacher {}", kit::s(&x, "from")));
            if t.is_object() {
                let held = if kit::n(t, "held") > 0.0 { format!(", {} passages held back", kit::num_text(&t["held"])) } else { String::new() };
                kit::muted(ui, &match kit::s(&x, "kind") {
                    "write" => format!("{} examples written in {} minutes. Pick it under Datasets wherever a tool asks for one.", kit::num_text(&t["lessons"]), kit::num_text(&t["minutes"])),
                    "build" => format!("{} examples built in {} minutes{held}. Open it under Your datasets.", kit::num_text(&t["lessons"]), kit::num_text(&t["minutes"])),
                    _ => format!("{} sample examples in {} minutes{held}. They are under Dataset building, above.", kit::num_text(&t["lessons"]), kit::num_text(&t["minutes"])),
                });
            }
            if kit::s(&x, "state") == "running" && kit::act(ui, Kind::Danger, "Stop", net.busy("stop")) { self.stop(net); }
        }
    }
}

impl Tool for Datasets {
    fn id(&self) -> &'static str { "datasets" }
    fn title(&self) -> &'static str { "Datasets" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "books" }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match tag {
            "wplan" => self.wplan = kit::settle(r).unwrap_or_else(|e| json!({ "problems": [e], "notes": [] })),
            "bplan" => self.bplan = kit::settle(r).unwrap_or_else(|e| json!({ "problems": [e], "notes": [], "sample": [] })),
            "survey" => { match kit::settle(r) { Ok(v) => self.bsurvey = v, Err(e) => { self.msg = e; self.bsurvey = Value::Null; } } self.replan(net); }
            "write" | "sample" | "build" => self.after_start(tag, r, net),
            "pick-item" => match kit::settle(r) {
                Ok(v) => { let p = [kit::s(&v, "folder"), kit::s(&v, "file")].into_iter().find(|x| !x.is_empty()).unwrap_or("").to_string(); if !p.is_empty() { self.add_item(&p); self.replan(net); } }
                Err(e) => self.msg = e,
            },
            "viewer" => match kit::settle(r) { Ok(v) => self.viewer = v, Err(e) => { self.msg = e; self.viewer = Value::Null; } },
            "viewer-more" => match kit::settle(r) {
                Ok(mut v) => {
                    let mut cards = kit::arr(&self.viewer, "cards").to_vec();
                    cards.extend(kit::arr(&v, "cards").iter().cloned());
                    v["from"] = self.viewer.get("from").cloned().unwrap_or(json!(0));
                    v["cards"] = Value::Array(cards);
                    self.viewer = v;
                }
                Err(e) => self.msg = e,
            },
            "remove" => {
                if let Err(e) = kit::settle(r) { self.msg = e; }
                let id = kit::s(&self.viewer, "id").to_string();
                if !id.is_empty() { self.load_viewer(net, &id, false); }
                net.reload_lab = true;
            }
            "export-check" | "export" => match kit::settle(r) {
                Ok(mut v) => { v["id"] = self.export_info.get("id").cloned().unwrap_or(Value::Null); self.export_info = v; }
                Err(e) => { self.msg = e; if tag == "export-check" { self.export_info = Value::Null; } }
            },
            "pick-export" => match kit::settle(r) {
                Ok(v) => { let f = kit::s(&v, "folder").to_string(); if !f.is_empty() { self.export_folder = f.clone(); self.export_to(net, &f); } }
                Err(e) => self.msg = e,
            },
            "library" => {
                match kit::settle(r) {
                    Ok(v) => {
                        let skipped = if kit::n(&v, "skipped") > 0.0 { format!(" ({} rows left out: no answer, or an earlier turn of a longer chat)", kit::num_text(&v["skipped"])) } else { String::new() };
                        self.lib_msg = format!("Added {}: {} examples{skipped}.{}", kit::s(&v, "name"), kit::num_text(&v["count"]), if kit::s(&v, "license").is_empty() { " It came with no licence, so keep anything you make from it private." } else { "" });
                        self.lib_from.clear(); self.lib_name.clear();
                    }
                    Err(e) => self.lib_msg = e,
                }
                net.reload_lab = true;
            }
            "stop" => { if let Err(e) = kit::settle(r) { self.msg = e; } net.reload_lab = true; }
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A finished sample run leaves its examples in the build plan; a finished write or build changes the plans' notes.
        if (self.writing || self.building) && source::run_ended(ev, &["write", "build", "sample"]) { self.replan(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, "Training data for fine-tuning: generate it with a teacher model, build it from your own files, or add one you have.");
        if lab.is_null() { kit::muted(ui, "Reading the Lab..."); return; }
        kit::error(ui, &self.msg);
        self.runs_view(ui, net, lab);
        self.write_view(ui, net, lab);
        self.build_view(ui, net, lab);
        self.sets_view(ui, net, lab);
        self.library_view(ui, net);
    }
}
