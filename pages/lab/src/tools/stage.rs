//! Release staging: gets the picked models ready to upload. One folder per version, each with the model file (or
//! its standard split parts) and its own README card; the pedigree written inside each file; the Hugging Face card
//! and checksums at the top. GET /api/lab/stage lists staged releases; POST /api/lab/stage starts one. Uploading is
//! a separate step.
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use serde_json::{json, Value};

#[derive(Default)]
pub struct Stage {
    pub releases: Vec<Value>,
    pub picked: Vec<String>,
    pub name: String,
    pub repo: String,
    pub by: String,
    pub settings: String,
    pub msg: String,
}

fn state_word(s: &str) -> (Status, &'static str) {
    match s {
        "running" => (Status::Busy, "Staging"),
        "done" => (Status::Ok, "Ready to upload"),
        "failed" => (Status::Bad, "Failed"),
        _ => (Status::Off, "Unknown"),
    }
}

/// Size in GB with one decimal.
pub fn gb(b: &Value) -> String { format!("{:.1} GB", b.as_f64().unwrap_or(0.0) / 1e9) }

impl Stage {
    pub fn refresh(&mut self, net: &mut Net) { net.get("list", "/api/lab/stage"); }
    /// The body Stage sends.
    pub fn body(&self) -> Value {
        json!({ "brains": self.picked, "name": self.name.trim(), "repo": self.repo.trim(), "by": self.by.trim(), "settings": self.settings })
    }
    pub fn start(&mut self, net: &mut Net) { self.msg.clear(); let b = self.body(); net.post("start", "/api/lab/stage", b); }

    fn release(ui: &mut Ui, r: &Value) {
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(kit::s(r, "release"), BODY));
                let (st, word) = state_word(kit::s(r, "state"));
                badge(ui, st, word);
                if kit::s(r, "state") == "running" { kit::muted(ui, &format!("{}%", kit::num_text(&r["progress"]))); }
            });
            if !kit::s(r, "where").is_empty() { kit::muted(ui, &format!("Folder: {}", kit::s(r, "where"))); }
            if !kit::s(r, "repo").is_empty() { kit::muted(ui, &format!("For https://huggingface.co/{}", kit::s(r, "repo"))); }
            kit::error(ui, kit::s(r, "message"));
            let versions = kit::arr(r, "versions");
            if !versions.is_empty() {
                egui::Grid::new(format!("stage-{}", kit::s(r, "folder"))).striped(true).num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                    for h in ["Version", "File", "Holds", "Size"] { ui.label(widgets::strong(h, SMALL)); }
                    ui.end_row();
                    for v in versions {
                        for f in kit::arr(v, "files") {
                            ui.label(kit::s(v, "folder"));
                            ui.label(kit::s(f, "file"));
                            ui.label(kit::s(f, "holds")).on_hover_text(kit::s(f, "runs"));
                            ui.label(gb(&f["bytes"]));
                            ui.end_row();
                        }
                    }
                });
                kit::fold(ui, &format!("stage-top-{}", kit::s(r, "folder")), "Hugging Face card (README.md)", |ui| kit::mono(ui, kit::s(r, "readme")));
                if let Some(cards) = r["cards"].as_object() {
                    for (folder, text) in cards {
                        kit::fold(ui, &format!("stage-card-{}-{folder}", kit::s(r, "folder")), &format!("{folder} card ({folder}/README.md)"), |ui| kit::mono(ui, text.as_str().unwrap_or("")));
                    }
                }
            }
        });
    }
}

impl Tool for Stage {
    fn id(&self) -> &'static str { "stage" }
    fn title(&self) -> &'static str { "Release staging" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "box" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match tag {
            "list" => match kit::settle(r) { Ok(v) => self.releases = kit::arr(&v, "releases").to_vec(), Err(e) => self.msg = e },
            "start" => { if let Err(e) = kit::settle(r) { self.msg = e; } self.refresh(net); }
            _ => {}
        }
    }
    fn event(&mut self, ev: &Value, net: &mut Net) {
        if kit::s(ev, "type") == "lab-stage" && !net.busy("list") { self.refresh(net); }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::title(ui, "Release staging", "Gets models ready to upload. Each version gets its own folder with the model file and a README: pedigree, how it was quantized, recommended settings, what it needs to run, which engines run it, and benchmarks. The pedigree is also written inside each file. Your original files are only read. Uploading is a separate step.");
        kit::error(ui, &self.msg);
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Models", SMALL));
            let brains = kit::brains(lab);
            if brains.is_empty() { kit::muted(ui, "No models in the Lab yet."); } else { kit::checks(ui, &brains, &mut self.picked); }
            egui::Grid::new("stage-form").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Release name"); ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Coder 4B GGUF").char_limit(80)); ui.end_row();
                ui.label("Hugging Face repo"); ui.add(egui::TextEdit::singleline(&mut self.repo).hint_text("owner/name (optional)").char_limit(200)); ui.end_row();
                ui.label("Prepared by"); ui.add(egui::TextEdit::singleline(&mut self.by).hint_text("your Hugging Face name (optional)").char_limit(80)); ui.end_row();
                ui.label("Recommended settings"); ui.add(egui::TextEdit::multiline(&mut self.settings).hint_text("One per line, for example: temperature 0.6").desired_rows(3)); ui.end_row();
            });
            let running = self.releases.iter().any(|r| kit::s(r, "state") == "running");
            let ready = !self.picked.is_empty() && !self.name.trim().is_empty();
            if ui.add_enabled_ui(ready, |ui| kit::act(ui, Kind::Primary, "Stage release", running || net.busy("start"))).inner { self.start(net); }
            kit::muted(ui, "A version over 200 GB is written as standard split parts: the word table alone, then whole layers, then the output layer.");
        });
        ui.add_space(SPACE[2]);
        if self.releases.is_empty() { kit::muted(ui, "No staged releases yet."); }
        for r in &self.releases { Self::release(ui, r); ui.add_space(SPACE[0]); }
        if kit::act(ui, Kind::Ghost, "Refresh", net.busy("list")) { self.refresh(net); }
    }
}
