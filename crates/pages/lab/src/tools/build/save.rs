//! Saving a result table (Bob's public/lab-save.js): Markdown, CSV or JSON in the Lab's results folder, through
//! POST /api/lab/save. Only the title, column names, cells and an optional hardware line are sent, never paths or names.
//! Any Lab tool can use it: keep a [`SavePanel`] per result, draw it with [`show`], send [`body`], and fold the answer
//! in with [`SavePanel::reply`].
use crate::kit;
use egui::Ui;
use lightsmith_ui::widgets::Kind;
use serde_json::{json, Value};

/// Bob also offers a picture (PNG drawn in the page); Lightsmith has no image encoder, so it offers the text formats.
pub const FORMATS: [(&str, &str, &str); 3] = [
    ("md", "Markdown", "A table you can paste into a message."),
    ("csv", "CSV", "For Excel, Numbers or Sheets."),
    ("json", "JSON", "For programs."),
];

/// One result table to save.
#[derive(Clone, Debug, Default)]
pub struct Table { pub title: String, pub head: Vec<String>, pub rows: Vec<Vec<Value>>, pub note: String }

#[derive(Clone, Debug)]
pub struct SavePanel { pub open: bool, pub format: String, pub hardware: bool, pub saved: String, pub error: String }

impl Default for SavePanel { fn default() -> Self { SavePanel { open: false, format: "md".into(), hardware: false, saved: String::new(), error: String::new() } } }

impl SavePanel {
    pub fn reply(&mut self, r: Result<Value, String>) {
        match kit::settle(r) { Ok(v) => { self.saved = kit::s(&v, "file").to_string(); self.error.clear(); } Err(e) => { self.error = e; self.saved.clear(); } }
    }
}

/// The body of POST /api/lab/save for `t` with the panel's choices.
pub fn body(t: &Table, p: &SavePanel) -> Value {
    json!({ "title": t.title, "head": t.head, "rows": t.rows, "note": t.note, "format": p.format, "hardware": p.hardware })
}

/// Draws the Save control for one result. Returns true when Save is pressed. `hw` is the hardware line (`lab.hardware`).
pub fn show(ui: &mut Ui, id: &str, p: &mut SavePanel, hw: &str, busy: bool) -> bool {
    if !p.open {
        if kit::act(ui, Kind::Ghost, "Save result", false) { p.open = true; p.saved.clear(); p.error.clear(); }
        return false;
    }
    let mut go = false;
    kit::card(ui, |ui| {
        ui.label("Save this result");
        for (f, label, hint) in FORMATS {
            ui.horizontal(|ui| {
                if ui.radio(p.format == f, label).clicked() { p.format = f.to_string(); }
                kit::muted(ui, hint);
            });
        }
        ui.checkbox(&mut p.hardware, "Include GPU and memory");
        if !hw.is_empty() { kit::muted(ui, &format!("Adds \"{}\". Scores mean less without it.", hw)); }
        kit::muted(ui, "The file holds the title, the table, the version and today's date. Never file paths, chats or names.");
        ui.horizontal(|ui| {
            ui.push_id(id, |ui| {
                if kit::act(ui, Kind::Primary, "Save", busy) { go = true; }
                if kit::act(ui, Kind::Ghost, "Close", false) { p.open = false; }
            });
        });
        if !p.saved.is_empty() { kit::muted(ui, &format!("Saved {} in the Lab's results folder.", p.saved)); }
        kit::error(ui, &p.error);
    });
    go
}
