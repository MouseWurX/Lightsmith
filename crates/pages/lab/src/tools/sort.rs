//! Sort into knowledge: files unsorted facts (a facts pack, Bob's included, or a folder of loose facts) into
//! Lightwell's topic tree with a brain on this computer, merging duplicates and flagging conflicts.
//! GET /api/lab/sort; POST /api/lab/sort and /api/lab/sort/control (crates/brain/src/lightwell_sort.rs).
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::widgets::{button, heading, Kind};
use serde_json::{json, Value};

#[derive(Default)]
pub struct Sort {
    /// `{ packs: [{id, name}], brains: [{id, name}], job: {state, says}, live: [{thing, path, new}], report, paused }`.
    pub info: Value,
    pub pack: String,
    pub folder: String,
    pub name: String,
    pub brain: String,
    pub msg: String,
    /// When the view was last asked (egui seconds), so a running sort is followed every 2 seconds.
    pub last: f64,
}

impl Sort {
    fn refresh(&mut self, net: &mut Net) { net.get("view", "/api/lab/sort"); }
    fn running(&self) -> bool { self.info["job"]["state"] == "busy" }
    fn control(&mut self, net: &mut Net, what: &str) { net.post("control", "/api/lab/sort/control", json!({ "do": what })); }
}

impl Tool for Sort {
    fn id(&self) -> &'static str { "sort" }
    fn title(&self) -> &'static str { "Sort into knowledge" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "books" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => self.info = v,
            ("start", Ok(v)) if v["ok"] == json!(false) => self.msg = kit::strs(&v, "problems").join(" "),
            ("start", Ok(_)) | ("control", Ok(_)) => { self.msg.clear(); self.refresh(net); }
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::title(ui, "Sort into knowledge", "Files facts that aren't sorted yet into Lightwell's topic tree (Topic > Category > Subcategory > Section). Duplicates become one fact that keeps every source; facts that disagree are kept and flagged for review. A brain on this computer does the filing. Nothing is sent.");
        let now = ui.ctx().input(|i| i.time);
        if self.running() && now - self.last > 2.0 && !net.busy("view") { self.last = now; self.refresh(net); }
        if self.running() { ui.ctx().request_repaint_after(std::time::Duration::from_secs(2)); }

        heading(ui, "What to sort");
        let packs = kit::pairs(kit::arr(&self.info, "packs"));
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("A facts pack");
                kit::pick(ui, "sort-pack", &mut self.pack, &[vec![(String::new(), "None".to_string())], packs].concat(), "None");
            });
            ui.horizontal(|ui| {
                ui.label("Or a folder of facts");
                ui.add(egui::TextEdit::singleline(&mut self.folder).hint_text("Folder path").desired_width(280.0));
            });
            kit::muted(ui, "A pack from Digest into knowledge (here or in Bob), or a folder of .jsonl lines with thing, property and value, or text lines like \"Water: boiling point = 100 C\".");
            ui.horizontal(|ui| {
                ui.label("Sorted pack name");
                ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Blank: \"<input> sorted\"").desired_width(240.0));
            });
            let brains = kit::pairs(kit::arr(&self.info, "brains"));
            if brains.is_empty() { kit::muted(ui, "No brain on this computer yet. Get one in Models first."); }
            else {
                ui.horizontal(|ui| { ui.label("Sort with"); kit::pick(ui, "sort-brain", &mut self.brain, &brains, "Your main brain"); });
            }
        });

        let state = kit::s(&self.info["job"], "state").to_string();
        let paused = kit::b(&self.info, "paused");
        ui.horizontal_wrapped(|ui| {
            if !self.running() && kit::act(ui, Kind::Primary, if state == "stopped" { "Resume sorting" } else { "Start sorting" }, net.busy("start")) {
                let body = if self.pack.is_empty() { json!({ "folder": self.folder.trim(), "name": self.name.trim(), "model": self.brain }) } else { json!({ "pack": self.pack, "name": self.name.trim(), "model": self.brain }) };
                net.post("start", "/api/lab/sort", body);
            }
            if self.running() && !paused && button(ui, Kind::Secondary, None, "Pause").clicked() { self.control(net, "pause"); }
            if self.running() && paused && button(ui, Kind::Secondary, None, "Resume").clicked() { self.control(net, "resume"); }
            if self.running() && button(ui, Kind::Ghost, None, "Stop").clicked() { self.control(net, "stop"); }
        });
        if !state.is_empty() {
            ui.horizontal(|ui| { kit::state_badge(ui, if paused && self.running() { "paused" } else { &state }); ui.label(kit::s(&self.info["job"], "says")); });
        }
        kit::error(ui, &self.msg);

        let live = kit::arr(&self.info, "live");
        if !live.is_empty() {
            heading(ui, "Where things land");
            kit::card(ui, |ui| {
                for x in live.iter().take(20) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(kit::s(x, "thing"));
                        kit::muted(ui, &format!("{}{}", kit::s(x, "path"), if kit::b(x, "new") { "  (new node)" } else { "" }));
                    });
                }
            });
        }
        let rep = &self.info["report"];
        if rep.is_object() {
            heading(ui, "Report");
            kit::card(ui, |ui| {
                ui.label(format!("{} facts in, {} duplicates merged, {} facts kept, {} things filed, {} new nodes, {} conflicts flagged, {} unsorted.",
                    kit::num_text(&rep["factsIn"]), kit::num_text(&rep["duplicatesMerged"]), kit::num_text(&rep["facts"]), kit::num_text(&rep["things"]), kit::num_text(&rep["newNodes"]), kit::num_text(&rep["conflicts"]), kit::num_text(&rep["unsorted"])));
                for w in kit::arr(rep, "where") { kit::muted(ui, &format!("{}: {} facts", kit::s(w, "path"), kit::num_text(&w["facts"]))); }
                let skipped = kit::strs(rep, "skipped");
                if !skipped.is_empty() { kit::muted(ui, &format!("Skipped: {}", skipped.join("; "))); }
            });
        }
        if !self.running() && button(ui, Kind::Ghost, None, "Check again").clicked() { self.refresh(net); }
    }
}
