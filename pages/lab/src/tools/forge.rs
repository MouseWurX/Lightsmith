//! Forge (Bob's public/lab-forge.js and public/lab-home-ways.js): every method of making a new model as a card with
//! its best practice; the methods that run here for free (model merging, passthrough layer stacking, abliteration);
//! the Forge's past runs and the models it brought home; the New Forge run form that writes a plan (healing fine-tune,
//! SFT, reasoning-trace fine-tuning, the dataset library, preference and reward passes, model surgery); and starting
//! a saved plan on a rented GPU, which always needs a press on its purchase card.
//!
//! The Forge console, Multimodal projectors and the Training protocol were parts of Bob's Forge tab; here each is its
//! own Lab sub-item, linked from the top of this one.
use crate::kit::{self, arr, b, s, strs, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Status};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub mod data;
pub mod form;
pub mod home;
pub mod source;
pub mod ui;

use form::ForgeForm;
use home::Home;

/// The dataset library's add box.
#[derive(Default)]
pub struct Library { pub from: String, pub name: String, pub msg: String, pub open: HashSet<String> }

#[derive(Default)]
pub struct Forge {
    /// `GET /api/lab/forge`.
    pub fv: Value,
    pub msg: String,
    /// The last `/api/lab/forge/plan` answer.
    pub check: Value,
    pub show_plan: bool,
    pub saved: String,
    /// The purchase card (`/api/lab/forge/card`) while it is shown.
    pub buy: Value,
    pub stop_ask: bool,
    pub form: ForgeForm,
    pub lib: Library,
    pub home: Home,
    /// Preference pairs from the Training protocol (`GET /api/lab/protocol`).
    pub pairs: Vec<Value>,
    /// The rental watchdog of the last run (`GET /api/lab/forge/watchdog`); null until read or when there is none.
    pub watch: Value,
    /// Every model family and which ways the Forge can train it (`GET /api/lab/train-families`).
    pub families: Value,
    dirty: Option<Instant>,
    polled: Option<Instant>,
    scroll_form: bool,
}

fn where_words(w: &str) -> &str { match w { "here" => "Here, free", "rented" => "Rented GPU", "both" => "Here, or a rented GPU", o => o } }

impl Forge {
    /// Reads the Forge again (`GET /api/lab/forge`) and the protocol's pairs.
    pub fn reload(&mut self, net: &mut Net) {
        net.get("view", "/api/lab/forge");
        net.get("pairs", "/api/lab/protocol");
        net.get("watchdog", "/api/lab/forge/watchdog");
        net.get("families", "/api/lab/train-families");
    }

    fn touch(&mut self) { self.dirty = Some(Instant::now()); self.saved.clear(); }

    /// Asks the brain to check the form and write the plan (Bob's `recheck`).
    pub fn recheck(&mut self, net: &mut Net) {
        self.dirty = None; self.check = Value::Null; self.saved.clear();
        if !b(&self.fv, "found") { return; }
        net.post("plan", "/api/lab/forge/plan", json!({ "form": self.form.to_json() }));
    }

    /// Saves the plan into the Lab's forge-plans folder.
    pub fn save(&mut self, net: &mut Net) { net.post("save", "/api/lab/forge/save", json!({ "form": self.form.to_json() })); }

    pub fn toggle_plan(&mut self, net: &mut Net) { self.show_plan = !self.show_plan; if self.show_plan && self.check.is_null() { self.recheck(net); } }

    /// Looks a Hugging Face name up for the model to start from (`None`) or a dataset row.
    pub fn look(&mut self, net: &mut Net, lesson: Option<usize>) {
        match lesson {
            None => self.form.brain_source.look(net, "hf:brain", source::What::Model),
            Some(i) => if let Some(x) = self.form.lessons.get_mut(i) { x.look(net, &format!("hf:lesson:{}", i), source::What::Dataset) },
        }
    }

    /// Adds a dataset to the Lab's library (`/api/lab/library/add`).
    pub fn library_add(&mut self, net: &mut Net) {
        self.lib.msg.clear();
        net.post("lib-add", "/api/lab/library/add", json!({ "from": self.lib.from, "name": self.lib.name }));
    }

    /// Turns "Allow the Lab to start Forge runs" on or off.
    pub fn allow(&mut self, net: &mut Net, on: bool) { net.post("allow", "/api/lab/forge/allow", json!({ "on": on })); }

    /// Shows the purchase card of a saved plan. Nothing is rented by this.
    pub fn show_card(&mut self, net: &mut Net, id: &str) { net.post("card", "/api/lab/forge/card", json!({ "id": id })); }

    /// The press on the purchase card: rent the GPU and start, with the caps the card shows.
    pub fn start(&mut self, net: &mut Net) {
        if self.buy.is_null() { return; }
        net.post("start", "/api/lab/forge/start", json!({ "id": self.buy["id"], "hours": self.buy["hours"], "dollars": self.buy["dollars"] }));
    }

    /// After the second confirmation: stop the run and delete its rented GPU.
    pub fn stop(&mut self, net: &mut Net) { self.stop_ask = false; net.post("stop", "/api/lab/forge/stop", json!({})); }

    /// Opens a method's card action: a home method's panel, Build for quantization and pruning, or the form.
    pub fn use_method(&mut self, net: &mut Net, m: &Value) {
        let id = s(m, "id");
        match s(m, "use") {
            "make" => net.open = Some("build"),
            "home" => { let next = if self.home.open == id { String::new() } else { id.to_string() }; self.home.open_way(&next, net); }
            "forge" => self.scroll_form = true,
            _ => {}
        }
    }

    fn methods_ui(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        ui::section(ui, "Methods");
        let methods = arr(&self.fv, "methods").to_vec();
        let make: Vec<&Value> = methods.iter().filter(|m| b(m, "ready") && s(m, "use") == "make").collect();
        if !make.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for m in &make { if ui::link(ui, &ui::proper(s(m, "title"))) { net.open = Some("build"); } }
                kit::muted(ui, "are in Build.");
            });
        }
        for m in methods.iter().filter(|m| !(b(m, "ready") && s(m, "use") == "make")) {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(&ui::proper(s(m, "title")), BODY));
                    badge(ui, if b(m, "ready") { Status::Ok } else { Status::Off }, where_words(s(m, "where")));
                });
                kit::muted(ui, &ui::plain_words(s(m, "title")));
                ui.label(ui::plain_words(s(m, "what")));
                egui::CollapsingHeader::new("Best practice").id_salt(("forge-tips", s(m, "id"))).show(ui, |ui| { for t in strs(m, "tips") { ui.label(ui::plain_words(&t)); } });
                let id = s(m, "id");
                if b(m, "ready") && s(m, "use") == "home" {
                    if ui::secondary(ui, if self.home.open == id { "Close it" } else { "Use this method" }, true) { self.use_method(net, m); }
                } else if s(m, "use") == "forge" {
                    if ui::secondary(ui, "Write a plan for it", true) { self.use_method(net, m); }
                    kit::muted(ui, &ui::plain_words(s(m, "why")));
                } else { kit::muted(ui, &ui::plain_words(s(m, "why"))); }
            });
            if s(m, "use") == "home" && self.home.open == s(m, "id") { self.home.show(ui, net, lab); }
        }
        if !self.home.open.is_empty() && !methods.iter().any(|m| s(m, "id") == self.home.open) { self.home.show(ui, net, lab); }
        if self.home.open.is_empty() { self.home.tick(ui, net); }
        // The home methods' runs, with their reports.
        let runs: Vec<&Value> = arr(lab, "runs").iter().filter(|x| ["mix", "stack", "refusals", "refusals-try"].contains(&s(x, "kind"))).collect();
        if !self.home.open.is_empty() || !runs.is_empty() {
            for r in runs { kit::run_row(ui, r); let line = home::report(r); if !line.is_empty() { kit::muted(ui, &line); } }
        }
        ui.horizontal(|ui| {
            kit::muted(ui, "These methods need a full-size model file.");
            if ui::link(ui, "Bring in a full-size model") { net.open = Some("fullsize"); }
        });
        egui::CollapsingHeader::new("Ideas left out, and why").id_salt("forge-left").show(ui, |ui| {
            for x in arr(&self.fv, "leftOut") {
                ui.label(widgets::strong(&ui::plain_words(&kit::num_text(&x[0])), BODY));
                kit::muted(ui, &ui::plain_words(&kit::num_text(&x[1])));
            }
        });
    }

    fn runs_ui(&mut self, ui: &mut Ui) {
        ui::section(ui, "Forge runs");
        if !b(&self.fv, "found") {
            let looked = strs(&self.fv, "looked");
            ui::para(ui, &format!("The Forge was not found. It lives in the model-lab folder of the source, and installs do not carry it.{}", if looked.is_empty() { String::new() } else { format!(" The Lab looked in {}. Put a copy of model-lab in one of them, or write its place in the brain's config.json as \"forgeDir\".", looked.join(", ")) }));
            return;
        }
        let runs = arr(&self.fv, "runs");
        if runs.is_empty() { kit::muted(ui, "No Forge runs on this computer yet."); }
        for (i, r) in runs.iter().enumerate() {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(s(r, "when"), BODY));
                    match s(r, "state") { "done" => badge(ui, Status::Ok, "Finished"), "stopped" => badge(ui, Status::Off, "Stopped"), _ => badge(ui, Status::Warn, "No end recorded") };
                    let made = strs(r, "made"); if !made.is_empty() { kit::muted(ui, &format!("Made {}", made.join(", "))); }
                });
                egui::CollapsingHeader::new("Last lines of its log").id_salt(("forge-run-log", i)).show(ui, |ui| ui::pre(ui, &format!("forge-run-tail-{}", i), &strs(r, "tail").join("\n"), 240.0));
            });
        }
        let brains = arr(&self.fv, "brains");
        if !brains.is_empty() {
            kit::muted(ui, "Models the Forge brought home. Loss on held-out lessons, lower is better; the teacher's own loss is the floor.");
            egui::Grid::new("forge-brains").striped(true).num_columns(6).show(ui, |ui| {
                for h in ["Model", "Before healing", "After healing", "Teacher (floor)", "Healing pass", "Files"] { ui.label(widgets::strong(h, SMALL)); }
                ui.end_row();
                for m in brains {
                    ui.label(s(m, "name"));
                    for k in ["before", "after", "floor"] { ui.label(kit::num_text(m.get(k).unwrap_or(&Value::Null))); }
                    let (st, pl) = (kit::n(m, "steps"), kit::n(m, "planned"));
                    ui.label(if st > 0.0 && pl > 0.0 { if st >= pl { "full".to_string() } else { format!("{}%", (100.0 * st / pl).round()) } } else { "-".into() });
                    let files = strs(m, "files"); ui.label(if files.is_empty() { "-".into() } else { files.join(", ") });
                    ui.end_row();
                }
            });
        }
    }

    fn start_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        ui::section(ui, "Start a run");
        let mut allowed = b(&self.fv, "allowed");
        widgets::setting_row(ui, "Allow the Lab to start Forge runs", "Each run still needs your press on its purchase card, and costs money by the hour on the rental service.", |ui| {
            if widgets::switch(ui, &mut allowed).changed() { self.allow(net, allowed); }
        });
        if !b(&self.fv, "hasKey") { kit::muted(ui, "The rental service's key is not set. Settings, Rented models says how to add it; it stays in your environment, never in the Lab's files."); }
        let live = self.fv["live"].clone();
        let saved = strs(&self.fv, "saved");
        if saved.is_empty() { kit::muted(ui, "Save a plan above, and it shows here to start."); } else {
            ui::legend(ui, "Your saved plans");
            for id in &saved {
                ui.horizontal(|ui| {
                    ui.label(id);
                    if ui::secondary(ui, "Start on a rented GPU...", b(&self.fv, "allowed") && !b(&live, "running") && !net.busy("card")) { self.show_card(net, id); }
                });
            }
        }
        if !self.buy.is_null() {
            let bu = self.buy.clone();
            kit::card(ui, |ui| {
                ui.label(widgets::strong(&format!("Rent a GPU for {}?", s(&bu, "id")), SUBTITLE));
                // Training the whole model first: what it trains, and on how many rented cards.
                if let Some(t) = bu.get("train").filter(|t| t.is_object()) {
                    let n = kit::n(t, "cards");
                    let way = match s(t, "experts") { "full" => "every weight, every expert", "frozen" => "with the experts left alone", _ => "light (LoRA)" };
                    ui.label(format!("{}: the whole model trained first, {}, up to {} hours{}", s(t, "name"), way, kit::num_text(&t["hours"]),
                        if n > 1.0 { format!(", on {} cards of {} GB on one machine", kit::num_text(&t["cards"]), s(t, "card")) } else { String::new() }));
                }
                for m in arr(&bu, "brains") {
                    ui.label(format!("{}{}: {} experts per layer, up to {} hours of healing", s(m, "name"), if s(m, "nickname").is_empty() { String::new() } else { format!(" ({})", s(m, "nickname")) }, kit::num_text(&m["keep"]), kit::num_text(&m["hours"])));
                }
                let cards = strs(&bu, "cards");
                ui.label(format!("Running files: {}. GPUs it asks for: {}.{}", kit::num_text(&bu["quants"]), if cards.is_empty() { "the Forge's usual list".to_string() } else { cards.join(", ") },
                    if kit::n(&bu, "volume") > 0.0 { format!(" It keeps a {} GB drive on the service between runs, a small monthly charge until it is deleted.", kit::num_text(&bu["volume"])) } else { String::new() }));
                ui.label(widgets::strong(&format!("Caps: {} hours or ${}, whichever comes first.", kit::num_text(&bu["hours"]), kit::num_text(&bu["dollars"])), BODY));
                kit::muted(ui, "The GPU shuts itself down at the cap even if this computer is switched off. The service's bill is the real number.");
                let probs = strs(&bu, "problems");
                for p in &probs { kit::error(ui, p); }
                ui.horizontal(|ui| {
                    if ui::primary(ui, &format!("Rent it and start (up to ${})", kit::num_text(&bu["dollars"])), probs.is_empty() && !net.busy("start")) { self.start(net); }
                    if ui::link(ui, "Not now") { self.buy = Value::Null; }
                });
            });
        }
        if live.is_object() {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (st, word) = if b(&live, "importing") { (Status::Busy, "Bringing in the datasets from Hugging Face") } else if b(&live, "running") { (Status::Busy, "Running") } else { (Status::Off, "Finished or stopped") };
                    badge(ui, st, word);
                    ui.label(widgets::strong(s(&live, "plan"), BODY));
                    kit::muted(ui, &format!("caps {} hours, ${}", kit::num_text(&live["hours"]), kit::num_text(&live["dollars"])));
                });
                ui::pre(ui, "forge-live-tail", &strs(&live, "tail").join("\n"), 220.0);
                kit::error(ui, s(&live, "failed"));
                watchdog_ui(ui, &self.watch, b(&live, "running"));
                ui.horizontal(|ui| {
                    kit::muted(ui, "Every line of it shows live in the Forge console.");
                    if ui::link(ui, "Open the console") { net.open = Some("console"); }
                });
                ui.horizontal(|ui| {
                    if ui::link(ui, "Refresh") { self.reload(net); }
                    if b(&live, "running") && ui::danger(ui, "Stop the run", true) { self.stop_ask = true; }
                });
                if self.stop_ask {
                    match ui::confirm(ui, "Stop the run and delete its rented GPU for good?", "Whatever has already come home stays. Anything still on the GPU is lost.", "Stop and delete it", "Keep it running", true) {
                        Some(true) => self.stop(net),
                        Some(false) => self.stop_ask = false,
                        None => {}
                    }
                }
            });
        }
    }
}

/// The rental watchdog's lines on the run card: what it stops for, the last download rate, and why it stopped a run.
fn watchdog_ui(ui: &mut Ui, w: &Value, running: bool) {
    ui::legend(ui, "Rental watchdog");
    if !w.is_object() {
        kit::muted(ui, if running { "This run's Forge doesn't report a watchdog yet, so a crawling download or a stalled step is not stopped early. The caps still stand." } else { "The last run left no watchdog report." });
        return;
    }
    let stopped = &w["stopped"];
    ui.horizontal(|ui| {
        if stopped.is_object() { badge(ui, Status::Bad, "Stopped the run"); } else { badge(ui, Status::Ok, "Watching"); }
        let since = s(w, "since");
        if !since.is_empty() { kit::muted(ui, &format!("since {}", since)); }
    });
    let floor = kit::num_text(&w["downloadFloorMBs"]);
    let quiet = kit::num_text(&w["quietStopMinutes"]);
    ui.label(format!("Stops the run when a download falls under {} MB/s, or after {} minutes with no real progress.", if floor == "-" || floor.is_empty() { "the floor".to_string() } else { floor }, if quiet == "-" || quiet.is_empty() { "a set number of".to_string() } else { quiet }));
    let rate = &w["lastRate"];
    if rate.is_object() { kit::muted(ui, &format!("Last download: {} ({})", s(rate, "line"), s(rate, "at"))); }
    if stopped.is_object() { kit::error(ui, &format!("{} ({})", s(stopped, "why"), s(stopped, "at"))); }
    for x in strs(w, "warnings") { kit::muted(ui, &x); }
}

/// Which model families the Forge can train, and how, folded. No family is hidden: until the Models project marks
/// one in the Forge, it shows "Not yet trainable".
fn families_ui(ui: &mut Ui, fam: &Value) {
    ui::fold_open(ui, "forge-families", "Which models the Forge can train", false, |ui| families_table(ui, fam));
}

/// The family table itself (`GET /api/lab/train-families`).
pub fn families_table(ui: &mut Ui, fam: &Value) {
    if b(fam, "supportFound") {
        kit::muted(ui, "From the Forge's own list. A family turns trainable when the Models project marks it there.");
    } else {
        kit::muted(ui, "The Forge hasn't said which model families it can train yet, so every family shows as not yet trainable. Plans can still be written and saved.");
    }
    let ways = arr(fam, "ways").to_vec();
    egui::Grid::new("forge-families-grid").striped(true).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
        ui.label(widgets::strong("Family", BODY));
        ui.label(widgets::strong("Kind", BODY));
        for w in &ways { ui.label(widgets::strong(s(w, "name"), BODY)); }
        ui.end_row();
        for f in arr(fam, "families") {
            // The Forge's note on a family shows when the pointer rests on its name.
            let r = ui.add(egui::Label::new(s(f, "name")).wrap_mode(egui::TextWrapMode::Extend));
            if !s(f, "note").is_empty() { r.on_hover_text(s(f, "note")); }
            ui.label(match f.get("moe").and_then(Value::as_bool) { Some(true) => "Mixture of experts", Some(false) => "Dense", None => "" });
            for w in &ways {
                let ready = s(&f["ways"], s(w, "id")) == "ready";
                badge(ui, if ready { Status::Ok } else { Status::Off }, if ready { "Trainable" } else { "Not yet trainable" });
            }
            ui.end_row();
        }
    });
}

impl Tool for Forge {
    fn id(&self) -> &'static str { "forge" }
    fn title(&self) -> &'static str { "Forge" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "flask" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    /// A cut recipe from the Model builder (build/squeeze.rs forge_handoff): its steps become the models, its running
    /// files and its way of judging the experts carry over. The rest of the form stays as the owner left it.
    fn receive(&mut self, data: Value, net: &mut Net, _lab: &Value) {
        if s(&data, "kind") != "recipe" { return; }
        let rungs: Vec<form::Rung> = arr(&data, "rungs").iter().take(4).map(|r| form::Rung { name: s(r, "name").to_string(), how: s(r, "how").to_string(), keep: kit::n(r, "keep"), fold: data["fold"] == true, ..form::Rung::default() }).collect();
        if !rungs.is_empty() { self.form.rungs = rungs; }
        let quants = kit::strs(&data, "quants");
        if !quants.is_empty() { self.form.quants = quants; }
        self.form.score = if s(&data, "score") == "reap" { "reap".into() } else { "counts".into() };
        self.scroll_form = true;
        self.touch();
        let _ = net;
    }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if tag.starts_with("home-") {
            if self.home.reply(tag, r) { self.reload(net); net.reload_lab = true; }
            return;
        }
        if tag == "hf:brain" { self.form.brain_source.looked(r); self.touch(); return; }
        if let Some(i) = tag.strip_prefix("hf:lesson:").and_then(|x| x.parse::<usize>().ok()) {
            if let Some(x) = self.form.lessons.get_mut(i) { x.looked(r); }
            self.touch(); return;
        }
        let r = kit::settle(r);
        match tag {
            "view" => match r {
                Ok(v) => {
                    if self.form.base.is_empty() { if let Some(p) = arr(&v, "plans").first() { self.form.base = s(p, "id").to_string(); } }
                    let first = self.fv.is_null();
                    self.fv = v;
                    if first && self.check.is_null() { self.touch(); }
                }
                Err(e) => self.msg = e,
            },
            "pairs" => if let Ok(v) = r { self.pairs = arr(&v, "pairs").to_vec(); },
            // A brain that doesn't answer this yet (the Forge view still on Node) just shows no watchdog.
            "watchdog" => self.watch = r.map(|v| v["watchdog"].clone()).unwrap_or(Value::Null),
            "families" => if let Ok(v) = r { self.families = v; },
            "plan" => match r { Ok(v) => self.check = v, Err(e) => self.msg = e },
            "save" => match r { Ok(v) => { self.saved = s(&v, "file").to_string(); self.msg.clear(); self.reload(net); } Err(e) => self.msg = e },
            "lib-add" => {
                match r {
                    Ok(v) => {
                        self.lib.msg = format!("Added {}: {} lessons{}.{}", s(&v, "name"), kit::num_text(&v["count"]),
                            if kit::n(&v, "skipped") > 0.0 { format!(" ({} rows left out: no answer, or an earlier turn of a longer chat)", kit::num_text(&v["skipped"])) } else { String::new() },
                            if s(&v, "license").is_empty() { " It came with no licence, so keep anything you make from it private." } else { "" });
                        self.lib.from.clear(); self.lib.name.clear();
                        self.reload(net);
                    }
                    Err(e) => self.lib.msg = e,
                }
            }
            "allow" => match r { Ok(v) => { self.fv["allowed"] = v["allowed"].clone(); if !self.buy.is_null() { let id = s(&self.buy, "id").to_string(); self.show_card(net, &id); } } Err(e) => self.msg = e },
            "card" => match r { Ok(v) => self.buy = v, Err(e) => { self.msg = e; self.buy = Value::Null; } },
            "start" => { match r { Ok(_) => self.buy = Value::Null, Err(e) => self.msg = e } self.reload(net); net.reload_lab = true; }
            "stop" => { if let Err(e) = r { self.msg = e; } self.reload(net); net.reload_lab = true; }
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A home job finishing changes what the Forge and its plans see.
        if s(ev, "type") == "lab-done" && !self.fv.is_null() { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.fv.is_null() {
            if self.msg.is_empty() { kit::muted(ui, "Loading..."); } else { kit::error(ui, &self.msg); }
            return;
        }
        // The plan is rechecked a moment after the last change.
        if let Some(t) = self.dirty {
            let wait = Duration::from_millis(350);
            if t.elapsed() >= wait && !net.busy("plan") { self.recheck(net); } else { ui.ctx().request_repaint_after(wait); }
        }
        // While a rented run is live, read its tail again every few seconds.
        if b(&self.fv["live"], "running") {
            let every = Duration::from_secs(4);
            if self.polled.is_none_or(|t| t.elapsed() >= every) && !net.busy("view") { self.polled = Some(Instant::now()); net.get("view", "/api/lab/forge"); net.get("watchdog", "/api/lab/forge/watchdog"); }
            ui.ctx().request_repaint_after(every);
        }
        kit::title(ui, "Forge", "Every method of making a new model, your Forge runs, and the form that writes the next plan. Saving a plan costs nothing; a run starts only from its purchase card.");
        ui.horizontal_wrapped(|ui| {
            if ui::secondary(ui, "Forge console", true) { net.open = Some("console"); }
            if ui::secondary(ui, "Multimodal projectors", true) { net.open = Some("senses"); }
            if ui::secondary(ui, "Training protocol", true) { net.open = Some("protocol"); }
        });
        self.methods_ui(ui, net, lab);
        if self.families.is_object() { kit::card(ui, |ui| families_ui(ui, &self.families)); }
        kit::card(ui, |ui| self.runs_ui(ui));
        if b(&self.fv, "found") {
            ui.add_space(SPACE[2]);
            self.form_ui(ui, net);
            self.start_ui(ui, net);
        }
        kit::error(ui, &self.msg.clone());
    }
}
