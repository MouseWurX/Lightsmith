//! Where a model or a dataset comes from: this computer, Hugging Face, or another link (Bob's public/lab-source.js).
//! Shared by the Forge form and Multimodal projectors so every picker reads the same.
use super::ui;
use crate::kit::{self, b, n, s};
use egui::Ui;
use serde_json::{json, Value};

pub const KINDS: [(&str, &str, &str); 3] = [
    ("local", "On this computer", "A file or folder here. Paste its path."),
    ("hf", "On Hugging Face", "Its name (owner/name) or its link."),
    ("link", "At another link", "A direct https link to the file."),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub kind: String,
    pub value: String,
    /// What the Lab read about a Hugging Face repo (`/api/lab/forge/hf`), or Null.
    pub info: Value,
    pub busy: bool,
}

impl Default for Source { fn default() -> Self { Source::new("hf") } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What { Model, Dataset }

/// What a press on a source row asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act { None, Changed, Look, Remove }

impl Source {
    pub fn new(kind: &str) -> Self { Source { kind: kind.into(), value: String::new(), info: Value::Null, busy: false } }

    /// The source as the server reads it (Bob's `sourceOut`): only what it needs.
    pub fn out(&self) -> Value {
        let v = self.value.trim();
        if v.is_empty() { return Value::Null; }
        if self.kind == "hf" {
            let i = &self.info;
            if b(i, "ok") {
                let mut o = json!({ "kind": "hf", "repo": s(i, "repo"), "revision": s(i, "revision"), "file": s(i, "file"), "license": s(i, "license") });
                if s(i, "kind") == "model" {
                    o["moe"] = i.get("moe").cloned().unwrap_or(Value::Null);
                    // What the Lab needs to size training the whole model, and to name its family.
                    for k in ["arch", "modelType", "paramsB"] { if let Some(x) = i.get(k).filter(|x| !x.is_null()) { o[k] = x.clone(); } }
                }
                return o;
            }
            return json!({ "kind": "hf", "ref": v, "unchecked": true });
        }
        json!({ "kind": self.kind, "value": v })
    }

    /// Asks `/api/lab/forge/hf` about the value; the answer arrives with `tag`.
    pub fn look(&mut self, net: &mut kit::Net, tag: &str, what: What) {
        self.busy = true;
        net.post(tag, "/api/lab/forge/hf", json!({ "ref": self.value, "kind": if what == What::Model { "model" } else { "dataset" } }));
    }

    /// Takes the look-up answer (an error becomes `{ ok: false, error }`).
    pub fn looked(&mut self, r: Result<Value, String>) {
        self.busy = false;
        self.info = match r { Ok(v) => v, Err(e) => json!({ "ok": false, "error": e }) };
    }

    /// One row: kind, value, Look it up (Hugging Face), Remove when `removable`, then what was read.
    pub fn row(&mut self, ui: &mut Ui, id: &str, label: &str, what: What, removable: bool, placeholder: &str) -> Act {
        let mut act = Act::None;
        ui.horizontal_wrapped(|ui| {
            ui.label(label);
            let items: Vec<(String, String)> = KINDS.iter().map(|(k, l, _)| (k.to_string(), l.to_string())).collect();
            if kit::pick(ui, &format!("{}-kind", id), &mut self.kind, &items, "") { self.info = Value::Null; act = Act::Changed; }
            let ph = if !placeholder.is_empty() { placeholder.to_string() } else { match (self.kind.as_str(), what) {
                ("local", What::Model) => "/models/my-model (a folder of safetensors)".into(),
                ("local", What::Dataset) => "/lessons/mine.jsonl".into(),
                ("hf", What::Model) => "Qwen/Qwen3.6-35B-A3B".into(),
                ("hf", What::Dataset) => "owner/name, or a huggingface.co/datasets link".into(),
                _ => "https://".into(),
            } };
            if ui.add(egui::TextEdit::singleline(&mut self.value).hint_text(ph).char_limit(400).desired_width(300.0)).changed() { self.info = Value::Null; act = Act::Changed; }
            if self.kind == "hf" && ui::secondary(ui, "Look it up", !self.busy && !self.value.trim().is_empty()) { act = Act::Look; }
            if removable && ui::link(ui, "Remove") { act = Act::Remove; }
        });
        kit::muted(ui, KINDS.iter().find(|(k, _, _)| *k == self.kind).map(|x| x.2).unwrap_or(""));
        self.info_view(ui, what);
        act
    }

    /// What the Lab read from a Hugging Face card, in plain words.
    pub fn info_view(&self, ui: &mut Ui, what: What) {
        if self.busy { kit::muted(ui, "Looking it up on Hugging Face..."); return; }
        if self.kind != "hf" || self.info.is_null() { return; }
        let i = &self.info;
        if !b(i, "ok") { kit::error(ui, if s(i, "error").is_empty() { "Hugging Face could not find that." } else { s(i, "error") }); return; }
        let cls = match s(i, "cls") { "tiny" => "Tiny", "small" => "Small", "medium" => "Medium", "large" => "Large", "huge" => "Huge", "giant" => "Giant", _ => "" };
        let mut bits: Vec<String> = vec![if s(i, "license").is_empty() { "No licence on its card".into() } else { format!("Licence: {}", s(i, "license")) }];
        if b(i, "gated") { bits.push("gated (your token is used)".into()); }
        if b(i, "private") { bits.push("private (your token is used)".into()); }
        if what == What::Model && n(i, "paramsB") > 0.0 {
            bits.push(format!("{}B parameters{}{}", kit::num_text(&i["paramsB"]), if cls.is_empty() { String::new() } else { format!(" ({})", cls) }, if b(i, "moe") { ", mixture of experts" } else { "" }));
        }
        let files = kit::arr(i, "files");
        if what == What::Dataset && !files.is_empty() {
            bits.push(format!("{} file{} the Forge can read{}", files.len(), if files.len() == 1 { "" } else { "s" }, if s(i, "file").is_empty() { String::new() } else { format!(", using {}", s(i, "file")) }));
        }
        let head = format!("{}{}", s(i, "repo"), if s(i, "revision").is_empty() { String::new() } else { format!(" @ {}", s(i, "revision")) });
        ui.horizontal_wrapped(|ui| {
            if !s(i, "url").is_empty() { ui.hyperlink_to(head.clone(), s(i, "url")); } else { ui.label(head.clone()); }
            kit::muted(ui, &bits.join(" - "));
        });
        kit::error(ui, s(i, "warn"));
        if !s(i, "note").is_empty() { kit::muted(ui, s(i, "note")); }
        if !s(i, "license").is_empty() && !b(i, "licenseOpen") { kit::muted(ui, "Read its licence on its page before you use what you make from it."); }
    }
}
