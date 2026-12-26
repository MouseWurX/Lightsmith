//! The Lab's shared kit: the tool contract, the call helper every tool uses to reach the brain, and the few composite
//! pieces many tools draw (a plan box, a run row, a pick list). Built only from `lightsmith_ui` components and tokens.
use egui::{RichText, Ui};
use lightsmith_shell::Ctx;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, Kind, Status};
use serde_json::{json, Value};
use std::collections::HashSet;

/// Where a tool sits in the Lab's sub-item list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Overview, queue and runs.
    Home,
    /// Making a model: quantization, pruning, datasets, fine-tuning (Forge), modalities, pipelines.
    Make,
    /// Evaluation and speed/context tuning.
    Measure,
    /// Interpretability.
    Inside,
    /// Teaching material and sandboxes.
    Learn,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Home, Group::Make, Group::Measure, Group::Inside, Group::Learn];
    pub fn title(self) -> &'static str {
        match self { Group::Home => "Lab", Group::Make => "Build", Group::Measure => "Evaluate", Group::Inside => "Interpretability", Group::Learn => "Learn" }
    }
}

/// One Lab tool, shown as a sub-item of the Lab page. Tools never block: every brain call goes through [`Net`].
pub trait Tool {
    /// Stable id, lowercase, no spaces ("forge"). Also the prefix of its call tags.
    fn id(&self) -> &'static str;
    /// Name in the sub-item list, in standard industry terms ("Forge", "Quantization").
    fn title(&self) -> &'static str;
    fn group(&self) -> Group;
    /// Line icon name from `crates/ui/line-icons.js`.
    fn icon(&self) -> &'static str { "flask" }
    /// Called the first time the tool is shown, and again when the person presses Refresh.
    fn load(&mut self, _net: &mut Net) {}
    /// The answer to a call this tool made, by its tag.
    fn reply(&mut self, _tag: &str, _r: Result<Value, String>, _net: &mut Net) {}
    /// Data another tool handed over with `Net::hand` (Run again, Cut these out). The tool is opened right after.
    fn receive(&mut self, _data: Value, _net: &mut Net, _lab: &Value) {}
    /// Every brain event, whether or not the tool is showing (job progress arrives here).
    fn event(&mut self, _ev: &Value, _net: &mut Net) {}
    /// Draws the tool. `lab` is the brain's `/api/lab` view (Null until it arrives).
    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value);
}

/// Separates the tool id from the tool's own tag in a call's tag.
pub const SEP: char = '\u{1f}';

/// A tool's way to the brain for one frame or one reply. GET when there is no body, POST with one, like Bob's `api()`.
pub struct Net<'a> {
    pub cx: &'a mut Ctx,
    pub tool: &'static str,
    /// Tags of this tool's calls still in flight (shared across frames, owned by the page).
    pub pending: &'a mut HashSet<String>,
    /// Set to ask the page to read `/api/lab` again (after a start, a stop, a save).
    pub reload_lab: bool,
    /// Set to show another Lab tool (by id) at the end of the frame.
    pub open: Option<&'static str>,
    /// Set by `hand`: data for another tool, delivered through its `Tool::receive`, then that tool is opened.
    pub handoff: Option<(&'static str, Value)>,
}

impl<'a> Net<'a> {
    pub fn new(cx: &'a mut Ctx, tool: &'static str, pending: &'a mut HashSet<String>) -> Self {
        Net { cx, tool, pending, reload_lab: false, open: None, handoff: None }
    }
    fn key(&self, tag: &str) -> String { format!("{}{}{}", self.tool, SEP, tag) }
    /// GET `path`; the answer comes to `Tool::reply` with `tag`.
    pub fn get(&mut self, tag: &str, path: &str) {
        let (key, path) = (self.key(tag), path.to_string());
        self.pending.insert(key.clone());
        self.cx.spawn(crate::PAGE_ID, key, move |b| b.get(&path));
    }
    /// POST `body` to `path`; the answer comes to `Tool::reply` with `tag`.
    pub fn post(&mut self, tag: &str, path: &str, body: Value) {
        let (key, path) = (self.key(tag), path.to_string());
        self.pending.insert(key.clone());
        self.cx.spawn(crate::PAGE_ID, key, move |b| b.post(&path, &body));
    }
    /// Hands `data` to the tool `to` and opens it (the Lab page delivers it at the end of this call).
    pub fn hand(&mut self, to: &'static str, data: Value) { self.handoff = Some((to, data)); }
    /// True while a call with this tag is in flight.
    pub fn busy(&self, tag: &str) -> bool { self.pending.contains(&self.key(tag)) }
    /// True while any of this tool's calls is in flight.
    pub fn any_busy(&self) -> bool { let p = format!("{}{}", self.tool, SEP); self.pending.iter().any(|k| k.starts_with(&p)) }
    pub fn status(&mut self, s: impl Into<String>) { self.cx.status = Some(s.into()); }
}

// ---- reading JSON without ceremony ----

pub fn s<'v>(v: &'v Value, k: &str) -> &'v str { v.get(k).and_then(Value::as_str).unwrap_or("") }
pub fn n(v: &Value, k: &str) -> f64 { v.get(k).and_then(Value::as_f64).unwrap_or(0.0) }
pub fn b(v: &Value, k: &str) -> bool { v.get(k).and_then(Value::as_bool).unwrap_or(false) }
pub fn arr<'v>(v: &'v Value, k: &str) -> &'v [Value] { v.get(k).and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[]) }
/// A list of strings (problems, notes) from `k`.
pub fn strs(v: &Value, k: &str) -> Vec<String> { arr(v, k).iter().filter_map(|x| x.as_str().map(str::to_string)).collect() }
/// A whole number as text, or a dash when missing.
pub fn num_text(v: &Value) -> String {
    match v { Value::Number(x) => { let f = x.as_f64().unwrap_or(0.0); if f.fract() == 0.0 { format!("{}", f as i64) } else { format!("{:.2}", f) } } Value::String(t) => t.clone(), Value::Null => "-".into(), o => o.to_string() }
}

/// The text of a brain error answer (`{ ok: false, why }` or `{ error }`), if it is one.
pub fn why(v: &Value) -> Option<String> {
    if v.get("ok").and_then(Value::as_bool) == Some(false) { return Some(v.get("why").or(v.get("error")).and_then(Value::as_str).unwrap_or("The brain refused this.").to_string()); }
    v.get("error").and_then(Value::as_str).map(str::to_string)
}

/// Folds a reply into `Ok(value)` or the error text, treating `{ ok: false }` answers as errors.
pub fn settle(r: Result<Value, String>) -> Result<Value, String> {
    match r { Ok(v) => match why(&v) { Some(w) => Err(w), None => Ok(v) }, Err(e) => Err(e) }
}

// ---- drawing ----

pub fn title(ui: &mut Ui, text: &str, lead: &str) {
    let t = widgets::theme(ui);
    ui.label(widgets::strong(text, TITLE).color(t.text));
    if !lead.is_empty() { ui.label(RichText::new(lead).size(BODY).color(t.muted)); }
    ui.add_space(SPACE[2]);
}

pub fn muted(ui: &mut Ui, text: &str) { let t = widgets::theme(ui); ui.label(RichText::new(text).size(SMALL).color(t.muted)); }
pub fn error(ui: &mut Ui, text: &str) { if !text.is_empty() { let t = widgets::theme(ui); ui.label(RichText::new(text).size(SMALL).color(t.danger)); } }
pub fn mono(ui: &mut Ui, text: &str) { ui.label(RichText::new(text).monospace()); }

/// A bordered panel holding one part of a tool.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = widgets::theme(ui);
    egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL))
        .inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

/// A collapsible part of a tool ("Advanced", "Commands").
pub fn fold(ui: &mut Ui, id: &str, label: &str, add: impl FnOnce(&mut Ui)) {
    egui::CollapsingHeader::new(RichText::new(label).size(BODY)).id_salt(id).show(ui, add);
}

/// Problems (red) and notes (muted) from a plan answer.
pub fn problems_notes(ui: &mut Ui, v: &Value) {
    for p in strs(v, "problems") { error(ui, &p); }
    for x in strs(v, "notes") { muted(ui, &x); }
}

/// A plan answer: problems, notes, numbered steps (`label` and `cmd`), and the full command text folded away.
pub fn plan_box(ui: &mut Ui, id: &str, plan: &Value) {
    if plan.is_null() { return; }
    card(ui, |ui| {
        problems_notes(ui, plan);
        for (i, st) in arr(plan, "steps").iter().enumerate() {
            let label = if st.is_string() { st.as_str().unwrap_or("").to_string() } else { s(st, "label").to_string() };
            ui.label(format!("{}. {}", i + 1, label));
        }
        let text = s(plan, "text");
        if !text.is_empty() { fold(ui, &format!("{}-cmd", id), "Commands", |ui| { mono(ui, text); }); }
    });
}

/// A dot and word for a job state ("running", "done", "failed", "stopped").
pub fn state_badge(ui: &mut Ui, state: &str) {
    let (st, word) = match state {
        "running" | "started" | "working" => (Status::Busy, "Running"),
        "done" | "finished" | "ok" => (Status::Ok, "Done"),
        "failed" | "error" => (Status::Bad, "Failed"),
        "stopped" | "cancelled" => (Status::Off, "Stopped"),
        "queued" | "waiting" => (Status::Warn, "Queued"),
        "" => (Status::Off, "Idle"),
        _ => (Status::Off, state),
    };
    badge(ui, st, word);
}

/// A progress bar from 0 to 1 (Bob's runs give `progress` as 0..1 or 0..100).
pub fn progress(ui: &mut Ui, p: f64) {
    let f = if p > 1.0 { p / 100.0 } else { p }.clamp(0.0, 1.0) as f32;
    let t = widgets::theme(ui);
    let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
    ui.painter().rect_filled(bar, egui::CornerRadius::same(2), t.surface2);
    let mut done = bar; done.set_width(bar.width() * f);
    ui.painter().rect_filled(done, egui::CornerRadius::same(2), t.accent);
}

/// One run from the Lab's runs list: name, state, step and progress, its error and notes.
pub fn run_row(ui: &mut Ui, run: &Value) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(widgets::strong(if s(run, "name").is_empty() { s(run, "id") } else { s(run, "name") }, BODY));
            state_badge(ui, s(run, "state"));
            let kind = s(run, "kind"); if !kind.is_empty() { muted(ui, kind); }
        });
        let step = s(run, "stepLabel"); if !step.is_empty() { muted(ui, step); }
        if s(run, "state") == "running" { progress(ui, n(run, "progress")); }
        error(ui, s(run, "error"));
        for x in strs(run, "notes") { muted(ui, &x); }
    });
}

/// A drop-down pick from `(id, label)` pairs. Returns true when the pick changed.
pub fn pick(ui: &mut Ui, id: &str, value: &mut String, items: &[(String, String)], empty: &str) -> bool { pick_wide(ui, id, value, items, empty, 260.0) }

/// The same with a width of its own, for short choices side by side.
pub fn pick_wide(ui: &mut Ui, id: &str, value: &mut String, items: &[(String, String)], empty: &str, width: f32) -> bool {
    let shown = items.iter().find(|(i, _)| i == value).map(|(_, l)| l.clone()).unwrap_or_else(|| empty.to_string());
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(width).show_ui(ui, |ui| {
        for (i, l) in items { if ui.selectable_label(value == i, l).clicked() && value != i { *value = i.clone(); changed = true; } }
    });
    changed
}

/// `(id, label)` pairs from a JSON list of objects (`id` and `label` or `name` keys), or of strings.
pub fn pairs(list: &[Value]) -> Vec<(String, String)> {
    list.iter().map(|x| match x {
        Value::String(t) => (t.clone(), t.clone()),
        Value::Array(a) => (a.first().map(num_text).unwrap_or_default(), a.get(1).map(num_text).unwrap_or_default()),
        o => { let id = o.get("id").map(num_text).unwrap_or_default(); let l = [s(o, "label"), s(o, "name"), s(o, "title")].into_iter().find(|x| !x.is_empty()).unwrap_or(&id).to_string(); (id, l) }
    }).collect()
}

/// The brains the Lab knows (`lab.brains`) as pick pairs.
pub fn brains(lab: &Value) -> Vec<(String, String)> { pairs(arr(lab, "brains")) }

/// A primary button that is greyed while `busy`. Returns true when pressed.
pub fn act(ui: &mut Ui, kind: Kind, label: &str, busy: bool) -> bool {
    ui.add_enabled_ui(!busy, |ui| button(ui, kind, None, label).clicked()).inner
}

/// A row of check boxes over `(id, label)` pairs, kept in `on`.
pub fn checks(ui: &mut Ui, items: &[(String, String)], on: &mut Vec<String>) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (id, l) in items {
            let mut c = on.contains(id);
            if ui.checkbox(&mut c, l.as_str()).changed() { changed = true; if c { on.push(id.clone()) } else { on.retain(|x| x != id) } }
        }
    });
    changed
}

/// Renders any JSON answer as readable rows when a tool has no richer view of it (results, reports).
pub fn json_view(ui: &mut Ui, id: &str, v: &Value) {
    match v {
        Value::Object(m) => {
            egui::Grid::new(id).num_columns(2).striped(true).show(ui, |ui| {
                for (k, x) in m {
                    muted(ui, k);
                    match x { Value::Object(_) | Value::Array(_) => { fold(ui, &format!("{}-{}", id, k), &summary(x), |ui| json_view(ui, &format!("{}-{}", id, k), x)); } o => { ui.label(num_text(o)); } }
                    ui.end_row();
                }
            });
        }
        Value::Array(a) => { for (i, x) in a.iter().enumerate() { match x { Value::Object(_) | Value::Array(_) => json_view(ui, &format!("{}-{}", id, i), x), o => { ui.label(num_text(o)); } } } }
        o => { ui.label(num_text(o)); }
    }
}

fn summary(v: &Value) -> String { match v { Value::Array(a) => format!("{} items", a.len()), Value::Object(m) => format!("{} fields", m.len()), _ => String::new() } }

/// The way to get a model: models live in Settings, Models section. Draws the line and an Open Settings button.
pub fn get_models(ui: &mut Ui, net: &mut Net, line: &str) {
    ui.horizontal_wrapped(|ui| {
        muted(ui, line);
        if button(ui, Kind::Secondary, None, "Open Settings > Models").clicked() { net.cx.go_to = Some("settings"); }
    });
}

/// A body helper: `json!` re-exported so tools read the same.
pub fn body(v: Value) -> Value { if v.is_null() { json!({}) } else { v } }

/// A made model's drift from its parent (the brain's lab_quality::drift_json): perplexity both ways, KLD, same top
/// token and the quality bar. Empty when there is none.
pub fn drift_line(d: &Value) -> String {
    if !d.is_object() { return String::new(); }
    let f = |k: &str, p: usize| d.get(k).and_then(Value::as_f64).map(|x| format!("{:.*}", p, x));
    let vs = s(d, "vs");
    let mut parts = vec![];
    match (f("ppl", 2), f("basePpl", 2)) {
        (Some(p), Some(b)) => parts.push(format!("perplexity {p} against {b} for the {vs} parent{}", f("step", 1).map(|x| format!(" ({}{x}%)", if n(d, "step") >= 0.0 { "+" } else { "" })).unwrap_or_default())),
        (Some(p), None) => parts.push(format!("perplexity {p}")),
        _ => {}
    }
    if let Some(k) = f("kld", 4) { parts.push(format!("KLD {k} vs {vs}")); }
    if let Some(t) = f("sameTop", 1) { parts.push(format!("same top token {t}%")); }
    if parts.is_empty() { return String::new(); }
    let bar = match s(d, "bar") { "passes" => " Quality bar: passes.", "jobs check" => " Quality bar: needs a held-out jobs check before use, and is never the default.", "fails" => " Quality bar: fails.", _ => "" };
    format!("Drift from the parent: {}.{bar}", parts.join(", "))
}
