//! Steps and pipelines (Bob's public/lab-steps-page.js): every Lab method as a step grouped by protocol stage, free
//! steps run from their card, saved pipelines with their progress and scores, and the run records with a side-by-side
//! comparison. GET /api/lab/steps, /api/lab/runs, /api/lab/pipelines; POST /api/lab/step/{check,run,stop} and
//! /api/lab/pipeline/{save,go,skip}. Lightsmith adds each run's lineage to the comparison (parent model, lesson sets
//! and their hashes, method, cost, the runs that made its inputs) and the lesson ledger (each set's training/heal split
//! and the lesson filter's counts), both from GET /api/lab/lineage; a brain without that route shows neither. Model
//! provenance (where each starting model came from before the Lab) is drawn from `steps/provenance.rs`.
pub mod provenance;

use crate::kit::{self, Group, Net, Tool};
use crate::tools::overview::parts::table;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, heading, Kind, Status};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn where_word(w: &str) -> &str { match w { "here" => "Local, free", "rented" => "Rented GPU", "both" => "Local or rented", o => o } }
fn go_word(g: &str) -> String { match g { "rent" => "your approval to rent".into(), "upload" => "your typed approval to upload".into(), "bake" => "your approval to bake".into(), "delete" => "your approval to delete".into(), o => o.to_string() } }
pub fn state_word(s: &str) -> &str { match s { "smoke" => "Smoke test", "running" => "Running", "done" => "Done", "failed" => "Failed", "stopped" => "Stopped", "gated" => "Stopped by its smoke test", "waiting" => "Not run", "skipped" => "Skipped", o => o } }
fn state_status(s: &str) -> Status { match s { "running" | "smoke" => Status::Busy, "done" => Status::Ok, "failed" | "gated" => Status::Bad, "waiting" | "not started" => Status::Off, _ => Status::Warn } }
fn short(id: &str) -> String { let t = id.strip_prefix("sha256:").unwrap_or(id); if t.is_empty() { "-".into() } else { t.chars().take(10).collect() } }

/// Seconds since 1970 from an ISO time ("2026-11-14T10:20:30.000Z"), UTC.
pub fn iso_secs(t: &str) -> Option<i64> {
    let num = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13).unwrap_or(0), num(14, 16).unwrap_or(0), num(17, 19).unwrap_or(0));
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400); let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1; let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 + hh * 3600 + mm * 60 + ss)
}
/// "2026-11-14 10:20" from an ISO time.
pub fn when(t: &str) -> String { if t.len() >= 16 { t[..16].replace('T', " ") } else { t.to_string() } }
pub fn minutes(r: &Value) -> Option<i64> { Some(((iso_secs(kit::s(r, "ended"))? - iso_secs(kit::s(r, "started"))?) as f64 / 60.0).round().max(0.0) as i64) }
fn val(v: &Value) -> String { match v { Value::Null => "-".into(), Value::String(s) if s.is_empty() => "-".into(), Value::Object(_) | Value::Array(_) => v.to_string(), o => kit::num_text(o) } }

fn role_word(r: &str) -> &str { match r { "training" => "trains", "healing" => "heals", _ => "" } }

/// A run's method in words: the step, how it ran, and whether it trains or heals ("LoRA (qlora), trains").
pub fn method_text(r: &Value, l: &Value) -> String {
    let m = &l["method"];
    let mut t = if kit::s(m, "name").is_empty() { kit::s(r, "name").to_string() } else { kit::s(m, "name").to_string() };
    if !kit::s(m, "how").is_empty() { t = format!("{t} ({})", kit::s(m, "how")); }
    let role = role_word(kit::s(m, "role"));
    if !role.is_empty() { t = format!("{t}, {role}"); }
    t
}

/// A run's cost in words: dollars and card when rented, "Free (this computer)" for a local step, else "-".
pub fn cost_text(r: &Value, l: &Value) -> String {
    let c = if r["cost"].get("usd").is_some_and(Value::is_number) { &r["cost"] } else { &l["cost"] };
    if let Some(u) = c.get("usd").and_then(Value::as_f64) {
        let card = kit::s(c, "card");
        let hours = c.get("hours").and_then(Value::as_f64).map(|h| format!("{} h", kit::num_text(&json!(h))));
        let extra: Vec<String> = [(!card.is_empty()).then(|| card.to_string()), hours].into_iter().flatten().collect();
        return if extra.is_empty() { format!("${u:.2}") } else { format!("${u:.2} ({})", extra.join(", ")) };
    }
    if kit::b(c, "free") { "Free (this computer)".into() } else { "-".into() }
}

/// The lesson sets a run used: name, short hash, and a note when the set has changed or is gone since.
pub fn lessons_text(l: &Value) -> String {
    let v: Vec<String> = kit::arr(l, "lessons").iter().map(|x| {
        let mut t = format!("{} {}", kit::s(x, "name"), short(kit::s(x, "id")));
        if kit::b(x, "gone") { t.push_str(" (removed since)"); } else if kit::b(x, "changed") { t.push_str(" (changed since)"); }
        if kit::b(x, "neverTrain") { t.push_str(" (never-train)"); }
        t
    }).collect();
    if v.is_empty() { "-".into() } else { v.join(", ") }
}

/// The runs that made a run's inputs, nearest first ("lessons by PII scrub (run-1)").
pub fn made_from_text(l: &Value) -> String {
    let v: Vec<String> = kit::arr(l, "madeFrom").iter().map(|x| format!("{} {} by {} ({})", kit::s(x, "kind"), short(kit::s(x, "id")), kit::s(x, "stepName"), kit::s(x, "run"))).collect();
    if v.is_empty() { "-".into() } else { v.join("; ") }
}

/// Two or more run records side by side: (label, values, differs), as Bob's compareRuns, with each run's lineage
/// (`lineage` is GET /api/lab/lineage's answer, or null when the brain has no such route).
pub fn compare_runs(list: &[&Value], lineage: &Value) -> Vec<(String, Vec<String>, bool)> {
    let lin: Vec<&Value> = list.iter().map(|r| &lineage["runs"][kit::s(r, "id")]).collect();
    let have = lin.iter().any(|l| l.is_object());
    let mut rows: Vec<(String, Vec<String>)> = vec![
        ("Step".into(), list.iter().map(|r| kit::s(r, "name").to_string()).collect()),
        ("State".into(), list.iter().map(|r| state_word(kit::s(r, "state")).to_string()).collect()),
        ("Bob".into(), list.iter().map(|r| val(&r["bob"])).collect()),
        ("Started".into(), list.iter().map(|r| when(kit::s(r, "started"))).collect()),
        ("Minutes".into(), list.iter().map(|r| minutes(r).map(|m| m.to_string()).unwrap_or_else(|| "-".into())).collect()),
        ("Smoke test".into(), list.iter().map(|r| match r.get("smoke").filter(|s| s.is_object()) { None => "none".into(), Some(s) => match s.get("ok").and_then(Value::as_bool) { Some(true) => "passed".into(), Some(false) => "failed".into(), None => "not run".into() } }).collect()),
        ("Cost".into(), list.iter().zip(&lin).map(|(r, l)| cost_text(r, l)).collect()),
        ("Inputs".into(), list.iter().map(|r| kit::arr(r, "inputs").iter().map(|i| format!("{} {}", kit::s(i, "kind"), short(kit::s(i, "id")))).collect::<Vec<_>>().join(", ")).collect()),
        ("Outputs".into(), list.iter().map(|r| kit::arr(r, "outputs").iter().map(|o| format!("{} {}{}", kit::s(o, "kind"), short(kit::s(o, "id")), if kit::b(o, "neverTrain") { " (never-train)" } else { "" })).collect::<Vec<_>>().join(", ")).collect()),
    ];
    if have {
        let lineage_rows: Vec<(String, Vec<String>)> = vec![
            ("Method".into(), list.iter().zip(&lin).map(|(r, l)| method_text(r, l)).collect()),
            ("Parent model".into(), lin.iter().map(|l| { let p = &l["parent"]; if p.is_object() { format!("{}{}", kit::s(p, "name"), if kit::s(p, "id").is_empty() { String::new() } else { format!(" {}", short(kit::s(p, "id"))) }) } else { "-".into() } }).collect()),
            ("Came from".into(), lin.iter().map(|l| provenance::came_from_text(&lineage["models"][kit::s(&l["parent"], "name")])).collect()),
            ("Lesson sets".into(), lin.iter().map(|l| lessons_text(l)).collect()),
            ("Made from".into(), lin.iter().map(|l| made_from_text(l)).collect()),
        ];
        for (i, row) in lineage_rows.into_iter().enumerate() { rows.insert(1 + i, row); }
    }
    for f in ["settings", "scores"] {
        let keys: BTreeSet<String> = list.iter().filter_map(|r| r.get(f).and_then(Value::as_object)).flat_map(|m| m.keys().cloned()).collect();
        for k in keys { rows.push((format!("{}: {}", if f == "settings" { "Setting" } else { "Score" }, k), list.iter().map(|r| val(r.get(f).and_then(|m| m.get(&k)).unwrap_or(&Value::Null))).collect())); }
    }
    rows.into_iter().map(|(l, v)| { let d = v.iter().collect::<BTreeSet<_>>().len() > 1; (l, v, d) }).collect()
}

/// A pipeline being built: name, the picked step ids, and the dataset for the first step that needs one.
#[derive(Default, Clone, Debug)]
pub struct Building { pub name: String, pub ids: BTreeSet<String>, pub set: String }

#[derive(Default)]
pub struct Steps {
    pub sv: Value,
    pub runs: Vec<Value>,
    pub pipes: Value,
    pub msg: String,
    pub pmsg: String,
    /// The step whose run form is open, and its check answer.
    pub open: String,
    pub check: Value,
    /// The dataset picked in the open form.
    pub set: String,
    pub building: Option<Building>,
    pub picked: BTreeSet<String>,
    pub comparing: bool,
    /// GET /api/lab/lineage: each run's lineage and the lesson ledger (null until read, or when the brain has none).
    pub lineage: Value,
    /// The Hugging Face repo typed for each model's look-up, by model name (prefilled from what its file names).
    pub repo_edit: BTreeMap<String, String>,
    pub prov_msg: String,
}

impl Steps {
    pub fn refresh(&mut self, net: &mut Net) {
        net.get("steps", "/api/lab/steps");
        net.get("runs", "/api/lab/runs");
        net.get("pipes", "/api/lab/pipelines");
        net.get("lineage", "/api/lab/lineage");
    }
    fn form(&self) -> Value { json!({ "set": self.set }) }
    /// Opens a step's run form and checks it.
    pub fn open_step(&mut self, net: &mut Net, id: &str) { self.open = id.to_string(); self.check = Value::Null; self.recheck(net); }
    pub fn recheck(&mut self, net: &mut Net) { net.post("check", "/api/lab/step/check", json!({ "id": self.open, "form": self.form() })); }
    pub fn run_step(&mut self, net: &mut Net, id: &str) { self.msg.clear(); net.post("run", "/api/lab/step/run", json!({ "id": id, "form": self.form() })); }
    pub fn stop_step(&mut self, net: &mut Net) { net.post("stop", "/api/lab/step/stop", json!({})); }
    /// A new pipeline from the whole protocol or empty.
    pub fn new_pipeline(&mut self, protocol: bool) {
        let ids = if protocol { kit::arr(&self.pipes["protocol"], "steps").iter().map(|x| kit::s(x, "id").to_string()).collect() } else { BTreeSet::new() };
        let set = kit::arr(&self.sv, "sets").first().map(|x| kit::s(x, "id").to_string()).unwrap_or_default();
        self.building = Some(Building { name: if protocol { "The whole protocol".into() } else { String::new() }, ids, set });
    }
    /// The pipeline body Bob saves: steps in protocol order, the first that needs a dataset gets the picked one and
    /// later ones take what the step before made ("@prev").
    pub fn pipeline_body(&self) -> Value {
        let Some(b) = &self.building else { return Value::Null };
        let mut first = true;
        let steps: Vec<Value> = kit::arr(&self.sv, "steps").iter().filter(|s| b.ids.contains(kit::s(s, "id"))).map(|s| {
            let mut form = json!({});
            if kit::strs(&s["form"], "needs").iter().any(|n| n == "set") { form["set"] = json!(if first { b.set.clone() } else { "@prev".into() }); first = false; }
            json!({ "id": kit::s(s, "id"), "form": form })
        }).collect();
        json!({ "pipeline": { "name": b.name, "steps": steps } })
    }
    pub fn save_pipeline(&mut self, net: &mut Net) { let body = self.pipeline_body(); net.post("psave", "/api/lab/pipeline/save", body); }
    pub fn go_pipeline(&mut self, net: &mut Net, slug: &str) { net.post("pgo", "/api/lab/pipeline/go", json!({ "slug": slug })); }
    pub fn skip_step(&mut self, net: &mut Net, slug: &str, step: i64) { net.post("pskip", "/api/lab/pipeline/skip", json!({ "slug": slug, "step": step })); }

    fn job_running(&self) -> bool { kit::s(&self.sv["job"], "state") == "running" }

    fn step_card(&mut self, ui: &mut Ui, net: &mut Net, s: &Value) {
        let id = kit::s(s, "id").to_string();
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(kit::s(s, "name"), BODY)).on_hover_text(kit::s(s, "plain"));
                badge(ui, Status::Off, where_word(kit::s(s, "where")));
                if kit::b(s, "neverTrain") { badge(ui, Status::Warn, "Never-train").on_hover_text("Its output is for study only. Training steps refuse it."); }
                let go = kit::strs(s, "needsGo");
                if !go.is_empty() { badge(ui, Status::Warn, "Needs your approval").on_hover_text(format!("Needs {}.", go.iter().map(|g| go_word(g)).collect::<Vec<_>>().join(" and "))); }
            });
            kit::muted(ui, kit::s(s, "plain"));
            if !kit::s(s, "script").is_empty() { kit::mono(ui, kit::s(s, "script")); }
            if !kit::b(s, "ready") { kit::muted(ui, kit::s(s, "why")); }
            else if !kit::b(s, "smokeReady") { kit::muted(ui, "Runs locally only, until its smoke test is built."); }
            let can_run = s["form"].is_object() && kit::b(s, "ready") && kit::s(s, "where") == "here";
            if can_run && self.open != id && kit::act(ui, Kind::Secondary, "Run", self.job_running()) { self.open_step(net, &id); }
            if self.open == id { self.run_form(ui, net, s); }
        });
    }

    fn run_form(&mut self, ui: &mut Ui, net: &mut Net, s: &Value) {
        let id = kit::s(s, "id").to_string();
        if kit::strs(&s["form"], "needs").iter().any(|n| n == "set") {
            let sets: Vec<(String, String)> = kit::arr(&self.sv, "sets").iter().map(|x| (kit::s(x, "id").to_string(), format!("{}, {} examples", kit::s(x, "name"), kit::num_text(&x["count"])))).collect();
            ui.horizontal(|ui| {
                ui.label("Dataset");
                if kit::pick(ui, &format!("step-set-{}", id), &mut self.set, &sets, if sets.is_empty() { "(no datasets yet)" } else { "(pick)" }) { self.recheck(net); }
            });
        }
        if !self.check.is_null() {
            if kit::strs(&self.check, "problems").is_empty() { badge(ui, Status::Ok, "Ready"); }
            kit::problems_notes(ui, &self.check);
        }
        let blocked = net.busy("run") || net.busy("check") || self.job_running() || self.check.is_null() || !kit::strs(&self.check, "problems").is_empty();
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Primary, "Run it", blocked) { self.run_step(net, &id); }
            if button(ui, Kind::Ghost, None, "Close").clicked() { self.open.clear(); self.check = Value::Null; }
        });
    }

    fn pipelines(&mut self, ui: &mut Ui, net: &mut Net) {
        heading(ui, "Pipelines");
        kit::muted(ui, "A saved list of steps. Local steps run one after another; a rented step waits for you to start its GPU from the Forge, with your spending caps. Stopped part way, it resumes at the first step not done.");
        let list = kit::arr(&self.pipes, "pipelines").to_vec();
        if list.is_empty() { kit::muted(ui, "No pipelines yet."); }
        for p in &list {
            let slug = kit::s(p, "slug").to_string();
            let pr = &p["progress"];
            let psteps = kit::arr(pr, "steps");
            let next_i = pr.get("next").and_then(Value::as_i64).unwrap_or(-1);
            let next = if next_i >= 0 { psteps.get(next_i as usize) } else { None };
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(kit::s(p, "name"), BODY));
                    badge(ui, state_status(kit::s(pr, "state")), kit::s(pr, "state"));
                    kit::muted(ui, &format!("{} steps, cost so far ${:.2}", kit::arr(p, "steps").len(), kit::n(pr, "cost")));
                });
                for (k, x) in psteps.iter().enumerate() {
                    let cur = x.get("i").and_then(Value::as_i64) == Some(next_i);
                    ui.horizontal_wrapped(|ui| {
                        let line = format!("{}. {}", k + 1, kit::s(x, "name"));
                        if cur { ui.label(widgets::strong(&line, SMALL)); } else { ui.label(line); }
                        kit::muted(ui, &format!("{}, {}", if kit::s(x, "on") == "rented" { "rented GPU" } else { "local" }, state_word(kit::s(x, "state"))));
                    });
                }
                let blocks: Vec<&Value> = kit::arr(p, "blocks").iter().filter(|b| kit::s(b, "on") == "rented").collect();
                if !blocks.is_empty() {
                    kit::muted(ui, "Rented steps in a row share one GPU, so it starts once:");
                    for b in blocks {
                        let st: Vec<String> = kit::arr(b, "steps").iter().map(|i| (i.as_i64().unwrap_or(0) + 1).to_string()).collect();
                        kit::muted(ui, &format!("GPU block: step{} {}", if st.len() > 1 { "s" } else { "" }, st.join(", ")));
                        if !b["draft"].is_null() { kit::mono(ui, &b["draft"].to_string()); }
                    }
                }
                // Scores after each step (Bob draws a line chart beside this table).
                let chart = kit::arr(p, "chart");
                if chart.is_empty() { kit::muted(ui, "No scores yet. Steps that score something add a column here."); } else {
                    let mut head = vec!["Step".to_string()]; head.extend(chart.iter().map(|l| kit::s(l, "score").to_string()));
                    let used: Vec<&Value> = psteps.iter().filter(|st| chart.iter().any(|l| kit::arr(l, "points").iter().any(|pt| pt["i"] == st["i"]))).collect();
                    let rows: Vec<Vec<String>> = used.iter().map(|st| {
                        let mut r = vec![format!("{}. {}", st["i"].as_i64().unwrap_or(0) + 1, kit::s(st, "name"))];
                        r.extend(chart.iter().map(|l| kit::arr(l, "points").iter().find(|pt| pt["i"] == st["i"]).map(|pt| val(&pt["v"])).unwrap_or_else(|| "-".into())));
                        r
                    }).collect();
                    let hr: Vec<&str> = head.iter().map(String::as_str).collect();
                    table(ui, &format!("chart-{}", slug), &hr, &rows);
                }
                ui.horizontal_wrapped(|ui| match next {
                    Some(nx) => {
                        let label = format!("{}: {}", if kit::s(pr, "state") == "not started" { "Start" } else { "Continue" }, kit::s(nx, "name"));
                        if kit::act(ui, Kind::Primary, &label, kit::b(pr, "running") || self.job_running() || net.busy("pgo")) { self.go_pipeline(net, &slug); }
                        if kit::act(ui, Kind::Ghost, &format!("Skip {}", kit::s(nx, "name")), net.busy("pskip")) { self.skip_step(net, &slug, nx["i"].as_i64().unwrap_or(next_i)); }
                    }
                    None => kit::muted(ui, "Every step is done."),
                });
            });
            ui.add_space(SPACE[1]);
        }
        self.builder(ui, net);
        if !self.pmsg.is_empty() { kit::muted(ui, &self.pmsg); }
    }

    fn builder(&mut self, ui: &mut Ui, net: &mut Net) {
        let steps: Vec<Value> = kit::arr(&self.sv, "steps").iter().filter(|s| kit::b(s, "ready")).cloned().collect();
        let sets: Vec<(String, String)> = kit::arr(&self.sv, "sets").iter().map(|x| (kit::s(x, "id").to_string(), format!("{}, {} examples", kit::s(x, "name"), kit::num_text(&x["count"])))).collect();
        let needs_set = |b: &Building| kit::arr(&self.sv, "steps").iter().any(|s| b.ids.contains(kit::s(s, "id")) && kit::strs(&s["form"], "needs").iter().any(|n| n == "set"));
        let mut save = false; let mut close = false;
        match &mut self.building {
            None => {
                ui.horizontal(|ui| {
                    if button(ui, Kind::Secondary, None, "New pipeline from the whole protocol").clicked() { self.new_pipeline(true); }
                    if button(ui, Kind::Ghost, None, "New empty pipeline").clicked() { self.new_pipeline(false); }
                });
            }
            Some(b) => {
                let ns = needs_set(b);
                kit::card(ui, |ui| {
                    ui.horizontal(|ui| { ui.label("Name"); ui.add(egui::TextEdit::singleline(&mut b.name).char_limit(60)); });
                    kit::muted(ui, "Steps, in the protocol's order");
                    for s in &steps {
                        let id = kit::s(s, "id").to_string();
                        let mut on = b.ids.contains(&id);
                        if ui.checkbox(&mut on, kit::s(s, "name")).on_hover_text(kit::s(s, "plain")).changed() { if on { b.ids.insert(id); } else { b.ids.remove(&id); } }
                    }
                    if ns {
                        ui.horizontal(|ui| { ui.label("Dataset for the first step that needs one"); kit::pick(ui, "pipe-set", &mut b.set, &sets, "(no datasets yet)"); });
                        kit::muted(ui, "Later steps take what the step before them made.");
                    }
                    ui.horizontal(|ui| {
                        save = kit::act(ui, Kind::Primary, "Save", b.name.trim().is_empty() || b.ids.is_empty() || net.busy("psave"));
                        close = button(ui, Kind::Ghost, None, "Close").clicked();
                    });
                });
            }
        }
        if save { self.save_pipeline(net); }
        if close { self.building = None; }
    }

    fn records(&mut self, ui: &mut Ui) {
        heading(ui, "Runs");
        if self.runs.is_empty() { kit::muted(ui, "No runs yet. Each step you run leaves a record here: what went in, what came out, and how it went."); return; }
        kit::muted(ui, "Newest first. Tick two or more to compare.");
        egui::Grid::new("step-runs").striped(true).num_columns(7).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["", "Step", "State", "Started", "Minutes", "Cost", "Made"] { ui.label(widgets::strong(h, SMALL)); }
            ui.end_row();
            for r in self.runs.iter().take(30) {
                let id = kit::s(r, "id").to_string();
                let mut on = self.picked.contains(&id);
                if ui.checkbox(&mut on, "").on_hover_text("Compare").changed() { if on { self.picked.insert(id); } else { self.picked.remove(&id); } }
                ui.label(kit::s(r, "name"));
                let st = ui.label(state_word(kit::s(r, "state")));
                if !kit::s(r, "message").is_empty() { st.on_hover_text(kit::s(r, "message")); }
                ui.label(when(kit::s(r, "started")));
                ui.label(minutes(r).map(|m| m.to_string()).unwrap_or_else(|| "-".into()));
                ui.label(r["cost"].get("usd").and_then(Value::as_f64).map(|u| format!("${:.2}", u)).unwrap_or_else(|| "-".into()));
                let outs = kit::arr(r, "outputs");
                ui.label(if outs.is_empty() { "-".into() } else { outs.iter().map(|o| format!("{}{}", kit::s(o, "kind"), if kit::b(o, "neverTrain") { " (never-train)" } else { "" })).collect::<Vec<_>>().join(", ") });
                ui.end_row();
            }
        });
        let sel: Vec<&Value> = self.runs.iter().filter(|r| self.picked.contains(kit::s(r, "id"))).collect();
        let label = if sel.is_empty() { "Compare".to_string() } else { format!("Compare ({})", sel.len()) };
        if ui.add_enabled_ui(sel.len() >= 2, |ui| button(ui, Kind::Secondary, None, &label).clicked()).inner { self.comparing = !self.comparing; }
        if self.comparing && sel.len() >= 2 {
            let rows = compare_runs(&sel, &self.lineage);
            egui::Grid::new("step-compare").striped(true).num_columns(sel.len() + 1).spacing([12.0, 4.0]).show(ui, |ui| {
                ui.label(widgets::strong("What", SMALL));
                for r in &sel { ui.label(widgets::strong(&format!("{}\n{}", kit::s(r, "name"), when(kit::s(r, "started"))), SMALL)); }
                ui.end_row();
                for (label, vals, differs) in rows {
                    if differs { ui.horizontal(|ui| { ui.label(widgets::strong(&label, SMALL)); badge(ui, Status::Warn, "Differs"); }); } else { ui.label(label); }
                    for v in vals { ui.label(v); }
                    ui.end_row();
                }
            });
        }
    }
}

impl Steps {
    /// The lesson ledger: each set's hash, its training/heal split, the lesson filter's counts and its use in runs.
    fn ledger(&self, ui: &mut Ui) {
        let sets = kit::arr(&self.lineage, "sets");
        if !self.lineage.is_object() { return; }
        heading(ui, "Lesson ledger");
        if sets.is_empty() { kit::muted(ui, "No lesson sets yet."); return; }
        kit::muted(ui, kit::s(&self.lineage, "splitRule"));
        egui::Grid::new("lesson-ledger").striped(true).num_columns(9).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Set", "Lessons", "Hash", "Training", "Healing", "Passed", "Failed", "Used in runs", ""] { ui.label(widgets::strong(h, SMALL)); }
            ui.end_row();
            for s in sets { for cell in ledger_row(s) { ui.label(cell); } if kit::b(s, "neverTrain") { badge(ui, Status::Bad, "Never train"); } else { ui.label(""); } ui.end_row(); }
        });
    }
}

impl Steps {
    /// Model provenance: for each model the runs started from, what its own file says, the safety check, the Hugging
    /// Face ancestry once looked up, and the Lab runs that used it.
    fn provenance(&mut self, ui: &mut Ui, net: &mut Net) {
        let Some(models) = self.lineage.get("models").and_then(Value::as_object).cloned() else { return };
        heading(ui, "Model provenance");
        kit::muted(ui, "Where each model your runs started from came from before the Lab: read from the model's own file, and from Hugging Face's public model cards when you look it up. The look-up sends only the repo name. Links nobody recorded show as Unknown.");
        kit::error(ui, &self.prov_msg);
        if models.is_empty() { kit::muted(ui, "No run has started from a model yet."); return; }
        let mut look = None;
        for (name, m) in &models {
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(name, BODY));
                    let kind = match kit::s(m, "kind") { "gguf" => "GGUF file", "folder" => "Model folder", _ => "" };
                    if !kind.is_empty() { badge(ui, Status::Off, kind); }
                    if let Some((_, bad)) = provenance::safety_line(m) { if bad { badge(ui, Status::Bad, "Safety check failed"); } else { badge(ui, Status::Ok, "Safety check passed"); } }
                });
                egui::Grid::new(format!("prov-{name}")).num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (label, value) in provenance::file_rows(m) { ui.label(widgets::strong(&label, SMALL)); ui.label(value); ui.end_row(); }
                    if let Some((line, _)) = provenance::safety_line(m) { ui.label(widgets::strong("Safety", SMALL)); ui.label(line); ui.end_row(); }
                    ui.label(widgets::strong("Lab runs", SMALL)); ui.label(provenance::used_by_text(m)); ui.end_row();
                });
                let hub = provenance::hub_lines(m);
                if hub.is_empty() {
                    kit::muted(ui, "Ancestry on Hugging Face: not looked up yet.");
                } else {
                    kit::muted(ui, &format!("Ancestry on Hugging Face, nearest first (looked up {}):", when(kit::s(&m["hub"], "at"))));
                    for (line, bad) in hub { ui.horizontal_wrapped(|ui| { if bad { badge(ui, Status::Bad, "Blocked uploader"); } ui.label(line); }); }
                }
                let repo = self.repo_edit.entry(name.clone()).or_insert_with(|| { let h = kit::s(&m["hub"], "repo"); if h.is_empty() { kit::s(m, "repoGuess").to_string() } else { h.to_string() } });
                ui.horizontal(|ui| {
                    ui.label("Hugging Face repo");
                    ui.add(egui::TextEdit::singleline(repo).hint_text("owner/name").char_limit(200));
                    if kit::act(ui, Kind::Secondary, "Look up on Hugging Face", net.busy("lookup")) { look = Some((name.clone(), repo.clone())); }
                });
            });
        }
        if let Some((name, repo)) = look { self.look_up(net, &name, &repo); }
    }
    /// Reads a model's ancestry from Hugging Face's public cards, from `repo` (empty: the repo its file names).
    pub fn look_up(&mut self, net: &mut Net, model: &str, repo: &str) {
        self.prov_msg.clear();
        net.post("lookup", "/api/lab/provenance/lookup", json!({ "model": model, "repo": repo.trim() }));
    }
}

/// One ledger row's cells, before its never-train mark: set, lessons, hash, training, healing, passed, failed, used.
pub fn ledger_row(s: &Value) -> Vec<String> {
    let n = |v: &Value| if v.is_number() { kit::num_text(v) } else { "-".into() };
    let (passed, failed) = if kit::b(s, "scored") {
        let un = &s["unscored"];
        (n(&s["passed"]), if un.as_f64().is_some_and(|u| u > 0.0) { format!("{} ({} not scored yet)", n(&s["failed"]), n(un)) } else { n(&s["failed"]) })
    } else { ("Not scored yet".into(), "-".into()) };
    let r = &s["runs"];
    let used = format!("{} training, {} healing, {} other", n(&r["training"]), n(&r["healing"]), n(&r["other"]));
    vec![kit::s(s, "name").to_string(), n(&s["count"]), short(kit::s(s, "hash")), n(&s["split"]["training"]), n(&s["split"]["healing"]), passed, failed, used]
}

impl Tool for Steps {
    fn id(&self) -> &'static str { "steps" }
    fn title(&self) -> &'static str { "Steps and pipelines" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "routines" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match tag {
            "steps" => match kit::settle(r) { Ok(v) => { self.sv = v; } Err(e) => self.msg = e },
            "runs" => match kit::settle(r) { Ok(v) => self.runs = kit::arr(&v, "runs").to_vec(), Err(e) => self.msg = e },
            // Lineage is Lightsmith's own: a brain without it (an older one) leaves the page as it was, with no error.
            "lineage" => self.lineage = kit::settle(r).unwrap_or(Value::Null),
            "lookup" => { if let Err(e) = kit::settle(r) { self.prov_msg = e; } else { self.prov_msg.clear(); } net.get("lineage", "/api/lab/lineage"); }
            "pipes" => match kit::settle(r) { Ok(v) => self.pipes = v, Err(e) => self.msg = e },
            "check" => match kit::settle(r) { Ok(v) => self.check = v, Err(e) => self.msg = e },
            "run" => { match kit::settle(r) { Ok(_) => { self.open.clear(); self.check = Value::Null; } Err(e) => self.msg = e } self.refresh(net); net.reload_lab = true; }
            "stop" => { if let Err(e) = kit::settle(r) { self.msg = e; } self.refresh(net); net.reload_lab = true; }
            "psave" => {
                match kit::settle(r) {
                    Ok(v) => { let p = kit::strs(&v, "problems"); if p.is_empty() { self.pmsg = "Saved.".into(); self.building = None; } else { self.pmsg = p.join(" "); } }
                    Err(e) => self.pmsg = e,
                }
                self.refresh(net);
            }
            "pgo" => { match kit::settle(r) { Ok(v) => self.pmsg = kit::s(&v, "message").to_string(), Err(e) => self.pmsg = e } self.refresh(net); net.reload_lab = true; }
            "pskip" => { match kit::settle(r) { Ok(_) => self.pmsg = "Skipped. It shows as skipped, not done.".into(), Err(e) => self.pmsg = e } self.refresh(net); }
            _ => {}
        }
    }
    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A step job reports its state as it goes; read the step view and the records again.
        if kit::s(ev, "type") == "lab-step" && !self.sv.is_null() && !net.busy("steps") { net.get("steps", "/api/lab/steps"); net.get("runs", "/api/lab/runs"); net.get("pipes", "/api/lab/pipelines"); net.get("lineage", "/api/lab/lineage"); }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::title(ui, "Steps and pipelines", "Every method the Lab has, in the order a full run uses them. Each one also works on its own. Rented steps run a smoke test first and stop the GPU if it fails.");
        kit::error(ui, &self.msg);
        if self.sv.is_null() { kit::muted(ui, if net.busy("steps") { "Loading..." } else { "" }); return; }
        let job = self.sv["job"].clone();
        if job.is_object() {
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    badge(ui, state_status(kit::s(&job, "state")), state_word(kit::s(&job, "state")));
                    ui.label(widgets::strong(kit::s(&job, "name"), BODY));
                    if !kit::s(&job, "message").is_empty() { kit::muted(ui, kit::s(&job, "message")); }
                });
                if kit::s(&job, "state") == "running" && kit::act(ui, Kind::Secondary, "Stop it", net.busy("stop")) { self.stop_step(net); }
            });
        }
        let stages: Vec<(String, String)> = kit::arr(&self.sv, "stages").iter().map(|x| match x { Value::Array(a) => (a.first().map(kit::num_text).unwrap_or_default(), a.get(1).map(kit::num_text).unwrap_or_default()), o => (kit::s(o, "id").to_string(), kit::s(o, "label").to_string()) }).collect();
        let all = kit::arr(&self.sv, "steps").to_vec();
        for (sid, label) in stages {
            let list: Vec<&Value> = all.iter().filter(|s| kit::s(s, "stage") == sid).collect();
            if list.is_empty() { continue; }
            heading(ui, &label);
            for s in list { self.step_card(ui, net, s); ui.add_space(SPACE[0]); }
        }
        self.pipelines(ui, net);
        self.records(ui);
        self.ledger(ui);
        self.provenance(ui, net);
        if kit::act(ui, Kind::Ghost, "Refresh", net.any_busy()) { self.msg.clear(); self.refresh(net); }
    }
}
