//! Diffusion language models (Bob's public/lab-diffusion.js): pick a diffusion model (Dream, LLaDA, RND1), prompt it,
//! and watch the whole answer fill in over its denoising steps. GET /api/lab/diffusion; POST /api/lab/diffusion/try and
//! /api/lab/diffusion/stop; live frames arrive as the brain's `lab-diffusion` event.
use crate::kit::{self, Group, Net, Tool};
use crate::tools::overview::parts::{need_unload, unload_offer};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, Kind};
use serde_json::{json, Value};

pub struct Diffusion {
    /// `{ tool, toolWhy, brains, steps, lengths, now }`.
    pub view: Value,
    pub from: String,
    pub prompt: String,
    pub steps: i64,
    pub length: i64,
    pub msg: String,
    pub ask_unload: Option<Vec<String>>,
}

impl Default for Diffusion {
    fn default() -> Self { Diffusion { view: Value::Null, from: String::new(), prompt: "Write a short poem about a cat who learns to code.".into(), steps: 64, length: 256, msg: String::new(), ask_unload: None } }
}

impl Diffusion {
    pub fn refresh(&mut self, net: &mut Net) { net.get("view", "/api/lab/diffusion"); }
    /// Write it (POST /api/lab/diffusion/try). `unload` answers the "unload the chat model first" offer.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("try", "/api/lab/diffusion/try", json!({ "brain": self.from, "prompt": self.prompt, "steps": self.steps, "length": self.length, "unload": unload }));
    }
    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/diffusion/stop", json!({})); }
    fn running(&self) -> bool { kit::s(&self.view["now"], "state") == "running" }

    fn now(&mut self, ui: &mut Ui, net: &mut Net) {
        let n = self.view["now"].clone();
        if !n.is_object() { return; }
        let state = kit::s(&n, "state");
        let of = kit::n(&n, "of");
        let head = match state {
            "running" => format!("Step {} of {}", kit::num_text(&n["step"]), kit::num_text(&n["of"])),
            "done" => format!("Done in {} s, {} steps", kit::num_text(&n["seconds"]), kit::num_text(&n["of"])),
            s => if kit::s(&n, "error").is_empty() { s.to_string() } else { kit::s(&n, "error").to_string() },
        };
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| { ui.label(widgets::strong(kit::s(&n, "brain"), BODY)); kit::state_badge(ui, state); kit::muted(ui, &head); });
            if state == "running" {
                kit::progress(ui, if of > 0.0 { kit::n(&n, "step") / of } else { 0.0 });
                if kit::act(ui, Kind::Secondary, "Stop", net.busy("stop")) { self.stop(net); }
            }
            kit::muted(ui, &format!("Prompt: {}", kit::s(&n, "prompt")));
            let text = kit::s(&n, "text");
            kit::mono(ui, if text.is_empty() && state == "running" { "..." } else { text });
            if state == "running" { kit::muted(ui, "The gaps are masked tokens not filled in yet. Each step unmasks the ones the model is most confident about."); }
        });
    }
}

impl Tool for Diffusion {
    fn id(&self) -> &'static str { "diffusion" }
    fn title(&self) -> &'static str { "Diffusion language models" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "palette" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => { self.view = v; self.msg.clear(); }
            ("try", Ok(v)) => {
                self.ask_unload = need_unload(&v);
                if v["started"].is_object() { if let Some(m) = self.view.as_object_mut() { m.insert("now".into(), v["started"].clone()); } net.reload_lab = true; }
            }
            ("stop", Ok(_)) => net.reload_lab = true,
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }
    fn event(&mut self, ev: &Value, _net: &mut Net) {
        if kit::s(ev, "type") == "lab-diffusion" { if let Some(m) = self.view.as_object_mut() { m.insert("now".into(), ev["now"].clone()); } }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::title(ui, "Diffusion language models", "Most models write one token at a time. Masked diffusion models (Dream, LLaDA, RND1) fill in the whole answer at once over several denoising steps: more steps are slower but better. The chat cannot run them, so they run here.");
        if self.view.is_null() { kit::muted(ui, if net.busy("view") { "Looking for diffusion models..." } else { "" }); kit::error(ui, &self.msg); return; }
        let v = self.view.clone();
        let has_tool = kit::b(&v, "tool");
        if !has_tool { ui.label(widgets::strong(kit::s(&v, "toolWhy"), SMALL)); }
        let brains = kit::arr(&v, "brains");
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Model", SMALL));
            if brains.is_empty() {
                kit::muted(ui, "No diffusion models here yet. Get one as a GGUF (search Hugging Face for Dream or LLaDA GGUF), then add it with Add your own model in Settings > Models, or with Full-size import.");
                if button(ui, Kind::Ghost, None, "Open Settings > Models").clicked() { net.cx.go_to = Some("settings"); }
                if button(ui, Kind::Ghost, None, "Open Full-size import").clicked() { net.open = Some("fullsize"); }
            }
            for b in brains {
                let id = kit::s(b, "id").to_string();
                let size = b.get("sizeGB").filter(|x| !x.is_null()).map(kit::num_text).unwrap_or_else(|| "?".into());
                ui.radio_value(&mut self.from, id, format!("{}  ({} GB, {})", kit::s(b, "name"), size, kit::s(b, "arch")));
            }
        });
        ui.label("Prompt");
        ui.add(egui::TextEdit::multiline(&mut self.prompt).desired_rows(3).char_limit(2000).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.label("Steps");
            let steps: Vec<(String, String)> = kit::arr(&v, "steps").iter().map(|s| (kit::num_text(s), kit::num_text(s))).collect();
            let mut cur = self.steps.to_string(); let shown = cur.clone();
            if kit::pick(ui, "df-steps", &mut cur, &steps, &shown) { self.steps = cur.parse().unwrap_or(self.steps); }
            ui.add_space(SPACE[2]);
            ui.label("Length");
            let lens: Vec<(String, String)> = kit::arr(&v, "lengths").iter().map(|s| (kit::num_text(s), format!("about {} tokens", kit::num_text(s)))).collect();
            let mut cur = self.length.to_string(); let shown = cur.clone();
            if kit::pick(ui, "df-len", &mut cur, &lens, &shown) { self.length = cur.parse().unwrap_or(self.length); }
        });
        if let Some(names) = self.ask_unload.clone() {
            match unload_offer(ui, &names, "The diffusion model") { Some(true) => { self.ask_unload = None; self.start(net, true); } Some(false) => self.ask_unload = None, None => {} }
        }
        let running = self.running();
        if kit::act(ui, Kind::Primary, if running { "Writing..." } else { "Write it" }, self.from.is_empty() || !has_tool || running || net.busy("try")) { self.start(net, false); }
        kit::error(ui, &self.msg);
        self.now(ui, net);
    }
}
