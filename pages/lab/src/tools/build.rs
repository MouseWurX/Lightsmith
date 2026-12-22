//! Model builder: Bob's "Make a brain" tab (public/lab.js), with its goal recipes and estimate table
//! (public/lab-recipes.js, public/lab-recipes-list.js), templates (public/lab-templates.js), the Compare table and
//! saving results (public/lab-save.js). A job card picks which of the five steps show; the recipe is planned by the
//! brain after every change (POST /api/lab/plan), and Start sends it (POST /api/lab/start), asking before the brain
//! unloads the chat model from the GPU.
pub mod heal;
pub mod recipe;
pub mod save;
pub mod squeeze;
pub mod spec_form;
pub mod wicktrim;
pub mod wordtable;

use crate::kit::{self, Group, Net, Tool};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use recipe::{Cut, Recipe};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Edits to text fields and sliders wait this long before the recipe is planned again.
const SETTLE: Duration = Duration::from_millis(400);

const PARTS: [(&str, &str); 4] = [("general", "General knowledge"), ("tools", "Tool selection"), ("coding", "Coding"), ("following", "Instruction following")];

pub struct Build {
    /// The recipe being built (Bob's `r`).
    pub r: Recipe,
    pub job: String,
    pub step: String,
    /// The brain's last plan for the recipe: `{ problems, notes, skills, steps, text }`.
    pub plan: Value,
    plan_seq: u64,
    /// The estimate for the recipe: `{ here, rented, words }`.
    pub est: Value,
    est_seq: u64,
    pub show_recipe: bool,
    pub msg: String,
    /// A line after a model was put to use.
    pub note: String,
    /// Names of the chat models the brain would unload before starting (empty = not asking).
    pub ask_unload: Vec<String>,
    /// Goal recipes from GET /api/lab/recipes.
    pub recipes: Vec<Value>,
    pub device: String,
    pub recipe_id: String,
    applying: String,
    /// The last applied goal: `{ notes, size, source, forge }`.
    pub applied: Value,
    pub measures: Vec<Value>,
    pub picked: Vec<String>,
    pub table: Value,
    pub saved: String,
    /// The engine view after a change of engine (until `/api/lab` is read again).
    pub engine: Value,
    pub saves: HashMap<String, save::SavePanel>,
    save_tables: HashMap<String, save::Table>,
    /// The `/api/lab` view as last drawn (the action methods read the models from it).
    pub view: Value,
    edited: Option<Instant>,
    copied: bool,
    /// The recipe a Run again copied from (shows what changed until Done comparing).
    pub again_was: Value,
    /// Target hardware: a rented GPU through the Forge instead of this computer.
    pub rented: bool,
    /// Cutting in steps, as typed.
    steps_text: String,
    /// Heal after a cut: the form under a finished build job.
    pub heal: heal::Heal,
    /// The WickTrim job's own form.
    pub wick: wicktrim::Wick,
    /// The Train word table job's own form.
    pub words: wordtable::Table,
}

impl Default for Build {
    fn default() -> Self {
        Build {
            r: Recipe::default(), job: String::new(), step: "brain".into(), plan: Value::Null, plan_seq: 0, est: Value::Null, est_seq: 0,
            show_recipe: false, msg: String::new(), note: String::new(), ask_unload: vec![], recipes: vec![], device: "here".into(), recipe_id: String::new(),
            applying: String::new(), applied: Value::Null, measures: vec![], picked: vec![], table: Value::Null, saved: String::new(), engine: Value::Null,
            saves: HashMap::new(), save_tables: HashMap::new(), view: Value::Null, edited: None, copied: false, again_was: Value::Null,
            rented: false, steps_text: String::new(),
            heal: heal::Heal::default(), wick: wicktrim::Wick::default(), words: wordtable::Table::default(),
        }
    }
}

fn brain_of<'v>(view: &'v Value, id: &str) -> Option<&'v Value> { kit::arr(view, "brains").iter().find(|b| kit::s(b, "id") == id) }
fn facts(b: Option<&Value>) -> Value { b.and_then(|b| b.get("facts")).cloned().unwrap_or(Value::Null) }
fn running(view: &Value) -> bool { kit::arr(view, "runs").iter().any(|x| kit::s(x, "state") == "running") }
fn gb(v: f64) -> String { let r = (v * 10.0).round() / 10.0; if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{:.1}", r) } }

/// A radio option with a hint and, when `dis` is not empty, greyed with the reason. Returns true when picked.
fn opt(ui: &mut Ui, on: bool, label: &str, hint: &str, dis: &str) -> bool {
    let mut hit = false;
    ui.add_enabled_ui(dis.is_empty(), |ui| { hit = ui.radio(on, label).clicked(); });
    if !hint.is_empty() { ui.indent(label, |ui| kit::muted(ui, hint)); }
    if !dis.is_empty() { ui.indent((label, "dis"), |ui| kit::muted(ui, dis)); }
    hit && !on
}

/// A check box with a hint and an optional reason it is greyed. Returns true when it changed.
fn tick(ui: &mut Ui, on: &mut bool, label: &str, hint: &str, dis: &str) -> bool {
    let c = ui.add_enabled(dis.is_empty(), egui::Checkbox::new(on, label)).changed();
    if !hint.is_empty() { ui.indent(label, |ui| kit::muted(ui, hint)); }
    if !dis.is_empty() { ui.indent((label, "dis"), |ui| kit::muted(ui, dis)); }
    c
}

/// A method that is listed but not available yet.
fn later(ui: &mut Ui, label: &str, hint: &str) {
    ui.horizontal(|ui| { ui.add_enabled(false, egui::Label::new(label)); badge(ui, Status::Off, "Planned"); });
    ui.indent(label, |ui| kit::muted(ui, hint));
}

impl Build {
    fn brain(&self) -> Option<&Value> { brain_of(&self.view, &self.r.from) }
    fn has(&self, part: &str) -> bool { recipe::has_part(&self.job, part) }

    // ---- actions (each is what a button or a change in the page does) ----

    /// Asks the brain to plan the recipe and estimate it. Older answers still in flight are ignored when they arrive.
    pub fn replan(&mut self, net: &mut Net) {
        self.edited = None;
        if self.r.from.is_empty() { self.plan = Value::Null; self.est = Value::Null; return; }
        self.plan_seq += 1; self.est_seq += 1;
        let rj = self.r.to_json();
        net.post(&format!("plan:{}", self.plan_seq), "/api/lab/plan", json!({ "recipe": rj }));
        net.post(&format!("estimate:{}", self.est_seq), "/api/lab/estimate", json!({ "recipe": rj, "id": self.recipe_id }));
    }

    /// Marks the recipe as edited by typing or dragging; it is planned once the edits settle.
    pub fn touch(&mut self) { self.edited = Some(Instant::now()); }

    /// Picks a job card. Clears the parts of the recipe that job does not use. Abliteration opens Forge.
    pub fn pick_job(&mut self, net: &mut Net, id: &str) {
        let Some(j) = recipe::job(id) else { self.job.clear(); return };
        if j.forge { net.open = Some("forge"); return; }
        if id == "wicktrim" { self.job = id.to_string(); self.msg.clear(); self.wick.replan(net); return; }
        if id == "wordtable" { self.job = id.to_string(); self.msg.clear(); self.words.replan(net); return; }
        self.job = id.to_string(); self.step = "brain".into(); self.msg.clear();
        if !self.has("senses") { self.r.smaller.sight = false; self.r.smaller.hearing = false; }
        if !self.has("cut") { self.r.smaller.cut = None; self.r.smaller.try_first = false; self.r.template.clear(); }
        if !self.has("files") { self.r.smaller.files.clear(); self.r.smaller.measure = false; }
        self.replan(net);
    }

    /// Picks the base model. Names the new model after it if no name is set, and resets step 3.
    pub fn set_from(&mut self, net: &mut Net, id: &str) {
        self.r.from = id.to_string();
        let name = self.brain().map(|b| kit::s(b, "name").to_string()).unwrap_or_default();
        if self.r.name.is_empty() && !name.is_empty() { self.r.name = format!("{} Lab", name); }
        self.r.smaller = recipe::Smaller { try_stop: true, ..Default::default() };
        self.r.template.clear();
        if self.recipe_id.is_empty() { self.applied = Value::Null; } else { self.recipe_id.clear(); self.applied = Value::Null; }
        self.replan(net);
    }

    pub fn set_step(&mut self, id: &str) { if recipe::steps_of(&self.job).iter().any(|(s, _)| *s == id) { self.step = id.to_string(); } }
    pub fn next(&mut self) { let st = recipe::steps_of(&self.job); let i = st.iter().position(|(s, _)| *s == self.step).unwrap_or(0); self.step = st[(i + 1).min(st.len() - 1)].0.to_string(); }
    pub fn back(&mut self) { let st = recipe::steps_of(&self.job); let i = st.iter().position(|(s, _)| *s == self.step).unwrap_or(0); self.step = st[i.saturating_sub(1)].0.to_string(); }

    /// Starts from a template ("" for none). A template the model can't use is ignored.
    pub fn set_template(&mut self, net: &mut Net, id: &str) {
        match recipe::template(id) {
            None => self.r.template.clear(),
            Some(t) => {
                let b = self.brain().cloned();
                let f = facts(b.as_ref());
                let name = b.as_ref().map(|b| kit::s(b, "name").to_string()).unwrap_or_default();
                if recipe::template_why_not(t, kit::n(&f, "experts"), &name).is_empty() {
                    let cuts = b.as_ref().map(|b| kit::arr(b, "cuts").to_vec()).unwrap_or_default();
                    let keep = cuts.get(1).or(cuts.first()).map(|c| kit::n(c, "keep") as u32).filter(|k| *k > 0).unwrap_or(8);
                    self.r = recipe::apply_template(&self.r, t, keep, kit::b(&f, "fullSize"), &name);
                }
            }
        }
        self.replan(net);
    }

    /// Fills the recipe from a goal for the chosen device (POST /api/lab/recipes/apply).
    pub fn use_goal(&mut self, net: &mut Net, id: &str) {
        self.applying = id.to_string();
        net.post("apply", "/api/lab/recipes/apply", json!({ "recipe": self.r.to_json(), "id": id, "device": self.device }));
    }

    pub fn set_device(&mut self, net: &mut Net, d: &str) {
        self.device = d.to_string();
        if !self.recipe_id.is_empty() { let id = self.recipe_id.clone(); self.use_goal(net, &id); }
    }

    /// Loads a saved recipe from `lab.recipes` by position.
    pub fn use_saved(&mut self, net: &mut Net, i: usize) {
        let Some(x) = kit::arr(&self.view, "recipes").get(i).cloned() else { return };
        let mut r = Recipe::from_json(&x);
        if brain_of(&self.view, &r.from).is_none() { r.from.clear(); }
        self.r = r;
        if self.job.is_empty() { self.job = "full".into(); }
        self.replan(net);
    }

    /// Start (POST /api/lab/start). With `unload`, the brain unloads the chat model first.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("start", "/api/lab/start", json!({ "recipe": self.r.to_json(), "unload": unload }));
    }
    pub fn not_now(&mut self) { self.ask_unload.clear(); }
    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }
    /// Puts a finished model to use in the app (POST /api/lab/use).
    pub fn use_run(&mut self, net: &mut Net, run: &str) { self.note.clear(); net.post("use", "/api/lab/use", json!({ "run": run })); }
    /// Save as recipe (POST /api/lab/recipe).
    pub fn save_recipe(&mut self, net: &mut Net) { self.msg.clear(); net.post("save-recipe", "/api/lab/recipe", json!({ "recipe": self.r.to_json() })); }
    /// The Lab's engine: "" (same as the chat models), "brainengine" or "llamacpp".
    pub fn set_engine(&mut self, net: &mut Net, engine: &str) { net.post("engine", "/api/lab/engine", json!({ "engine": engine })); }

    /// Ticks or unticks a measured model for Compare; two or more ask the brain for the table.
    pub fn toggle_measure(&mut self, net: &mut Net, id: &str, on: bool) {
        self.picked.retain(|x| x != id);
        if on { self.picked.push(id.to_string()); }
        self.saved.clear();
        if self.picked.len() >= 2 { net.post("compare", "/api/lab/compare", json!({ "ids": self.picked })); } else { self.table = Value::Null; }
    }
    /// Saves the Compare table as "csv" or "json" in the Lab's compare folder.
    pub fn save_compare(&mut self, net: &mut Net, format: &str) { net.post("compare-save", "/api/lab/compare", json!({ "ids": self.picked, "save": format })); }

    /// Saves a result table (POST /api/lab/save) with the choices in its panel `key`.
    pub fn save_result(&mut self, net: &mut Net, key: &str, t: save::Table) {
        let p = self.saves.entry(key.to_string()).or_default();
        p.saved.clear(); p.error.clear();
        net.post(&format!("save:{}", key), "/api/lab/save", save::body(&t, p));
        self.save_tables.insert(key.to_string(), t);
    }

    // ---- drawing ----

    fn engine_row(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let en = if self.engine.is_null() { lab.get("engine").cloned().unwrap_or(Value::Null) } else { self.engine.clone() };
        ui.horizontal_wrapped(|ui| {
            ui.label("Lab engine");
            let here = kit::b(&en, "brainEngineHere");
            let cur = kit::s(&en, "pick").to_string();
            let items = [("", "Same as the chat models"), ("brainengine", "Brain Engine"), ("llamacpp", "llama.cpp")];
            let shown = items.iter().find(|(v, _)| *v == cur).map(|(_, l)| *l).unwrap_or(items[0].1);
            let mut pick = None;
            egui::ComboBox::from_id_salt("build-engine").selected_text(shown).width(200.0).show_ui(ui, |ui| {
                for (v, l) in items {
                    let off = v == "brainengine" && !here;
                    let text = if off { format!("{} (not installed)", l) } else { l.to_string() };
                    if ui.add_enabled(!off, egui::Button::selectable(cur == v, text)).clicked() && cur != v { pick = Some(v); }
                }
            });
            if let Some(v) = pick { self.set_engine(net, v); }
            if kit::b(&en, "found") || en.is_null() {
                let ver = kit::s(&en, "version"); if !ver.is_empty() { kit::muted(ui, ver); }
            } else {
                kit::muted(ui, "No engine found yet.");
                if kit::act(ui, Kind::Secondary, "Open Settings", false) { net.cx.go_to = Some("settings"); }
            }
        });
    }

    fn jobs(&mut self, ui: &mut Ui, net: &mut Net) {
        widgets::heading(ui, "What do you want to do?");
        kit::muted(ui, "Each job shows only the steps it needs.");
        let mut pick = None;
        // As many columns of job cards as fit (one to three), each card as wide as its column, with the text
        // wrapped inside it, so the cards never run past the page at 1280 px wide or narrower.
        let (gap, pad) = (SPACE[2], 2.0 * SPACE[2] + 2.0);
        let cols = job_columns(ui.available_width(), gap, pad);
        let w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32 - pad).floor().max(1.0);
        let t = widgets::theme(ui);
        ui.vertical(|ui| { ui.spacing_mut().item_spacing.y = gap; for row in recipe::JOBS.chunks(cols) {
            // Cards in a row share the tallest one's height: its two lines of text laid out at the card's width.
            let sp = ui.spacing().item_spacing.y;
            let text_h = |rt: RichText, ui: &Ui| egui::WidgetText::from(rt).into_galley(ui, Some(egui::TextWrapMode::Wrap), w, egui::FontSelection::Default).size().y;
            let tall = row.iter().map(|j| text_h(widgets::strong(j.title, BODY), ui) + sp + text_h(RichText::new(j.what).size(SMALL), ui)).fold(64.0_f32, f32::max);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for j in row {
                    let on = self.job == j.id;
                    let r = egui::Frame::new().fill(if on { t.surface2 } else { t.surface }).stroke(egui::Stroke::new(1.0_f32, if on { t.accent } else { t.border }))
                        .corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(egui::Margin::same(SPACE[2] as i8))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(w); ui.set_min_height(tall);
                                ui.add(egui::Label::new(widgets::strong(j.title, BODY).color(t.text)).wrap());
                                ui.add(egui::Label::new(RichText::new(j.what).size(SMALL).color(t.muted)).wrap());
                            });
                        }).response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() { pick = Some(j.id); }
                }
            });
        } });
        if let Some(id) = pick { self.pick_job(net, id); }
    }

    fn gallery(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.recipes.is_empty() { return; }
        let have = self.brain().is_some();
        widgets::heading(ui, "Start from a goal");
        kit::muted(ui, &format!("Pick what the model is for and where it runs; steps 2 to 5 are filled in, and nothing starts until you press Start.{}", if have { "" } else { " Choose a base model in step 1 first." }));
        ui.horizontal(|ui| {
            ui.label("Target device");
            let card = kit::n(lab, "cardGB");
            let items: Vec<(String, String)> = recipe::DEVICES.iter().map(|(id, l)| (id.to_string(), if *id == "here" && card > 0.0 { format!("{} ({} GB GPU)", l, gb(card)) } else { l.to_string() })).collect();
            let mut d = self.device.clone();
            if kit::pick(ui, "build-device", &mut d, &items, "This computer") { self.set_device(net, &d); }
        });
        let list = self.recipes.clone();
        for x in &list {
            let id = kit::s(x, "id").to_string();
            kit::card(ui, |ui| {
                ui.horizontal(|ui| { ui.label(widgets::strong(kit::s(x, "title"), BODY)); kit::muted(ui, kit::s(x, "for")); });
                kit::muted(ui, kit::s(x, "help"));
                if kit::b(x, "later") { badge(ui, Status::Off, "Planned"); }
                else if kit::b(x, "measureOnly") { if ui.add_enabled(have, egui::Button::new("Open router statistics")).clicked() { net.open = Some("usage"); } }
                else {
                    let label = if self.recipe_id == id { "Apply again" } else { "Use this goal" };
                    let busy = net.busy("apply");
                    if ui.add_enabled(have && !busy, egui::Button::new(label)).clicked() { self.use_goal(net, &id); }
                }
            });
        }
        if !self.applied.is_null() {
            kit::card(ui, |ui| {
                let sz = &self.applied["size"];
                if sz.is_object() {
                    let title = self.recipes.iter().find(|x| kit::s(x, "id") == self.recipe_id).map(|x| kit::s(x, "title")).unwrap_or("");
                    let cut = if kit::b(sz, "whole") { "no pruning needed".to_string() } else { format!("{} experts per layer", kit::num_text(&sz["keep"])) };
                    let ty = kit::s(sz, "type");
                    ui.label(format!("{} for {}: {}, about {} GB{}.", title, kit::s(sz, "device"), cut, kit::num_text(&sz["gb"]), if ty.is_empty() { String::new() } else { format!(" as {}", ty) }));
                }
                for n in kit::strs(&self.applied, "notes") { kit::muted(ui, &n); }
            });
        }
    }

    fn templates(&mut self, ui: &mut Ui, net: &mut Net) {
        let b = self.brain().cloned();
        let f = facts(b.as_ref());
        let name = b.as_ref().map(|b| kit::s(b, "name").to_string()).unwrap_or_default();
        widgets::heading(ui, "Start from a template");
        let cur = recipe::template(&self.r.template);
        let mut pick = None;
        ui.add_enabled_ui(b.is_some(), |ui| {
            egui::ComboBox::from_id_salt("build-template").selected_text(cur.map(|t| t.title).unwrap_or("None: choose every option yourself")).width(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(cur.is_none(), "None: choose every option yourself").clicked() && cur.is_some() { pick = Some(""); }
                for t in recipe::TEMPLATES.iter() {
                    let why = recipe::template_why_not(t, kit::n(&f, "experts"), &name);
                    let text = if why.is_empty() { t.title.to_string() } else { format!("{} ({})", t.title, if t.later { "not available yet" } else if t.place == "rented" { "rented GPU" } else { "not for this model" }) };
                    if ui.add_enabled(why.is_empty(), egui::Button::selectable(self.r.template == t.id, text)).clicked() { pick = Some(t.id); }
                }
            });
        });
        if let Some(id) = pick { self.set_template(net, id); }
        let help = if b.is_none() { "Choose a base model first; a template then fills steps 2 to 5 for it.".to_string() }
            else if let Some(t) = cur { let why = recipe::template_why_not(t, kit::n(&f, "experts"), &name); format!("{} {}", t.help, if why.is_empty() { "You can still change every option." } else { why.as_str() }) }
            else { "A template is a proven recipe with the options already set. Greyed ones need a rented GPU or are not available yet.".into() };
        kit::muted(ui, &help);
    }

    fn brain_step(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let brains = kit::arr(lab, "brains");
        if brains.is_empty() { kit::get_models(ui, net, "There are no models the Lab can work with yet. Download one first (any model that runs on the built-in engine)."); return; }
        widgets::heading(ui, "Which model do you want to start from?");
        let mut pick = None;
        for b in brains {
            let id = kit::s(b, "id");
            let f = &b["facts"];
            let mut label = kit::s(b, "name").to_string();
            if kit::b(b, "madeInLab") { label.push_str(" (made in the Lab)"); }
            if kit::b(b, "community") { label.push_str(", community"); }
            if !f.is_object() {
                let e = kit::s(b, "error");
                opt(ui, false, &label, "", if e.is_empty() { "The file could not be read." } else { e });
                continue;
            }
            let mut can = vec![if kit::n(f, "experts") > 0.0 { format!("expert pruning ({} experts per layer, {} active per token)", kit::num_text(&f["experts"]), kit::num_text(&f["used"])) } else { "everything except expert pruning (dense model)".into() }];
            if kit::b(f, "sight") { can.push("vision encoder removal".into()); }
            if kit::b(f, "hearing") { can.push("audio encoder removal".into()); }
            can.push(if kit::b(f, "fullSize") { "quantization".into() } else { format!("already quantized ({})", kit::s(f, "fileType")) });
            let lic = kit::s(b, "license");
            let hint = format!("{} GB. {} In the Lab: {}.{}", kit::num_text(&f["sizeGB"]), kit::s(b, "fit"), can.join(", "), if lic.is_empty() { String::new() } else { format!(" License: {}.", lic) });
            if opt(ui, self.r.from == id, &label, &hint, "") { pick = Some(id.to_string()); }
        }
        if let Some(id) = pick { self.set_from(net, &id); }
        if self.r.from.is_empty() {
            let n = recipe::steps_of(&self.job).len();
            ui.label(widgets::strong(&format!("Choose a model above to continue. {} open once a model is chosen.", if n > 2 { format!("Steps 2 to {} and Next", n) } else { "Step 2 and Next".into() }), BODY));
        }
        ui.horizontal(|ui| {
            ui.label("Name for the new model");
            if ui.add(egui::TextEdit::singleline(&mut self.r.name).char_limit(60).desired_width(260.0)).changed() { self.touch(); }
        });
    }

    fn lessons_step(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        widgets::heading(ui, "Calibration data");
        kit::muted(ui, "Examples of your workload. The Lab counts which experts they route to, so pruning keeps those, and the importance matrix is measured on them.");
        let mut kind = None;
        let k = self.r.lessons.kind.clone();
        if opt(ui, k == "none", "None", "For jobs that need no calibration data: removing an encoder, quantizing, or pruning with a keep list.", "") { kind = Some("none"); }
        if opt(ui, k == "chats", "My chat history", "Your past chats, as they are. They stay on this computer.", "") { kind = Some("chats"); }
        let sets = kit::arr(lab, "lessonSets");
        if !sets.is_empty() && opt(ui, k == "set", "A dataset made in the Lab", "One written with a teacher model, or built from your own files.", "") { kind = Some("set"); }
        if k == "set" {
            let skills = kit::arr(lab, "lessonSkills");
            let skill = |id: &str| skills.iter().find(|x| kit::s(x, "id") == id).map(|x| kit::s(x, "label").to_string()).unwrap_or_else(|| id.to_string());
            let items: Vec<(String, String)> = sets.iter().map(|x| {
                let sk = kit::strs(x, "skills");
                (kit::s(x, "id").to_string(), format!("{}: {} examples{}{}{}", kit::s(x, "name"), kit::num_text(&x["count"]), if sk.is_empty() { String::new() } else { format!(" ({})", sk.iter().map(|s| skill(s)).collect::<Vec<_>>().join(", ")) }, if kit::b(x, "built") { ", built from your files" } else { "" }, if kit::b(x, "done") { "" } else { ", unfinished" }))
            }).collect();
            ui.indent("set", |ui| { if kit::pick(ui, "build-set", &mut self.r.lessons.set, &items, "Choose a dataset") { self.replan(net); } });
        }
        if opt(ui, k == "file", "A dataset file", "A lessons.jsonl, or any text file.", "") { kind = Some("file"); }
        if k == "file" {
            ui.indent("file", |ui| { ui.horizontal(|ui| { ui.label("File"); if ui.add(egui::TextEdit::singleline(&mut self.r.lessons.file).desired_width(360.0).hint_text("Path to lessons.jsonl")).changed() { self.r.lessons.file = self.r.lessons.file.trim().trim_matches('"').to_string(); self.touch(); } }); });
        }
        if k != "none" {
            ui.horizontal(|ui| {
                ui.label("Chunks to count");
                if ui.add(egui::Slider::new(&mut self.r.lessons.chunks, 20..=2000).step_by(20.0)).changed() { self.touch(); }
                kit::muted(ui, &format!("About {} minutes on a 16 GB GPU.", (self.r.lessons.chunks as f64 / 20.0).round().max(1.0)));
            });
        }
        if let Some(kd) = kind { self.r.lessons.kind = kd.to_string(); self.replan(net); }
        ui.horizontal(|ui| {
            kit::muted(ui, "To write a dataset with a teacher model, or build one from your files, use Datasets.");
            if kit::act(ui, Kind::Ghost, "Open Datasets", false) { net.open = Some("datasets"); }
        });
        later(ui, "Teacher logits (top 32)", "Saves the teacher's top 32 token probabilities, not just its answer. A student learns far more that way.");
    }

    fn smaller_step(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let b = self.brain().cloned();
        let f = facts(b.as_ref());
        let bname = b.as_ref().map(|b| kit::s(b, "name").to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "this model".into());
        let cuts: Vec<Value> = b.as_ref().map(|b| kit::arr(b, "cuts").to_vec()).unwrap_or_default();
        let title = match recipe::job(&self.job) { Some(j) if j.id != "full" => j.title.to_string(), _ => "Compression (runs in this order)".into() };
        widgets::heading(ui, &title);
        let mut changed = false;
        if self.has("senses") {
            let rgb = kit::n(&f, "readerGB");
            let sight_hint = if kit::b(&f, "sight") { format!("Drops the image projector (mmproj). Saves about {} GB on disk and in VRAM. The model can no longer read images; nothing else changes.", gb(if rgb > 0.0 { rgb } else { 1.0 })) } else { String::new() };
            changed |= tick(ui, &mut self.r.smaller.sight, "Remove vision encoder", &sight_hint, if kit::b(&f, "sight") { "" } else { "This model has no vision encoder." });
            changed |= tick(ui, &mut self.r.smaller.hearing, "Remove audio encoder", if kit::b(&f, "hearing") { "Drops the audio projector. The model can no longer read audio; nothing else changes." } else { "" }, if kit::b(&f, "hearing") { "" } else { "This model has no audio encoder." });
        }
        if self.has("cut") {
            let mut on = self.r.smaller.cut.is_some();
            if tick(ui, &mut on, "MoE expert pruning", "Keeps the experts your calibration data uses and removes the rest. General knowledge degrades, so evaluate the result.", if kit::n(&f, "experts") > 0.0 { "" } else { "This model is not a mixture-of-experts model." }) {
                self.r.smaller.cut = if on { Some(Cut::cover()) } else { None };
                if !on { self.r.smaller.try_first = false; }
                changed = true;
            }
            if self.r.smaller.cut.is_some() { changed |= self.cut_options(ui, &f, &bname, &cuts, lab); }
        }
        if self.has("later") {
            later(ui, "Layer pruning (experimental)", "Removes the least-used layers.");
            later(ui, "Width pruning (experimental)", "Makes every layer narrower. The most damaging; needs the longest healing.");
            later(ui, "Healing fine-tune", "Distillation from the parent model, so the pruned model recovers what it lost.");
            later(ui, "Merge the LoRA adapter", "Merges the healing adapter into the model weights.");
        }
        if self.has("files") {
            widgets::heading(ui, "Quantization (llama-quantize)");
            let full = kit::b(&f, "fullSize");
            if !full { kit::muted(ui, &format!("{} is already quantized ({}). Quantization needs the full-precision file (F16 or BF16).", bname, if kit::s(&f, "fileType").is_empty() { "?" } else { kit::s(&f, "fileType") })); }
            let size = kit::n(&f, "sizeGB");
            for t in kit::strs(lab, "types") {
                if t == "Q3_K_M" && (if size > 0.0 { size } else { 99.0 }) > 16.0 { continue; }
                let mut on = self.r.smaller.files.contains(&t);
                let hint = if size > 0.0 { format!("About {} GB from this model{}.", gb(size * recipe::type_share(&t)), if self.r.smaller.cut.is_some() { " before pruning" } else { "" }) } else { String::new() };
                if tick(ui, &mut on, &recipe::type_label(&t), &hint, if full { "" } else { "Needs the full-precision file." }) {
                    let first = self.r.smaller.files.is_empty();
                    self.r.smaller.files.retain(|x| *x != t);
                    if on { self.r.smaller.files.push(t.clone()); }
                    if first && on && self.r.lessons.kind != "none" { self.r.smaller.measure = true; }
                    if self.r.smaller.files.is_empty() { self.r.smaller.measure = false; }
                    changed = true;
                }
            }
            changed |= self.squeeze_options(ui, full, size);
            if !self.r.smaller.files.is_empty() || self.r.smaller.fit > 0.0 {
                changed |= tick(ui, &mut self.r.smaller.measure, "Importance matrix (imatrix), recommended", "Measures which weights matter most on your calibration data, so the quantized files lose less. Adds a few minutes.", if self.r.lessons.kind == "none" { "Needs calibration data: choose a source in step 2." } else { "" });
            }
        }
        if changed { self.replan(net); }
    }

    /// The options under MoE expert pruning. Returns true when the recipe changed.
    fn cut_options(&mut self, ui: &mut Ui, f: &Value, bname: &str, cuts: &[Value], lab: &Value) -> bool {
        let skills = kit::strs(&self.plan, "skills");
        let experts = kit::n(f, "experts") as u32;
        let used = (kit::n(f, "used") as u32).max(1);
        let full = f.get("fullSize").and_then(Value::as_bool);
        let engine = kit::b(lab, "brainEngine");
        let default_keep = cuts.get(1).or(cuts.first()).map(|c| kit::n(c, "keep") as u32).filter(|k| *k > 0).unwrap_or(8);
        let mut changed = false;
        let mut try_first = self.r.smaller.try_first;
        let mut try_stop = self.r.smaller.try_stop;
        let Some(cut) = self.r.smaller.cut.as_mut() else { return false };
        ui.indent("cut", |ui| {
            let how = cut.how.clone();
            let mut new_how = None;
            if opt(ui, how == "cover", "Coverage-based pruning (recommended)", "Keeps the experts each skill needs, not only the most active overall.", "") { new_how = Some("cover"); }
            if how == "cover" {
                ui.indent("cover", |ui| {
                    kit::muted(ui, "Share of each skill's routing to keep");
                    for (v, l, h) in [(0.95, "95% (recommended)", "Each skill keeps the experts doing 95% of its work."), (0.9, "90%", "Smaller, but every skill loses a little more."), (0.99, "99%", "Larger. Almost nothing is lost.")] {
                        if opt(ui, (cut.cover - v).abs() < 1e-9, l, h, "") { cut.cover = v; changed = true; }
                    }
                    if skills.len() > 1 {
                        kit::muted(ui, "Protect these skills more (99%)");
                        let items: Vec<(String, String)> = skills.iter().map(|k| (k.clone(), k.clone())).collect();
                        if kit::checks(ui, &items, &mut cut.strong) { changed = true; }
                    }
                });
            }
            if opt(ui, how == "busiest", "Top-k by activation", "Keeps the most-activated experts across all your calibration data.", "") { new_how = Some("busiest"); }
            if opt(ui, how == "reap", "REAP scoring", "Keeps the experts that change the answer most: the router's weight times how much each expert writes, averaged per pick (REAP, arXiv 2510.13999). Lamplight reads your calibration data to measure it.", if engine { "" } else { "Needs Brain Engine (Lamplight) for its expert mass. Install it in Settings, Engines." }) { new_how = Some("reap"); }
            if opt(ui, how == "file", "Keep list from a file", "A keep list saved from an earlier prune (a *-keep.json).", "") { new_how = Some("file"); }
            if how == "file" {
                ui.horizontal(|ui| { ui.label("Keep list file"); if ui.add(egui::TextEdit::singleline(&mut cut.file).desired_width(360.0)).lost_focus() { cut.file = cut.file.trim().trim_matches('"').to_string(); changed = true; } });
            }
            if let Some(h) = new_how {
                cut.how = h.to_string();
                if h == "cover" { if cut.cover == 0.0 { cut.cover = 0.95; } cut.keep = 0; } else if cut.keep == 0 { cut.keep = default_keep; }
                changed = true;
            }
            kit::muted(ui, "Experts to keep per layer");
            ui.indent("keep", |ui| {
                if cut.how == "cover" && opt(ui, cut.keep == 0, "Automatic (recommended)", "Works out how many the skills need. The report says how many were kept.", "") { cut.keep = 0; changed = true; }
                for c in cuts {
                    let k = kit::n(c, "keep") as u32;
                    if opt(ui, cut.keep == k, &format!("{} experts, about {} GB", k, kit::num_text(&c["gb"])), kit::s(c, "fit"), "") { cut.keep = k; changed = true; }
                }
                let custom = cut.keep != 0 && !cuts.iter().any(|c| kit::n(c, "keep") as u32 == cut.keep);
                ui.horizontal(|ui| {
                    if ui.radio(custom, "Custom").clicked() && !custom { cut.keep = default_keep.max(used); changed = true; }
                    let mut k = if cut.keep == 0 { default_keep } else { cut.keep };
                    if ui.add(egui::DragValue::new(&mut k).range(used..=experts.saturating_sub(1).max(used))).changed() { cut.keep = k; changed = true; }
                });
            });
            let stepwise = cut.how == "busiest" || cut.how == "reap";
            let mut in_steps = !cut.steps.is_empty();
            if tick(ui, &mut in_steps, "Prune in steps", "Prunes a few experts at a time and ranks them again on the model left after each step, so every step judges the model as it is by then. Takes longer; each step's file is removed once the next is made.", if !stepwise { "Works with Top-k by activation or REAP scoring." } else if try_first { "Not with runtime expert masking first, which tests one keep list on the full model." } else { "" }) {
                cut.steps = if in_steps { squeeze::first_step(experts, cut.keep) } else { vec![] };
                self.steps_text = squeeze::steps_text(&cut.steps);
                changed = true;
            }
            if !cut.steps.is_empty() {
                if self.steps_text.is_empty() { self.steps_text = squeeze::steps_text(&cut.steps); }
                ui.indent("steps", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Experts per layer at each step before the last");
                        if ui.add(egui::TextEdit::singleline(&mut self.steps_text).desired_width(140.0)).lost_focus() {
                            let v = squeeze::parse_steps(&self.steps_text);
                            if v != cut.steps { cut.steps = v; changed = true; }
                            self.steps_text = squeeze::steps_text(&cut.steps);
                        }
                    });
                    kit::muted(ui, &format!("Largest first, for example {}; the last step keeps {}.", squeeze::steps_text(&squeeze::first_step(experts, cut.keep.max(used))), cut.keep));
                });
            }
            let mut fold = cut.fold;
            if tick(ui, &mut fold, "Expert merging instead of dropping", "Merges each removed expert into the most similar kept expert, so some of what it knew stays. Slower than pruning; still needs a healing fine-tune.", if full == Some(false) { "Needs the full-precision file (F16 or BF16); this one is quantized." } else { "" }) { cut.fold = fold; changed = true; }
            if tick(ui, &mut try_first, "Runtime expert masking first", &format!("Evaluates {} with only the kept experts enabled, so you see the score before anything is pruned.", bname), if engine { "" } else { "Needs Brain Engine, which can disable experts at runtime. Install it in Settings, Engines." }) { try_stop = try_first; changed = true; }
            if try_first {
                ui.indent("trystop", |ui| { if tick(ui, &mut try_stop, "Stop if the Lab test score drops more than 10 points", "Then nothing is pruned, and you can keep more experts or protect more skills.", "") { changed = true; } });
            }
        });
        self.r.smaller.try_first = try_first; self.r.smaller.try_stop = try_stop;
        changed
    }

    /// More ways to squeeze at the same size (build/squeeze.rs). Returns true when the recipe changed.
    fn squeeze_options(&mut self, ui: &mut Ui, full: bool, size: f64) -> bool {
        let mut changed = false;
        let dis = if full { "" } else { "Needs the full-precision file." };
        let mut q2 = self.r.smaller.files.iter().any(|t| t == "Q2_K");
        let hint = if size > 0.0 { format!("About {} GB from this model. For models of 35B and up, after a quality check; smaller models stay at Q4.", gb(size * recipe::type_share("Q2_K"))) } else { "For models of 35B and up, after a quality check; smaller models stay at Q4.".into() };
        if tick(ui, &mut q2, "Q2_K", &hint, dis) {
            self.r.smaller.files.retain(|x| x != "Q2_K");
            if q2 { self.r.smaller.files.push("Q2_K".into()); } else { self.r.smaller.odd_q2 = false; }
            changed = true;
        }
        changed |= tick(ui, &mut self.r.smaller.odd_q2, "Q2_0 for odd-shaped parts", "2-bit types pack rows of 256 numbers, so parts of another width (such as 640-wide experts) fall back to about 4.5 bits. Q2_0 packs rows of 64 and keeps them at 2 bits.", if !full { dis } else if !q2 { "Applies to the Q2_K file: tick Q2_K first." } else { "" });
        let mut fit = self.r.smaller.fit > 0.0;
        if tick(ui, &mut fit, "Bits by part: fit a size", "Makes one more file that lands on the size you set: every part is tried at each type and the mix that loses least is kept (llama-quantize --target-size, in Lamplight 48 and newer).", dis) {
            self.r.smaller.fit = if fit { squeeze::fit_default(size) } else { 0.0 };
            changed = true;
        }
        if self.r.smaller.fit > 0.0 {
            ui.indent("fit", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Size in GB");
                    let mut g = self.r.smaller.fit;
                    if ui.add(egui::DragValue::new(&mut g).range(0.5..=1000.0).speed(0.1).max_decimals(1)).changed() { self.r.smaller.fit = g; self.touch(); }
                });
            });
        }
        for (label, hint) in squeeze::NOT_YET { later(ui, label, hint); }
        changed
    }

    fn where_step(&mut self, ui: &mut Ui, net: &mut Net) {
        widgets::heading(ui, "Target hardware");
        if opt(ui, !self.rented, "This computer", "Free. Uses this GPU and disk. You are asked before the chat model is unloaded, and jobs wait while Gaming mode is on.", "") { self.rented = false; }
        let hand = squeeze::forge_handoff(&self.r);
        if opt(ui, self.rented, "A rented GPU (Forge)", "The cut, its healing fine-tune and the running files are made on one rented GPU, with the spending limits you set in the Forge.", if hand.is_none() { "Pick MoE expert pruning in step 3 first: the Forge makes cut models." } else { "" }) { self.rented = true; }
        if let (true, Some(h)) = (self.rented, hand) {
            ui.indent("rented", |ui| {
                kit::muted(ui, &squeeze::forge_words(&h));
                if kit::act(ui, Kind::Primary, "Open in the Forge", false) { net.hand("forge", h.clone()); }
            });
        }
    }

    fn test_step(&mut self, ui: &mut Ui, net: &mut Net) {
        widgets::heading(ui, "Evaluate and deploy");
        ui.label(format!("Every Lab model takes the Lab test before it can be used: {}.", PARTS.iter().map(|(_, l)| l.to_lowercase()).collect::<Vec<_>>().join(", ")));
        let name = self.brain().map(|b| kit::s(b, "name").to_string()).unwrap_or_else(|| "the base model".into());
        if tick(ui, &mut self.r.compare, &format!("Also evaluate {} for comparison", name), "Takes about as long again. Shows whether the new model regressed.", "") { self.replan(net); }
    }

    fn plan_check(&self, ui: &mut Ui) {
        if self.plan.is_null() { return; }
        kit::card(ui, |ui| {
            let problems = kit::strs(&self.plan, "problems");
            if problems.is_empty() {
                let steps: Vec<String> = kit::arr(&self.plan, "steps").iter().map(|s| kit::s(s, "label").to_string()).collect();
                ui.horizontal_wrapped(|ui| { badge(ui, Status::Ok, "Ready"); ui.label(format!("{} steps: {}.", steps.len(), steps.join(", "))); });
            } else {
                badge(ui, Status::Warn, "Before it can start");
                for p in problems { kit::error(ui, &p); }
            }
            for n in kit::strs(&self.plan, "notes") { kit::muted(ui, &n); }
        });
    }

    fn estimate(&self, ui: &mut Ui) {
        let (h, rr) = (&self.est["here"], &self.est["rented"]);
        if !h.is_object() && !rr.is_object() { return; }
        widgets::heading(ui, "What it takes");
        kit::muted(ui, "Before anything runs. Every number here is a rough estimate.");
        let has_h = h.is_object(); let has_r = rr.is_object();
        let range = |v: &Value, k: &str| { let a = kit::arr(v, k); format!("{} to {}", a.first().map(kit::num_text).unwrap_or_default(), a.get(1).map(kit::num_text).unwrap_or_default()) };
        egui::Grid::new("build-est").num_columns(if has_r { 3 } else { 2 }).striped(true).show(ui, |ui| {
            ui.label(""); ui.label(widgets::strong("This computer", SMALL)); if has_r { ui.label(widgets::strong("Rented GPU (healing fine-tune)", SMALL)); } ui.end_row();
            let row = |ui: &mut Ui, l: &str, a: String, b: String| { kit::muted(ui, l); ui.label(a); if has_r { ui.label(b); } ui.end_row(); };
            row(ui, "Steps", if has_h { format!("{} steps", kit::arr(h, "steps").len()) } else { "-".into() }, kit::arr(rr, "parts").iter().map(|p| kit::s(p, "what").to_string()).collect::<Vec<_>>().join(", "));
            row(ui, "Time", if has_h { format!("{} minutes", range(h, "minutes")) } else { "-".into() }, if has_r { format!("{} hours", range(rr, "hours")) } else { String::new() });
            row(ui, "Hardware", "This computer".into(), kit::s(rr, "card").to_string());
            row(ui, "Cost", "Free".into(), if has_r { let d = kit::arr(rr, "dollars"); format!("${} to ${}", d.first().map(kit::num_text).unwrap_or_default(), d.get(1).map(kit::num_text).unwrap_or_default()) } else { String::new() });
            if has_r { row(ui, "Spending cap", "-".into(), "Set in the Forge plan. It starts at $0, and nothing is rented until you set one.".into()); }
            row(ui, "Disk space", if has_h { format!("{} GB free", kit::num_text(&h["spaceGB"])) } else { "-".into() }, if has_r { format!("Storage at the provider, about ${} a month while kept", kit::num_text(&rr["drive"])) } else { String::new() });
        });
        for w in kit::strs(&self.est, "words") { kit::muted(ui, &w); }
        if has_r && self.applied.get("forge").map(|f| !f.is_null()).unwrap_or(false) {
            kit::fold(ui, "build-est-forge", "Forge plan for the healing fine-tune", |ui| kit::mono(ui, &serde_json::to_string_pretty(&self.applied["forge"]).unwrap_or_default()));
        }
        if has_h {
            kit::fold(ui, "build-est-steps", "Each step on this computer", |ui| {
                for s in kit::arr(h, "steps") { let m = kit::n(s, "minutes"); ui.label(format!("{}: about {}", kit::s(s, "label"), if m < 1.0 { "a minute".into() } else { format!("{} minutes", m.round()) })); }
            });
        }
    }

    fn unload_ask(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.ask_unload.is_empty() { return; }
        kit::card(ui, |ui| {
            ui.horizontal(|ui| { badge(ui, Status::Warn, "GPU in use"); ui.label(widgets::strong("The chat model is loaded", BODY)); });
            ui.label(format!("{} is loaded. The Lab needs the GPU, so it is unloaded first; it loads again the next time you chat (which slows the Lab down while it runs).", self.ask_unload.join(", ")));
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, "Unload and start", net.busy("start")) { self.start(net, true); }
                if kit::act(ui, Kind::Ghost, "Not now", false) { self.not_now(); }
            });
        });
    }

    fn actions(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let st = recipe::steps_of(&self.job);
        let i = st.iter().position(|(s, _)| *s == self.step).unwrap_or(0);
        let busy = running(lab);
        ui.horizontal(|ui| {
            if i > 0 && kit::act(ui, Kind::Ghost, "Back", false) { self.back(); }
            if i + 1 < st.len() {
                if kit::act(ui, Kind::Primary, "Next", self.r.from.is_empty()) { self.next(); }
            } else {
                let ready = self.plan.is_object() && kit::strs(&self.plan, "problems").is_empty() && !busy && !(self.rented && self.has("cut"));
                if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Start" }, !ready || net.busy("start")) { self.start(net, false); }
            }
            if kit::act(ui, Kind::Secondary, if self.show_recipe { "Hide the recipe" } else { "Show the recipe" }, false) { self.show_recipe = !self.show_recipe; self.copied = false; }
            if kit::act(ui, Kind::Secondary, "Save as recipe", self.r.name.trim().is_empty() || net.busy("save-recipe")) { self.save_recipe(net); }
        });
        if self.show_recipe {
            kit::card(ui, |ui| {
                let text = kit::s(&self.plan, "text");
                kit::mono(ui, if text.is_empty() { if self.r.from.is_empty() { "Choose a base model first." } else { "The brain sends the commands only to this computer." } } else { text });
                if !text.is_empty() && kit::act(ui, Kind::Ghost, if self.copied { "Copied" } else { "Copy" }, false) { ui.ctx().copy_text(text.to_string()); self.copied = true; }
            });
        }
    }

    fn runs(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let runs: Vec<Value> = kit::arr(lab, "runs").iter().filter(|x| matches!(kit::s(x, "kind"), "make" | "" | "heal" | "wicktrim" | "wordtable")).cloned().collect();
        let busy_lab = running(lab);
        if runs.is_empty() { return; }
        widgets::heading(ui, "Build jobs");
        let hw = kit::s(lab, "hardware").to_string();
        let mut save_now = None;
        for x in &runs {
            let id = kit::s(x, "id").to_string();
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(kit::s(x, "name"), BODY));
                    kit::state_badge(ui, kit::s(x, "state"));
                    let from = kit::s(x, "from"); if !from.is_empty() { kit::muted(ui, &format!("from {}", from)); }
                    if kit::s(x, "state") == "done" && kit::n(x, "sizeGB") > 0.0 { kit::muted(ui, &format!("{} GB", kit::num_text(&x["sizeGB"]))); }
                    if kit::s(x, "state") == "running" && kit::act(ui, Kind::Danger, "Stop", net.busy("stop")) { self.stop(net); }
                });
                if kit::s(x, "state") == "running" {
                    let p = kit::n(x, "progress");
                    kit::muted(ui, &format!("{}{}", kit::s(x, "stepLabel"), if p > 0.0 { format!(", {}%", kit::num_text(&x["progress"])) } else { String::new() }));
                    kit::progress(ui, p / 100.0);
                }
                if matches!(kit::s(x, "state"), "failed" | "stopped") { kit::error(ui, kit::s(x, "error")); }
                for n in kit::strs(x, "notes") { kit::muted(ui, &n); }
                let rep = &x["report"];
                match kit::s(x, "kind") {
                    "heal" => {
                        spec_form::report(ui, &format!("heal-{}", id), &rep["heal"]);
                        let before = kit::drift_line(&rep["driftBefore"]);
                        if !before.is_empty() { kit::muted(ui, &format!("Before the heal: {}", before)); }
                    }
                    "wordtable" => {
                        if rep["import"].is_object() { spec_form::report(ui, &format!("table-import-{}", id), &rep["import"]); }
                        spec_form::report(ui, &format!("table-{}", id), &rep["table"]);
                        if rep.is_object() { kit::muted(ui, &format!("{}, {} GB", kit::s(rep, "file"), kit::num_text(&rep["sizeGB"]))); }
                    }
                    "wicktrim" => {
                        spec_form::report(ui, &format!("wick-{}", id), &rep["wicktrim"]);
                        if rep.is_object() { kit::muted(ui, &format!("{} WQH files, {} GB against a budget of {} GB, in {}", kit::arr(rep, "files").len(), kit::num_text(&rep["sizeGB"]), kit::num_text(&rep["budgetGB"]), kit::s(rep, "folder"))); }
                    }
                    _ => {}
                }
                if let Some(fd) = rep.get("folded").filter(|v| v.is_object()) {
                    kit::muted(ui, &format!("Merged, not dropped: {} experts were merged into the {} kept per layer. No healing fine-tune yet, so evaluate it beside a plain prune of the same size.", kit::num_text(&fd["experts"]), kit::num_text(&fd["kept"])));
                }
                if let Some(cv) = rep.get("coverage").filter(|v| v.is_object()) {
                    kit::muted(ui, &format!("Coverage pruning: kept {} of {} experts per layer", kit::num_text(&cv["experts"]), kit::num_text(&cv["of"])));
                    egui::Grid::new(("build-cov", id.as_str())).num_columns(3).striped(true).show(ui, |ui| {
                        ui.label(widgets::strong("Skill", SMALL)); ui.label(widgets::strong("Kept, on average", SMALL)); ui.label(widgets::strong("Worst layer", SMALL)); ui.end_row();
                        for k in kit::arr(cv, "skills") { ui.label(kit::s(k, "name")); ui.label(format!("{}%", kit::num_text(&k["average"]))); ui.label(format!("{}% (layer {})", kit::num_text(&k["worst"]), kit::num_text(&k["worstLayer"]))); ui.end_row(); }
                    });
                }
                let drift = kit::drift_line(&rep["drift"]);
                if !drift.is_empty() { ui.label(drift); }
                if let Some(t) = rep.get("tried").filter(|v| v.is_object()) {
                    kit::muted(ui, &format!("Runtime expert masking on Brain Engine: {} with only the kept experts, {} with all of them.", kit::num_text(&t["masked"]), kit::num_text(&t["full"])));
                }
                if rep.get("made").map(|m| m.is_object()).unwrap_or(false) {
                    let t = made_table(x);
                    egui::Grid::new(("build-made", id.as_str())).num_columns(t.head.len()).striped(true).show(ui, |ui| {
                        for h in &t.head { ui.label(widgets::strong(h, SMALL)); } ui.end_row();
                        for row in &t.rows { for (i, c) in row.iter().enumerate() { if i == 0 { kit::muted(ui, &kit::num_text(c)); } else { ui.label(kit::num_text(c)); } } ui.end_row(); }
                    });
                    ui.horizontal(|ui| {
                        if kit::b(x, "used") { kit::muted(ui, "Available in Models."); }
                        else if kit::act(ui, Kind::Primary, "Use this model", net.busy("use")) { self.use_run(net, &id); }
                        if matches!(kit::s(x, "kind"), "make" | "") && kit::act(ui, Kind::Secondary, if self.heal.run == id { "Close heal" } else { "Heal this model" }, false) { self.heal.toggle(net, &id); }
                    });
                    if self.heal.run == id { self.heal.show(ui, net, lab, busy_lab); }
                    let p = self.saves.entry(id.clone()).or_default();
                    if save::show(ui, &format!("build-save-{}", id), p, &hw, net.busy(&format!("save:{}", id))) { save_now = Some((id.clone(), t)); }
                }
            });
        }
        if let Some((k, t)) = save_now { self.save_result(net, &k, t); }
        if !self.note.is_empty() { kit::muted(ui, &self.note); }
    }

    fn compare(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.measures.len() < 2 { return; }
        widgets::heading(ui, "Compare");
        kit::muted(ui, "Choose two or more evaluated models to put side by side. The difference column is the second minus the first.");
        let ms = self.measures.clone();
        let mut flip = None;
        for m in &ms {
            let id = kit::s(m, "id").to_string();
            let mut on = self.picked.contains(&id);
            let place = if kit::s(m, "where") == "home" { "evaluated here".to_string() } else { kit::s(m, "where").to_string() };
            let detail: Vec<String> = [if kit::s(m, "parentOf").is_empty() { "made in the Lab".to_string() } else { "the parent of a Lab job".into() }, place, kit::s(m, "when").to_string()].into_iter().filter(|x| !x.is_empty()).collect();
            ui.horizontal(|ui| { if ui.checkbox(&mut on, kit::s(m, "name")).changed() { flip = Some((id.clone(), on)); } kit::muted(ui, &detail.join(", ")); });
        }
        if let Some((id, on)) = flip { self.toggle_measure(net, &id, on); }
        if self.table.is_object() {
            let names = kit::strs(&self.table, "names");
            let two = names.len() == 2;
            egui::Grid::new("build-compare").num_columns(names.len() + 1 + two as usize).striped(true).show(ui, |ui| {
                ui.label(widgets::strong("Field", SMALL)); for n in &names { ui.label(widgets::strong(n, SMALL)); } if two { ui.label(widgets::strong("Difference", SMALL)); } ui.end_row();
                for row in kit::arr(&self.table, "rows") {
                    kit::muted(ui, kit::s(row, "label"));
                    for v in kit::arr(row, "values") { ui.label(kit::num_text(v)); }
                    if two { ui.label(kit::s(row, "diffText")); }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                let busy = net.busy("compare-save");
                if kit::act(ui, Kind::Secondary, "Save as CSV", busy) { self.save_compare(net, "csv"); }
                if kit::act(ui, Kind::Secondary, "Save as JSON", busy) { self.save_compare(net, "json"); }
            });
            if !self.saved.is_empty() { kit::muted(ui, &format!("Saved {} in the Lab's compare folder.", self.saved)); }
        }
    }
}

/// A finished build's Lab test as a table (for the screen and for Save).
pub fn made_table(x: &Value) -> save::Table {
    let rep = &x["report"];
    let (made, from) = (&rep["made"], &rep["from"]);
    let with_from = from.is_object();
    let name = kit::s(x, "name").to_string();
    let mut head = vec![String::new(), name.clone()];
    if with_from { head.push(kit::s(x, "from").to_string()); }
    let cell = |v: &Value, k: &str| v.get("parts").and_then(|p| p.get(k)).and_then(|p| p.get("score")).cloned().unwrap_or(json!("-"));
    let mut rows: Vec<Vec<Value>> = PARTS.iter().map(|(k, l)| { let mut r = vec![json!(l), cell(made, k)]; if with_from { r.push(cell(from, k)); } r }).collect();
    let mut push = |l: &str, a: Value, b: Value| { let mut r = vec![json!(l), a]; if with_from { r.push(b); } rows.push(r); };
    push("All", made["score"].clone(), from["score"].clone());
    push("Size", json!(format!("{} GB", kit::num_text(&rep["sizeGB"]))), json!(format!("{} GB", kit::num_text(&rep["fromGB"]))));
    let tps = |v: &Value| if kit::n(v, "tps") > 0.0 { v["tps"].clone() } else { json!("-") };
    push("Tokens per second", tps(made), tps(from));
    save::Table { title: format!("Lab test: {}", name), head, rows, note: "Out of 100.".into() }
}

/// How many job cards fit side by side in `width`: one to three, each at least 220 px of text wide.
pub fn job_columns(width: f32, gap: f32, pad: f32) -> usize { (((width + gap) / (220.0 + pad + gap)).floor() as usize).clamp(1, 3) }

impl Tool for Build {
    fn id(&self) -> &'static str { "build" }
    fn title(&self) -> &'static str { "Model builder" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "cube" }

    /// From Expert inspection ("Cut these out": `{ kind: "cut", cut: { brain, file, experts } }`) or Pairwise
    /// evaluation's Run again (`{ kind: "again", recipe, was }`).
    fn receive(&mut self, data: Value, net: &mut Net, lab: &Value) {
        self.view = lab.clone();
        match kit::s(&data, "kind") {
            "cut" => {
                let c = &data["cut"];
                self.set_from(net, kit::s(c, "brain"));
                self.r.smaller = recipe::Smaller { cut: Some(Cut { how: "file".into(), keep: kit::n(c, "experts") as u32, cover: 0.95, strong: vec![], file: kit::s(c, "file").to_string(), fold: false, steps: vec![] }), try_stop: true, ..Default::default() };
                self.job = "cut".into();
                self.step = "smaller".into();
                self.replan(net);
            }
            "again" => {
                let mut r = Recipe::from_json(&data["recipe"]);
                if brain_of(lab, &r.from).is_none() { r.from.clear(); }
                self.r = r;
                self.job = "full".into();
                self.step = "brain".into();
                self.again_was = data["was"].clone();
                self.replan(net);
            }
            _ => {}
        }
    }

    fn load(&mut self, net: &mut Net) {
        net.get("measures", "/api/lab/measures");
        net.get("recipes", "/api/lab/recipes");
        self.replan(net);
    }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        if self.heal.reply(tag, &r, net) || self.wick.reply(tag, &r, net) || self.words.reply(tag, &r, net) { return; }
        if let Some(n) = tag.strip_prefix("plan:") {
            if n.parse::<u64>().ok() != Some(self.plan_seq) { return; }
            self.plan = match r { Ok(v) => v, Err(e) => json!({ "problems": [e], "notes": [], "steps": [] }) };
            return;
        }
        if let Some(n) = tag.strip_prefix("estimate:") {
            if n.parse::<u64>().ok() == Some(self.est_seq) { self.est = r.unwrap_or(Value::Null); }
            return;
        }
        if let Some(k) = tag.strip_prefix("save:") { self.saves.entry(k.to_string()).or_default().reply(r); return; }
        match tag {
            "measures" => { if let Ok(v) = r { self.measures = kit::arr(&v, "measures").to_vec(); let ms = &self.measures; self.picked.retain(|id| ms.iter().any(|m| kit::s(m, "id") == id)); } }
            "recipes" => { if let Ok(v) = r { self.recipes = kit::arr(&v, "recipes").to_vec(); } }
            "apply" => {
                match r {
                    Ok(a) => {
                        if a.get("recipe").map(|x| x.is_object()).unwrap_or(false) { self.r = Recipe::from_json(&a["recipe"]); }
                        self.recipe_id = std::mem::take(&mut self.applying);
                        self.applied = json!({ "notes": a.get("notes").cloned().unwrap_or(json!([])), "size": a.get("size").cloned().unwrap_or(Value::Null), "source": a.get("source").cloned().unwrap_or(Value::Null), "forge": a.get("forge").cloned().unwrap_or(Value::Null) });
                    }
                    Err(e) => { self.applying.clear(); self.applied = json!({ "notes": [e], "size": null }); }
                }
                self.replan(net);
            }
            "start" => {
                match r {
                    Ok(v) if kit::b(&v, "needUnload") => { self.ask_unload = kit::strs(&v, "names"); if self.ask_unload.is_empty() { self.ask_unload.push("A model".into()); } }
                    Ok(_) => { self.ask_unload.clear(); net.reload_lab = true; net.get("measures", "/api/lab/measures"); }
                    Err(e) => self.msg = e,
                }
            }
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            "use" => {
                match r { Ok(u) => self.note = format!("{} is now available. Choose it in Settings or the model menus.", if kit::s(&u, "name").is_empty() { "The model" } else { kit::s(&u, "name") }), Err(e) => self.msg = e }
                net.reload_lab = true;
            }
            "save-recipe" => { match r { Ok(_) => net.reload_lab = true, Err(e) => self.msg = e } }
            "engine" => { match r { Ok(v) => { self.engine = v; net.reload_lab = true; self.replan(net); } Err(e) => self.msg = e } }
            "compare" => { match r { Ok(v) => self.table = v.get("table").cloned().unwrap_or(Value::Null), Err(e) => { self.msg = e; self.table = Value::Null; } } }
            "compare-save" => { match r { Ok(v) => self.saved = kit::s(&v, "file").to_string(), Err(e) => self.msg = e } }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.view != *lab { self.view = lab.clone(); self.engine = Value::Null; }
        if let Some(t) = self.edited {
            if t.elapsed() >= SETTLE { self.replan(net); } else { ui.ctx().request_repaint_after(SETTLE.saturating_sub(t.elapsed())); }
        }
        kit::muted(ui, "Build a new model from one you have: quantize it, prune MoE experts, remove encoders, and evaluate the result.");
        self.engine_row(ui, net, lab);
        if lab.is_null() { kit::muted(ui, "Loading the Lab..."); return; }
        if !self.again_was.is_null() {
            let now = self.r.to_json();
            let ch = crate::tools::judge::recipe_changes(&self.again_was, &now, |id| brain_of(lab, id).map(|b| kit::s(b, "name").to_string()).unwrap_or_else(|| id.to_string()));
            let mut done = false;
            kit::card(ui, |ui| {
                ui.label(widgets::strong(&format!("Copied from {}", kit::s(&self.again_was, "name")), BODY));
                if ch.is_empty() { kit::muted(ui, "Nothing changed yet. Change one setting, then start, so you know what made the difference."); }
                else { ui.label(format!("Changed: {}.", ch.join("; "))); if ch.len() > 1 { kit::muted(ui, "More than one change: the result will not show which one made the difference."); } }
                done = widgets::button(ui, Kind::Ghost, None, "Done comparing").clicked();
            });
            if done { self.again_was = Value::Null; }
        }
        let saved = kit::arr(lab, "recipes");
        if !saved.is_empty() {
            ui.horizontal(|ui| {
                ui.label("Start from a saved recipe");
                let items: Vec<(String, String)> = saved.iter().enumerate().map(|(i, x)| (i.to_string(), kit::s(x, "name").to_string())).collect();
                let mut v = String::new();
                if kit::pick(ui, "build-saved", &mut v, &items, "None") { if let Ok(i) = v.parse() { self.use_saved(net, i); } }
            });
        }
        self.runs(ui, net, lab);
        self.jobs(ui, net);
        if self.job == "wicktrim" {
            let busy_lab = running(lab);
            self.wick.show(ui, net, lab, busy_lab);
        } else if self.job == "wordtable" {
            let busy_lab = running(lab);
            self.words.show(ui, net, lab, busy_lab);
        } else if !self.job.is_empty() {
            if self.has("cut") {
                let open = !self.r.template.is_empty() || !self.recipe_id.is_empty();
                egui::CollapsingHeader::new(RichText::new("Fill the steps for me: start from a goal or a template").size(BODY)).id_salt("build-fill").default_open(open).show(ui, |ui| {
                    self.gallery(ui, net, lab);
                    self.templates(ui, net);
                });
            }
            // The step bar.
            let st = recipe::steps_of(&self.job);
            if !st.iter().any(|(s, _)| *s == self.step) { self.step = st[0].0.to_string(); }
            ui.add_space(SPACE[2]);
            ui.horizontal_wrapped(|ui| {
                for (n, (id, label)) in st.iter().enumerate() {
                    let on = self.step == *id;
                    if ui.add_enabled(n == 0 || !self.r.from.is_empty(), egui::Button::selectable(on, format!("{} {}", n + 1, label))).clicked() { self.set_step(id); }
                }
            });
            kit::card(ui, |ui| match self.step.as_str() {
                "brain" => self.brain_step(ui, net, lab),
                "lessons" => self.lessons_step(ui, net, lab),
                "smaller" => self.smaller_step(ui, net, lab),
                "where" => self.where_step(ui, net),
                _ => self.test_step(ui, net),
            });
            self.plan_check(ui);
            self.estimate(ui);
            self.unload_ask(ui, net);
            self.actions(ui, net, lab);
        }
        kit::error(ui, &self.msg);
        self.compare(ui, net);
    }
}
