//! The parts of a form whose rules come from the Models project (heal, WickTrim): the recipe's state and the
//! settings its spec names (GET /api/lab/specs, or the `spec` of a plan answer). The brain's lab_spec.rs owns the
//! spec; this only draws it.
use crate::kit;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Status};
use serde_json::{json, Map, Value};

/// A line that says whether the recipe is in: "Recipe ready" with its version, or "Waiting for the recipe" and why.
pub fn recipe_state(ui: &mut Ui, spec: &Value) {
    if spec.is_null() { return; }
    ui.horizontal_wrapped(|ui| {
        if kit::b(spec, "ready") {
            badge(ui, Status::Ok, "Recipe ready");
            let v = kit::s(spec, "version");
            if !v.is_empty() { kit::muted(ui, &format!("Version {}", v)); }
            if kit::s(spec, "source") != "built-in" && !kit::s(spec, "source").is_empty() { kit::muted(ui, &format!("From {}", kit::s(spec, "source"))); }
        } else {
            badge(ui, Status::Warn, "Waiting for the recipe");
        }
    });
    if !kit::b(spec, "ready") { kit::muted(ui, kit::s(spec, "waiting")); }
}

/// The spec's settings as fields. `values` holds what the form sends; returns true when one changed.
pub fn settings(ui: &mut Ui, id: &str, spec: &Value, values: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    for s in kit::arr(spec, "settings") {
        let sid = kit::s(s, "id").to_string();
        let cur = values.get(&sid).cloned().unwrap_or_else(|| s["value"].clone());
        let label = if kit::s(s, "label").is_empty() { sid.clone() } else { kit::s(s, "label").to_string() };
        match kit::s(s, "kind") {
            "switch" => {
                let mut on = cur.as_bool().unwrap_or(false);
                if ui.checkbox(&mut on, label.as_str()).changed() { values.insert(sid.clone(), json!(on)); changed = true; }
            }
            "choice" => {
                ui.horizontal(|ui| {
                    ui.label(label.as_str());
                    let items = kit::pairs(kit::arr(s, "choices"));
                    let mut v = cur.as_str().unwrap_or("").to_string();
                    if kit::pick(ui, &format!("{}-{}", id, sid), &mut v, &items, "Choose") { values.insert(sid.clone(), json!(v)); changed = true; }
                });
            }
            "path" => {
                ui.horizontal(|ui| {
                    ui.label(label.as_str());
                    let mut v = cur.as_str().unwrap_or("").to_string();
                    if ui.add(egui::TextEdit::singleline(&mut v).hint_text("Path to the file").desired_width(320.0)).changed() { values.insert(sid.clone(), json!(v)); changed = true; }
                });
            }
            kind => {
                let share = kind == "share";
                let (lo, hi) = (s.get("min").and_then(Value::as_f64).unwrap_or(0.0), s.get("max").and_then(Value::as_f64).unwrap_or(if share { 1.0 } else { 1000.0 }));
                let mut x = cur.as_f64().unwrap_or(lo);
                ui.horizontal(|ui| {
                    ui.label(label.as_str());
                    let mut sl = egui::Slider::new(&mut x, lo..=hi);
                    if let Some(st) = s.get("step").and_then(Value::as_f64) { sl = sl.step_by(st); }
                    if share { sl = sl.custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).custom_parser(|t| t.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|p| p / 100.0)); }
                    else if !kit::s(s, "unit").is_empty() { sl = sl.suffix(format!(" {}", kit::s(s, "unit"))); }
                    if ui.add(sl).changed() { changed = true; }
                });
                if changed { values.insert(sid.clone(), json!(x)); }
            }
        }
        let hint = kit::s(s, "hint");
        if !hint.is_empty() { ui.indent((id, sid.as_str()), |ui| kit::muted(ui, hint)); }
    }
    changed
}

/// The plan's problems under "Before it can start", or "Ready" with its steps; then its notes.
pub fn plan_check(ui: &mut Ui, plan: &Value) {
    if plan.is_null() { return; }
    let problems = kit::strs(plan, "problems");
    // The recipe's own waiting words are already shown beside its badge.
    let waiting = kit::s(&plan["spec"], "waiting");
    let shown: Vec<String> = problems.iter().filter(|p| p.as_str() != waiting).cloned().collect();
    if problems.is_empty() {
        let steps: Vec<String> = kit::arr(plan, "steps").iter().map(|s| kit::s(s, "label").to_string()).collect();
        ui.horizontal_wrapped(|ui| { badge(ui, Status::Ok, "Ready to start"); ui.label(format!("{} {}: {}.", steps.len(), if steps.len() == 1 { "step" } else { "steps" }, steps.join(", "))); });
    } else {
        ui.horizontal(|ui| badge(ui, Status::Warn, if shown.is_empty() { "Waiting for the recipe" } else { "Before it can start" }));
        for p in shown { kit::error(ui, &p); }
    }
    for n in kit::strs(plan, "notes") { kit::muted(ui, &n); }
}

/// The lesson sets the Lab has, as pick pairs ("name: N examples").
pub fn lesson_sets(lab: &Value) -> Vec<(String, String)> {
    kit::arr(lab, "lessonSets").iter().map(|x| (kit::s(x, "id").to_string(), format!("{}: {} examples", kit::s(x, "name"), kit::num_text(&x["count"])))).collect()
}

/// A "GPU in use" card asking to unload the chat model. Returns Some(true) for Unload and start, Some(false) for Not now.
pub fn unload_card(ui: &mut Ui, names: &[String], busy: bool) -> Option<bool> {
    if names.is_empty() { return None; }
    let mut out = None;
    kit::card(ui, |ui| {
        ui.horizontal(|ui| { badge(ui, Status::Warn, "GPU in use"); ui.label(widgets::strong("The chat model is loaded", BODY)); });
        ui.label(format!("{} is loaded. The Lab needs the GPU, so it is unloaded first; it loads again the next time you chat.", names.join(", ")));
        ui.horizontal(|ui| {
            if kit::act(ui, widgets::Kind::Primary, "Unload and start", busy) { out = Some(true); }
            if kit::act(ui, widgets::Kind::Ghost, "Not now", false) { out = Some(false); }
        });
    });
    out
}

/// What a recipe's program reported: its `summary` lines and its `table` (`{ head, rows }`), when it gave them.
pub fn report(ui: &mut Ui, id: &str, rep: &Value) {
    if !rep.is_object() { return; }
    for l in kit::strs(rep, "summary") { ui.label(l); }
    let t = &rep["table"];
    let head = kit::arr(t, "head");
    if !head.is_empty() {
        egui::Grid::new((id, "report")).num_columns(head.len()).striped(true).show(ui, |ui| {
            for h in head { ui.label(widgets::strong(&kit::num_text(h), SMALL)); } ui.end_row();
            for row in kit::arr(t, "rows") {
                for (i, c) in row.as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().enumerate() { if i == 0 { kit::muted(ui, &kit::num_text(c)); } else { ui.label(kit::num_text(c)); } }
                ui.end_row();
            }
        });
    }
}
