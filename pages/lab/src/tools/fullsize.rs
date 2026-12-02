//! Full-size import: Bob's "Bring in a full-size brain" box (public/lab-fullsize.js, src/lab-fullsize.js). Downloads are
//! quantized files; the Lab's methods start from the full-precision copy (F16 or BF16). Takes a Hugging Face repo or
//! link, a link to a .gguf, or a file on this computer, and adds it to the Lab's full-size folder and the model list.
//! Download progress arrives as `lab-full` events and in `lab.full`.
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};

#[derive(Default)]
pub struct FullSize {
    /// What the person typed: owner/name, a link, or a path.
    pub input: String,
    /// The answer to Look (`{ ok, kind, name, path, license, gated, note, warn, files: [{ file, gb, fits, note }] }`).
    pub look: Value,
    /// The download's state from the last event or Download answer (`{ name, state, doneGB, gb, part, parts, error, note, added }`).
    pub dl: Value,
    pub msg: String,
}

impl FullSize {
    /// Look (POST /api/lab/full/look).
    pub fn look_up(&mut self, net: &mut Net) {
        self.msg.clear(); self.look = Value::Null;
        net.post("look", "/api/lab/full/look", json!({ "input": self.input }));
    }
    /// Download one file the look found (POST /api/lab/full/get).
    pub fn get(&mut self, net: &mut Net, file: &str) {
        self.msg.clear();
        net.post("get", "/api/lab/full/get", json!({ "input": self.input, "file": file }));
    }
    /// Stop the download (POST /api/lab/full/stop).
    pub fn stop(&mut self, net: &mut Net) { self.msg.clear(); net.post("stop", "/api/lab/full/stop", json!({})); }
    /// Add a local file to the model list (POST /api/lab/full/add).
    pub fn add(&mut self, net: &mut Net, file: &str) { self.msg.clear(); net.post("add", "/api/lab/full/add", json!({ "file": file })); }
    /// Pick a file with the brain's file picker (POST /api/own-models/pick), then look at it.
    pub fn pick_file(&mut self, net: &mut Net) { self.msg.clear(); net.post("pick", "/api/own-models/pick", json!({ "kind": "gguf" })); }

    fn progress(&mut self, ui: &mut Ui, net: &mut Net, dl: &Value) {
        if !dl.is_object() { return; }
        let name = kit::s(dl, "name");
        kit::card(ui, |ui| match kit::s(dl, "state") {
            "joining" => { ui.horizontal(|ui| { kit::state_badge(ui, "running"); ui.label(format!("{}: all {} parts are here. Joining them into one file.", name, kit::num_text(&dl["parts"]))); }); }
            "downloading" => {
                ui.horizontal(|ui| {
                    kit::state_badge(ui, "running");
                    let total = if kit::n(dl, "gb") > 0.0 { kit::num_text(&dl["gb"]) } else { "?".into() };
                    let part = if kit::n(dl, "parts") > 1.0 { format!(" (part {} of {})", kit::num_text(&dl["part"]), kit::num_text(&dl["parts"])) } else { String::new() };
                    ui.label(format!("{}: {} of {} GB{}", name, kit::num_text(&dl["doneGB"]), total, part));
                    if kit::act(ui, Kind::Danger, "Stop", net.busy("stop")) { self.stop(net); }
                });
                if kit::n(dl, "gb") > 0.0 { kit::progress(ui, kit::n(dl, "doneGB") / kit::n(dl, "gb")); }
            }
            "done" => {
                ui.horizontal(|ui| { kit::state_badge(ui, "done"); ui.label(format!("{} is here and in your model list{}. Choose it in the Lab's tools.", name, { let a = kit::s(&dl["added"], "name"); if a.is_empty() { String::new() } else { format!(" as {}", a) } })); });
                let n = kit::s(dl, "note"); if !n.is_empty() { kit::muted(ui, n); }
            }
            st => { ui.horizontal(|ui| { kit::state_badge(ui, if st == "stopped" { "stopped" } else { "failed" }); kit::error(ui, &format!("{}: {}", name, if kit::s(dl, "error").is_empty() { st } else { kit::s(dl, "error") })); }); }
        });
    }
}

impl Tool for FullSize {
    fn id(&self) -> &'static str { "fullsize" }
    fn title(&self) -> &'static str { "Full-size import" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "download" }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "look" => match r { Ok(v) => self.look = v, Err(e) => { self.look = Value::Null; self.msg = e; } },
            "get" => match r { Ok(v) => { if v.is_object() { self.dl = v; } net.reload_lab = true; } Err(e) => self.msg = e },
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            "add" => match r {
                Ok(v) => {
                    self.look = Value::Null;
                    let name = kit::s(&v["added"], "name");
                    self.msg = if kit::b(&v, "already") { format!("{} was already in your model list.", name) }
                        else if kit::n(&v, "joined") > 0.0 { format!("Joined its {} parts into one file in the Lab's full-size folder and added it to your model list.", kit::num_text(&v["joined"])) }
                        else if !kit::s(&v, "note").is_empty() { kit::s(&v, "note").to_string() }
                        else { format!("Added {} to your model list.", name) };
                    net.reload_lab = true;
                }
                Err(e) => self.msg = e,
            },
            "pick" => match r {
                Ok(v) => { let f = kit::s(&v, "file").to_string(); if !f.is_empty() { self.input = f; self.look_up(net); } }
                Err(e) => self.msg = e,
            },
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if kit::s(ev, "type") != "lab-full" { return; }
        self.dl = ev.get("full").cloned().unwrap_or(Value::Null);
        if matches!(kit::s(&self.dl, "state"), "done" | "failed") { net.reload_lab = true; }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, "Downloaded models are quantized (Q4_K_M and similar); the Lab's methods start from the full-precision copy (F16 or BF16). Enter a Hugging Face repo such as unsloth/Qwen3-1.7B-GGUF, a link to a .gguf file, or the path of a file on this computer. It goes into the Lab's full-size folder and your model list. Nothing is uploaded.");
        let dir = kit::s(lab, "fullDir"); if !dir.is_empty() { kit::muted(ui, &format!("Full-size folder: {}", dir)); }
        let busy = net.busy("look") || net.busy("get") || net.busy("pick");
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.input).char_limit(400).desired_width(380.0).hint_text("owner/name, a link, or a path to a .gguf"));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if kit::act(ui, Kind::Primary, if net.busy("look") { "Looking..." } else { "Look" }, busy) || (enter && !busy) { self.look_up(net); }
            if kit::act(ui, Kind::Secondary, "Choose a file", busy) { self.pick_file(net); }
        });
        kit::error(ui, &self.msg);
        let dl = if self.dl.is_object() { self.dl.clone() } else { lab.get("full").cloned().unwrap_or(Value::Null) };
        let downloading = kit::s(&dl, "state") == "downloading";
        if self.look.is_object() {
            let lk = self.look.clone();
            kit::card(ui, |ui| {
                let name = kit::s(&lk, "name"); if !name.is_empty() { ui.label(widgets::strong(name, lightsmith_ui::tokens::BODY)); }
                let lic = kit::s(&lk, "license");
                if !lic.is_empty() { kit::muted(ui, &format!("License: {}.{}", lic, if kit::b(&lk, "gated") { " Gated: accept its terms on its page first." } else { "" })); }
                else if !kit::s(&lk, "note").is_empty() { kit::muted(ui, kit::s(&lk, "note")); }
                if !kit::s(&lk, "warn").is_empty() { kit::muted(ui, kit::s(&lk, "warn")); }
                let local = kit::s(&lk, "kind") == "file";
                for f in kit::arr(&lk, "files") {
                    let file = kit::s(f, "file").to_string();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{}, {} GB.", file, kit::num_text(&f["gb"])));
                        kit::muted(ui, kit::s(f, "fits"));
                        if local {
                            if kit::act(ui, Kind::Secondary, "Add to model list", net.busy("add")) { let p = kit::s(&lk, "path").to_string(); self.add(net, &p); }
                        } else if kit::act(ui, Kind::Secondary, "Download", busy || downloading) { self.get(net, &file); }
                    });
                    let note = kit::s(f, "note"); if !note.is_empty() { ui.indent(file.as_str(), |ui| kit::muted(ui, note)); }
                }
            });
        }
        self.progress(ui, net, &dl);
    }
}
