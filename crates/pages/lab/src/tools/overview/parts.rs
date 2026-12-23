//! Small pieces the Home and Learn tools share: a plain results table, the Save panel (Bob's public/lab-save.js,
//! without the picture format), and the "unload the model first" offer every start can answer with.
use crate::kit::{self, Net};
use egui::Ui;
use lightsmith_ui::widgets::{button, Kind};
use serde_json::{json, Value};

/// A striped table with a header row. Cells are plain text.
pub fn table(ui: &mut Ui, id: &str, head: &[&str], rows: &[Vec<String>]) {
    if rows.is_empty() { return; }
    egui::Grid::new(id).striped(true).num_columns(head.len().max(1)).spacing([16.0, 4.0]).show(ui, |ui| {
        for h in head { ui.label(lightsmith_ui::widgets::strong(h, lightsmith_ui::tokens::SMALL)); }
        ui.end_row();
        for r in rows { for c in r { ui.label(c.as_str()); } ui.end_row(); }
    });
}

/// The formats Bob's Save offers, less the picture (Lightsmith draws no PNG card yet).
pub const FORMATS: [(&str, &str, &str); 3] = [
    ("md", "Markdown", "A table you can paste into a message."),
    ("csv", "CSV", "For Excel, Numbers or Sheets."),
    ("json", "JSON", "For programs."),
];

/// One result's Save panel: `{ title, head, rows, note }` goes to POST /api/lab/save with the format and hardware choice.
#[derive(Clone, Debug)]
pub struct Save { pub open: bool, pub format: String, pub hardware: bool, pub saved: String, pub error: String }

impl Default for Save { fn default() -> Self { Save { open: false, format: "md".into(), hardware: false, saved: String::new(), error: String::new() } } }

impl Save {
    /// The request body Bob's `saveResult` sends for `table`.
    pub fn body(&self, table: &Value) -> Value {
        let mut b = table.clone();
        if !b.is_object() { b = json!({}); }
        b["format"] = json!(self.format);
        b["hardware"] = json!(self.hardware);
        b
    }
    pub fn send(&mut self, net: &mut Net, tag: &str, table: &Value) {
        self.saved.clear(); self.error.clear();
        net.post(tag, "/api/lab/save", self.body(table));
    }
    pub fn reply(&mut self, r: Result<Value, String>) {
        match kit::settle(r) { Ok(v) => { self.saved = kit::s(&v, "file").to_string(); self.error.clear(); } Err(e) => { self.error = e; self.saved.clear(); } }
    }
    /// Draws the panel. Returns true when Save was pressed (the caller sends the table with [`Save::send`]).
    pub fn show(&mut self, ui: &mut Ui, id: &str, hw: &str, busy: bool) -> bool {
        if !self.open {
            if button(ui, Kind::Ghost, None, "Save...").clicked() { self.open = true; self.saved.clear(); self.error.clear(); }
            return false;
        }
        let mut go = false;
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (f, label, hint) in FORMATS { ui.radio_value(&mut self.format, f.to_string(), label).on_hover_text(hint); }
            });
            ui.checkbox(&mut self.hardware, if hw.is_empty() { "Include my GPU and memory".to_string() } else { format!("Include my GPU and memory ({})", hw) });
            kit::muted(ui, "The file holds the title, the table, the version and today's date. Never file paths, chats or your name.");
            ui.push_id(id, |ui| ui.horizontal(|ui| {
                go = kit::act(ui, Kind::Primary, "Save", busy);
                if button(ui, Kind::Ghost, None, "Close").clicked() { self.open = false; }
            }));
            if !self.saved.is_empty() { kit::muted(ui, &format!("Saved {} in the Lab's results folder.", self.saved)); }
            kit::error(ui, &self.error);
        });
        go
    }
}

/// The offer Bob shows when a start answers `{ needUnload, names }`. Returns Some(true) for "Unload and start",
/// Some(false) for "Not now".
pub fn unload_offer(ui: &mut Ui, names: &[String], what: &str) -> Option<bool> {
    let mut out = None;
    kit::card(ui, |ui| {
        ui.label(lightsmith_ui::widgets::strong("The chat model is loaded on the GPU", lightsmith_ui::tokens::BODY));
        kit::muted(ui, &format!("{} is loaded. {} needs the GPU, so the model is unloaded first; it loads again the next time you chat.", names.join(", "), what));
        ui.horizontal(|ui| {
            if button(ui, Kind::Primary, None, "Unload and start").clicked() { out = Some(true); }
            if button(ui, Kind::Ghost, None, "Not now").clicked() { out = Some(false); }
        });
    });
    out
}

/// The loaded model names from a `{ needUnload, names }` answer, or None when it started.
pub fn need_unload(v: &Value) -> Option<Vec<String>> {
    if kit::b(v, "needUnload") { Some(kit::strs(v, "names")) } else { None }
}

/// One token as a small framed chip: its text over its id. A partial token (part of a character) shows dimmed.
pub fn token_chip(ui: &mut Ui, text: &str, id: &str, partial: bool) {
    let t = lightsmith_ui::widgets::theme(ui);
    egui::Frame::new().fill(t.surface2).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(4, 2)).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(text).monospace().color(if partial { t.muted } else { t.text }));
                ui.label(egui::RichText::new(id).size(lightsmith_ui::tokens::CAPTION).color(t.muted));
            });
        }).response.on_hover_text(format!("Token {}{}", id, if partial { ", part of a character" } else { "" }));
}
