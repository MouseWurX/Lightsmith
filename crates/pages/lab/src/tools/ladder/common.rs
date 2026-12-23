//! Pieces the quantization ladder, context length and inference speed tools share, ported from Bob's Playground
//! (public/lab-playground.js, public/lab-save.js): watching this tool's runs so it reloads its results when a job
//! ends, the tool's own job rows with Stop, the "unload the chat model first" offer, result tables, and Save.
use crate::kit::{self, arr, s};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Remembers each run's last state, so a tool can tell when one of its jobs stopped running (Bob's `watchRuns`).
#[derive(Default)]
pub struct Watch { seen: HashMap<String, String> }

impl Watch {
    /// True when a run of one of `kinds` was running last time and is not now.
    pub fn finished(&mut self, lab: &Value, kinds: &[&str]) -> bool {
        let mut done = false;
        for r in arr(lab, "runs") {
            let (id, state) = (s(r, "id").to_string(), s(r, "state").to_string());
            let was = self.seen.insert(id, state.clone());
            if was.as_deref() == Some("running") && state != "running" && kinds.contains(&s(r, "kind")) { done = true; }
        }
        done
    }
}

/// True while any Lab job runs (Bob's `busy()`).
pub fn lab_busy(lab: &Value) -> bool { arr(lab, "runs").iter().any(|r| s(r, "state") == "running") }

/// This tool's running jobs, each with a Stop button. Returns true when Stop was pressed.
pub fn runs(ui: &mut Ui, lab: &Value, kinds: &[&str], stopping: bool) -> bool {
    let mut stop = false;
    for r in arr(lab, "runs").iter().filter(|r| kinds.contains(&s(r, "kind")) && s(r, "state") == "running") {
        kit::run_row(ui, r);
        if kit::act(ui, Kind::Secondary, "Stop", stopping) { stop = true; }
        ui.add_space(SPACE[1]);
    }
    stop
}

/// The brain's answer when a model is loaded on the GPU: `{ needUnload: true, names }`.
pub fn need_unload(v: &Value) -> Option<Vec<String>> {
    if kit::b(v, "needUnload") { Some(kit::strs(v, "names")) } else { None }
}

/// The offer to unload the chat model before a job. `Some(true)`: unload and start; `Some(false)`: not now.
pub fn unload_offer(ui: &mut Ui, names: &[String], busy: bool) -> Option<bool> {
    let mut out = None;
    kit::card(ui, |ui| {
        ui.label(widgets::strong("A model is loaded on the GPU", BODY));
        ui.label(format!("{} is loaded. This job needs the GPU, so the model is unloaded first; it loads again the next time you chat.", names.join(", ")));
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Primary, "Unload and start", busy) { out = Some(true); }
            if kit::act(ui, Kind::Ghost, "Not now", false) { out = Some(false); }
        });
    });
    out
}

/// A plan answer as Bob draws it: the problems that block the start, or a ready line, then the notes.
pub fn plan_status(ui: &mut Ui, plan: &Value, ready: &str) {
    if plan.is_null() { return; }
    kit::card(ui, |ui| {
        let problems = kit::strs(plan, "problems");
        if problems.is_empty() { ui.label(RichText::new(ready).size(BODY)); } else {
            ui.label(widgets::strong("Before it can start:", BODY));
            for p in problems { kit::error(ui, &p); }
        }
        for x in kit::strs(plan, "notes") { kit::muted(ui, &x); }
    });
}

/// True when a plan arrived and has no problems.
pub fn plan_ok(plan: &Value) -> bool { plan.is_object() && kit::arr(plan, "problems").is_empty() }

/// A result table: what the page shows and what Save sends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table { pub title: String, pub head: Vec<String>, pub rows: Vec<Vec<String>>, pub note: String }

/// Draws a table as a striped grid with the note under it.
pub fn table(ui: &mut Ui, id: &str, t: &Table) {
    egui::Grid::new(id).striped(true).num_columns(t.head.len()).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
        for h in &t.head { ui.label(widgets::strong(h, SMALL)); }
        ui.end_row();
        for r in &t.rows { for c in r { ui.label(RichText::new(c).size(SMALL)); } ui.end_row(); }
    });
    if !t.note.is_empty() { kit::muted(ui, &t.note); }
}

/// A horizontal bar `frac` (0..1) of `width`, in `color` (a theme colour).
pub fn bar(ui: &mut Ui, frac: f64, width: f32, color: egui::Color32) {
    let t = widgets::theme(ui);
    let (r, _) = ui.allocate_exact_size(egui::vec2(width, 8.0), egui::Sense::hover());
    ui.painter().rect_filled(r, egui::CornerRadius::same(2), t.surface2);
    let mut done = r; done.set_width(r.width() * frac.clamp(0.0, 1.0) as f32);
    ui.painter().rect_filled(done, egui::CornerRadius::same(2), color);
}

/// Save formats (Bob's `FORMATS` without the picture, which Bob draws in the browser).
pub const FORMATS: [(&str, &str, &str); 3] = [
    ("md", "Markdown", "A table you can paste into a message."),
    ("csv", "CSV", "For Excel, Numbers or Sheets."),
    ("json", "JSON", "For programs."),
];

/// One result's Save panel state (Bob's `saveState(key)`).
#[derive(Clone, Debug)]
pub struct Save { pub open: bool, pub format: String, pub hardware: bool, pub saved: String, pub error: String }
impl Default for Save { fn default() -> Self { Save { open: false, format: "md".into(), hardware: false, saved: String::new(), error: String::new() } } }

/// The body `/api/lab/save` takes: the table, the format, and whether to add the hardware line.
pub fn save_body(t: &Table, st: &Save) -> Value {
    json!({ "title": t.title, "head": t.head, "rows": t.rows, "note": t.note, "format": st.format, "hardware": st.hardware })
}

/// The Save panel. Returns true when Save was pressed.
pub fn save_panel(ui: &mut Ui, id: &str, st: &mut Save, hardware: &str, busy: bool) -> bool {
    if !st.open {
        if widgets::button(ui, Kind::Ghost, None, "Save results").clicked() { st.open = true; st.saved.clear(); st.error.clear(); }
        return false;
    }
    let mut go = false;
    ui.push_id(id, |ui| kit::card(ui, |ui| {
        ui.label(widgets::strong("Save results", BODY));
        for (f, label, hint) in FORMATS {
            ui.horizontal(|ui| {
                if ui.radio(st.format == f, label).clicked() { st.format = f.to_string(); }
                kit::muted(ui, hint);
            });
        }
        let hw = if hardware.is_empty() { "your GPU and memory".to_string() } else { hardware.to_string() };
        ui.checkbox(&mut st.hardware, format!("Include hardware ({})", hw));
        kit::muted(ui, "The file holds the title, the table, the version and today's date, plus the hardware line if ticked. Never file paths, chats or your name.");
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Primary, "Save", busy) { go = true; }
            if widgets::button(ui, Kind::Ghost, None, "Close").clicked() { st.open = false; }
        });
        if !st.saved.is_empty() { kit::muted(ui, &format!("Saved {} in the Lab's results folder.", st.saved)); }
        kit::error(ui, &st.error);
    }));
    go
}

/// Puts a `/api/lab/save` answer (`{ file }`) into the panel state.
pub fn save_reply(st: &mut Save, r: Result<Value, String>) {
    match kit::settle(r) { Ok(v) => { st.saved = s(&v, "file").to_string(); st.error.clear(); } Err(e) => { st.error = e; st.saved.clear(); } }
}

/// A number as Bob shows it, or a dash when missing.
pub fn cell(v: &Value, unit: &str) -> String {
    match v { Value::Null => "-".into(), Value::Number(x) => format!("{}{}", plain(x.as_f64().unwrap_or(0.0)), unit), Value::String(t) => format!("{}{}", t, unit), o => o.to_string() }
}

/// A number with at most two decimals and no trailing zeros ("20.1", "3", "0.25").
pub fn plain(f: f64) -> String {
    let t = format!("{:.2}", f);
    let t = if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t };
    if t == "-0" { "0".into() } else { t }
}
