//! Pieces Fine-tuning and Best-of-N answers share: Bob's one "where does this come from" chooser (public/lab-source.js:
//! a local path, a Hugging Face repo looked up through `/api/lab/forge/hf`, or a direct link), the "model is on the
//! graphics card" offer to unload it, and a finished run's header. Private to these two tools.
use crate::kit::{self, Net};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, Kind};
use serde_json::{json, Value};

/// Where a model or a dataset comes from.
pub const KINDS: [(&str, &str, &str); 3] = [
    ("local", "Local path", "A file or folder on this computer. Paste its path."),
    ("hf", "Hugging Face", "Its repo id (owner/name) or its link."),
    ("link", "Direct link", "A direct https link to the file."),
];

/// One source: `kind` is local, hf or link; `info` is the Hugging Face card the brain read (Null until looked up).
#[derive(Clone, Debug)]
pub struct Source { pub kind: String, pub value: String, pub info: Value, pub busy: bool }

impl Default for Source { fn default() -> Self { Source { kind: "hf".into(), value: String::new(), info: Value::Null, busy: false } } }

/// What a press or an edit on a source row asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act { None, Changed, Look }

impl Source {
    /// The source as the brain reads it (Bob's `sourceOut`): only what it needs, or None when empty.
    pub fn out(&self) -> Option<Value> {
        let v = self.value.trim();
        if v.is_empty() { return None; }
        if self.kind == "hf" {
            let i = &self.info;
            if kit::b(i, "ok") {
                let mut o = json!({ "kind": "hf", "repo": kit::s(i, "repo"), "revision": kit::s(i, "revision"), "file": kit::s(i, "file"), "license": kit::s(i, "license") });
                if kit::s(i, "kind") == "model" { o["moe"] = i.get("moe").cloned().unwrap_or(Value::Null); }
                return Some(o);
            }
            return Some(json!({ "kind": "hf", "ref": v, "unchecked": true }));
        }
        Some(json!({ "kind": self.kind, "value": v }))
    }

    /// Looks the repo up on Hugging Face (`what` is "model" or "dataset"); the answer goes to [`Source::looked`].
    pub fn look(&mut self, net: &mut Net, tag: &str, what: &str) {
        self.busy = true;
        net.post(tag, "/api/lab/forge/hf", json!({ "ref": self.value, "kind": what }));
    }

    pub fn looked(&mut self, r: Result<Value, String>) {
        self.busy = false;
        self.info = match r { Ok(v) => v, Err(e) => json!({ "ok": false, "error": e }) };
    }

    /// The row: kind, value, Look up for Hugging Face, and what the brain read about it.
    pub fn show(&mut self, ui: &mut Ui, id: &str, label: &str, what: &str) -> Act {
        let mut act = Act::None;
        ui.horizontal_wrapped(|ui| {
            ui.label(label);
            let shown = KINDS.iter().find(|k| k.0 == self.kind).map(|k| k.1).unwrap_or("Hugging Face");
            egui::ComboBox::from_id_salt(format!("{id}-kind")).selected_text(shown).show_ui(ui, |ui| {
                for (k, l, _) in KINDS {
                    if ui.selectable_label(self.kind == k, l).clicked() && self.kind != k { self.kind = k.into(); self.info = Value::Null; act = Act::Changed; }
                }
            });
            let hint = match (self.kind.as_str(), what) {
                ("local", "model") => "A folder of .safetensors",
                ("local", _) => "A .jsonl file",
                ("hf", "model") => "owner/name",
                ("hf", _) => "owner/name, or a huggingface.co/datasets link",
                _ => "https://",
            };
            let r = ui.add(egui::TextEdit::singleline(&mut self.value).hint_text(hint).char_limit(400).desired_width(320.0));
            if r.changed() { self.info = Value::Null; }
            if r.lost_focus() { act = Act::Changed; }
            if self.kind == "hf" && kit::act(ui, Kind::Secondary, "Look up", self.busy || self.value.trim().is_empty()) { act = Act::Look; }
        });
        kit::muted(ui, KINDS.iter().find(|k| k.0 == self.kind).map(|k| k.2).unwrap_or(""));
        self.info_view(ui, what);
        act
    }

    fn info_view(&self, ui: &mut Ui, what: &str) {
        if self.busy { kit::muted(ui, "Looking it up on Hugging Face..."); return; }
        if self.kind != "hf" || self.info.is_null() { return; }
        let i = &self.info;
        if !kit::b(i, "ok") { kit::error(ui, kit::s(i, "error")); return; }
        let class = match kit::s(i, "cls") { "tiny" => "Tiny", "small" => "Small", "medium" => "Medium", "large" => "Large", "huge" => "Huge", "giant" => "Giant", _ => "" };
        let mut bits = vec![if kit::s(i, "license").is_empty() { "No licence on its model card".to_string() } else { format!("Licence: {}", kit::s(i, "license")) }];
        if kit::b(i, "gated") { bits.push("gated (your token is used)".into()); }
        if kit::b(i, "private") { bits.push("private (your token is used)".into()); }
        if what == "model" && kit::n(i, "paramsB") > 0.0 {
            bits.push(format!("{}B parameters{}{}", kit::num_text(&i["paramsB"]), if class.is_empty() { String::new() } else { format!(" ({class})") }, if kit::b(i, "moe") { ", mixture of experts" } else { "" }));
        }
        let files = kit::arr(i, "files").len();
        if what == "dataset" && files > 0 { bits.push(format!("{files} readable file{}{}", if files == 1 { "" } else { "s" }, if kit::s(i, "file").is_empty() { String::new() } else { format!(", using {}", kit::s(i, "file")) })); }
        ui.horizontal_wrapped(|ui| {
            let repo = if kit::s(i, "revision").is_empty() { kit::s(i, "repo").to_string() } else { format!("{} @ {}", kit::s(i, "repo"), kit::s(i, "revision")) };
            if kit::s(i, "url").is_empty() { ui.label(repo); } else { ui.hyperlink_to(repo, kit::s(i, "url")); }
            kit::muted(ui, &bits.join(" | "));
        });
        kit::error(ui, kit::s(i, "warn"));
        let note = kit::s(i, "note"); if !note.is_empty() { kit::muted(ui, note); }
        if !kit::s(i, "license").is_empty() && !kit::b(i, "licenseOpen") { kit::muted(ui, "Read its licence on its page before you use what you make from it."); }
    }
}

/// The offer Bob shows when a model is loaded on the graphics card: Some(true) to unload and start, Some(false) for Not now.
pub fn unload_offer(ui: &mut Ui, names: &[String], what: &str) -> Option<bool> {
    if names.is_empty() { return None; }
    let mut out = None;
    kit::card(ui, |ui| {
        ui.label(widgets::strong("A model is loaded on the graphics card", BODY));
        kit::muted(ui, &format!("{} is loaded. {what} needs the graphics card, so it is unloaded first; it loads again the next time you chat.", names.join(", ")));
        ui.horizontal(|ui| {
            if button(ui, Kind::Primary, None, "Unload and start").clicked() { out = Some(true); }
            if button(ui, Kind::Ghost, None, "Not now").clicked() { out = Some(false); }
        });
    });
    out
}

/// The names from a `{ needUnload, names }` answer, or empty.
pub fn need_unload(v: &Value) -> Vec<String> { if kit::b(v, "needUnload") { kit::strs(v, "names") } else { Vec::new() } }

/// A plan answer's problems and notes, under a "Before it can start" line when it has problems.
pub fn checks(ui: &mut Ui, plan: &Value) {
    let problems = kit::strs(plan, "problems");
    if !problems.is_empty() { ui.label(widgets::strong("Before it can start:", SMALL)); }
    for p in problems { kit::error(ui, &format!("- {p}")); }
    for x in kit::strs(plan, "notes") { kit::muted(ui, &x); }
}

/// Hours as "about 40 minutes" or "about 3 hours".
pub fn hours_text(h: f64) -> String {
    if h < 1.0 { format!("about {} minutes", ((h * 60.0).round() as i64).max(5)) } else { let r = (h * 10.0).round() / 10.0; format!("about {} hour{}", kit::num_text(&json!(r)), if r == 1.0 { "" } else { "s" }) }
}

/// A finished or running page run's header: name, the model it came from, its state.
pub fn run_head(ui: &mut Ui, r: &Value) {
    ui.horizontal_wrapped(|ui| {
        ui.label(widgets::strong(kit::s(r, "name"), BODY));
        if !kit::s(r, "from").is_empty() { kit::muted(ui, &format!("from {}", kit::s(r, "from"))); }
        kit::state_badge(ui, kit::s(r, "state"));
    });
    if kit::s(r, "state") == "running" {
        let step = kit::s(r, "stepLabel"); if !step.is_empty() { kit::muted(ui, step); }
        kit::progress(ui, kit::n(r, "progress"));
    }
}

/// True when a Lab event says a run of `kinds` just left the running state (the page reads its view again then).
pub fn run_ended(ev: &Value, kinds: &[&str]) -> bool {
    if kit::s(ev, "type") != "lab" { return false; }
    let run = &ev["run"];
    kinds.contains(&kit::s(run, "kind")) && !kit::s(run, "state").is_empty() && kit::s(run, "state") != "running"
}

/// A drop-down of `(id, label)` pairs with an empty first choice. Returns true when the pick changed.
pub fn pick_or(ui: &mut Ui, id: &str, value: &mut String, items: &[(String, String)], empty: &str) -> bool {
    let mut all = vec![(String::new(), empty.to_string())];
    all.extend(items.iter().cloned());
    kit::pick(ui, id, value, &all, empty)
}

/// Gaps and widths kept consistent between the two forms.
pub fn gap(ui: &mut Ui) { ui.add_space(SPACE[2]); }
