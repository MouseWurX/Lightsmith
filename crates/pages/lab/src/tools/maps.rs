//! Before and after maps (crates/brain/src/lab_maps.rs): the original model, the cut one and the healed one, expert by
//! expert, on one colour scale, saved as pictures for a model card. Made from the files alone; no model is loaded.
//! GET /api/lab/maps; POST /api/lab/maps/{make,stop,show,delete}.
use crate::kit::{self, Group, Net, Tool};
use egui::{ColorImage, TextureHandle, TextureOptions, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, heading, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The stages: their name in a call, their row and its line.
const STAGES: [(&str, &str, &str); 3] = [
    ("original", "Original", "The model before anything was taken out."),
    ("cut", "Cut, before the heal", "The same model with experts taken out."),
    ("healed", "Cut, after the heal", "Optional. A heal kept as an adapter has to be merged into the model first."),
];

#[derive(Default)]
pub struct Maps {
    pub view: Value,
    pub msg: String,
    /// Each stage's model: an id from the list, or a file's path.
    pub picked: [String; 3],
    pub keep: String,
    pub name: String,
    /// Strength instead of change, and the map whose deletion is being asked about.
    pub strength: bool,
    pub ask_delete: String,
    /// Pictures already read, by path (None: it couldn't be read).
    seen: HashMap<String, Option<TextureHandle>>,
}

/// A saved picture ready to draw, made smaller where a graphics driver takes none that wide.
fn read_picture(path: &str, most: usize) -> Option<ColorImage> {
    let img = image::load_from_memory_with_format(&std::fs::read(path).ok()?, image::ImageFormat::Png).ok()?.into_rgba8();
    let side = img.width().max(img.height()) as usize;
    let img = if side > most { image::imageops::thumbnail(&img, (img.width() as usize * most / side) as u32, (img.height() as usize * most / side) as u32) } else { img };
    Some(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

impl Maps {
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/maps"); }
    pub fn make(&mut self, net: &mut Net) {
        self.msg.clear();
        net.post("make", "/api/lab/maps/make", json!({ "original": self.picked[0], "cut": self.picked[1], "healed": self.picked[2], "keepFile": self.keep, "name": self.name }));
    }
    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/maps/stop", json!({})); }
    pub fn show_file(&mut self, net: &mut Net, id: &str, dark: bool) {
        self.msg.clear();
        net.post("show", "/api/lab/maps/show", json!({ "id": id, "what": self.what(), "dark": dark }));
    }
    pub fn delete(&mut self, net: &mut Net, id: &str) {
        self.msg.clear();
        self.ask_delete.clear();
        net.post("delete", "/api/lab/maps/delete", json!({ "id": id }));
    }
    fn what(&self) -> &'static str { if self.strength { "strength" } else { "change" } }

    fn picture(&mut self, ui: &mut Ui, path: &str) {
        let pic = self.seen.entry(path.to_string()).or_insert_with(|| read_picture(path, ui.input(|i| i.max_texture_side)).map(|i| ui.ctx().load_texture(format!("map-{path}"), i, TextureOptions::LINEAR)));
        match pic {
            Some(t) => {
                let (size, room) = (t.size_vec2(), ui.available_width());
                let w = room.min(size.x);
                ui.image((t.id(), egui::vec2(w, size.y * w / size.x)));
            }
            None => kit::error(ui, "The picture isn't there any more."),
        }
    }

    fn map(&mut self, ui: &mut Ui, net: &mut Net, m: &Value) {
        let id = kit::s(m, "id").to_string();
        kit::card(ui, |ui| {
            ui.label(widgets::strong(kit::s(m, "name"), BODY));
            for w in kit::strs(m, "words") { ui.label(w); }
            let dark = ui.visuals().dark_mode;
            let file = kit::arr(m, "pictures").iter().find(|p| kit::s(p, "what") == self.what() && kit::b(p, "dark") == dark).map(|p| kit::s(p, "file").to_string());
            if let Some(f) = file { self.picture(ui, &f); }
            ui.horizontal_wrapped(|ui| {
                if button(ui, Kind::Secondary, None, "Show light picture in its folder").clicked() { self.show_file(net, &id, false); }
                if button(ui, Kind::Secondary, None, "Show dark picture in its folder").clicked() { self.show_file(net, &id, true); }
                if self.ask_delete == id {
                    ui.label("Delete this map and its pictures? The models stay.");
                    if button(ui, Kind::Danger, None, "Delete map").clicked() { self.delete(net, &id); }
                    if button(ui, Kind::Ghost, None, "Keep it").clicked() { self.ask_delete.clear(); }
                } else if button(ui, Kind::Ghost, None, "Delete").clicked() {
                    self.ask_delete = id.clone();
                }
            });
        });
    }
}

impl Tool for Maps {
    fn id(&self) -> &'static str { "maps" }
    fn title(&self) -> &'static str { "Before and after maps" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "chart" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => {
                self.msg = if kit::s(&v, "failed").is_empty() { std::mem::take(&mut self.msg) } else { kit::s(&v, "failed").to_string() };
                self.view = v;
            }
            ("pick-0" | "pick-1" | "pick-2", Ok(v)) => {
                let f = kit::s(&v, "file");
                if !f.is_empty() { self.picked[tag[5..].parse::<usize>().unwrap()] = f.to_string(); }
            }
            ("make" | "delete" | "stop", Ok(_)) => self.reload(net),
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if kit::s(ev, "type") == "lab-maps" { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::muted(ui, "For a model made of experts that had some taken out. See which experts are gone, how far the ones that stayed moved, and what the heal changed, as pictures for a model card in light and dark. The files are read and never changed; no model is loaded and no graphics card is used.");
        kit::muted(ui, "Use the BF16 GGUF files, before packing: in small packed files, rounding looks like change. On full-size models this is unproven in our lab, as we have yet to test.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let list: Vec<(String, String)> = kit::arr(&self.view, "models").iter().map(|m| (kit::s(m, "id").to_string(), format!("{} ({} experts, {})", kit::s(m, "name"), kit::num_text(&m["experts"]), kit::s(m, "type")))).collect();
        for (i, (key, label, line)) in STAGES.iter().enumerate() {
            let mut items = vec![(String::new(), "None".to_string())];
            items.extend(list.iter().cloned());
            // A file from outside the list shows by its name.
            let p = &self.picked[i];
            if !p.is_empty() && !list.iter().any(|x| x.0 == *p) { items.push((p.clone(), p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())); }
            widgets::setting_row(ui, label, line, |ui| {
                kit::pick(ui, &format!("maps-{key}"), &mut self.picked[i], &items, "Pick one");
                if kit::act(ui, Kind::Secondary, "Choose a file", net.busy(&format!("pick-{i}"))) { net.post(&format!("pick-{i}"), "/api/own-models/pick", json!({ "kind": "gguf" })); }
            });
        }
        widgets::setting_row(ui, "Name on the picture", "Optional.", |ui| ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(80).desired_width(280.0)));
        kit::fold(ui, "maps-keep", "Keep list", |ui| {
            kit::muted(ui, "The list of experts the cut kept. It is found by itself beside the cut model, or worked out from the weights. Give its path only if you are told it can't be.");
            ui.add(egui::TextEdit::singleline(&mut self.keep).desired_width(420.0).hint_text("path of a keep.json file"));
        });
        let making = self.view["making"].clone();
        let ready = !self.picked[0].is_empty() && !(self.picked[1].is_empty() && self.picked[2].is_empty()) && making.is_null();
        if making.is_object() {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    kit::state_badge(ui, "running");
                    ui.label(format!("{}: {}%", kit::s(&making, "name"), (kit::n(&making, "progress") * 100.0).round()));
                    if kit::act(ui, Kind::Danger, "Stop", net.busy("stop")) { self.stop(net); }
                });
                kit::progress(ui, kit::n(&making, "progress"));
            });
        } else {
            ui.add_enabled_ui(ready, |ui| if kit::act(ui, Kind::Primary, "Make the maps", net.busy("make")) { self.make(net); });
        }
        kit::error(ui, &self.msg);
        let maps = kit::arr(&self.view, "maps").to_vec();
        if maps.is_empty() { return; }
        ui.add_space(SPACE[1]);
        heading(ui, "Maps");
        widgets::setting_row(ui, "Show how strong each expert is", "Instead of how far it moved.", |ui| widgets::switch(ui, &mut self.strength));
        for m in &maps { self.map(ui, net, m); }
    }
}
