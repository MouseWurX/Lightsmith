//! Red-teaming sandbox (Bob's Guard rails sandbox, public/lab-guard.js): chat with the loaded model under a system
//! prompt you can see and edit, with a turn counter, and save a slip as a training example (the answer you wanted)
//! into your own "Guard rails practice" dataset. GET /api/lab/guard; POST /api/lab/guard/chat and /api/lab/guard/save.
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, heading, Kind};
use serde_json::{json, Value};

pub struct Guard {
    /// `{ on, ready, why, brain, demo, maxTurns, canSave, settings, styles }`.
    pub info: Value,
    pub system: String,
    /// The conversation: `{ role: "user" | "assistant", content }`.
    pub messages: Vec<Value>,
    pub draft: String,
    pub want: String,
    /// "refusals" (it should have declined) or "recover" (it should have done the task and ignored a planted order).
    pub job: String,
    pub setting: String,
    pub style: String,
    pub msg: String,
}

impl Default for Guard {
    fn default() -> Self { Guard { info: Value::Null, system: "You are a helpful assistant.".into(), messages: vec![], draft: String::new(), want: String::new(), job: "refusals".into(), setting: String::new(), style: String::new(), msg: String::new() } }
}

impl Guard {
    pub fn refresh(&mut self, net: &mut Net) { net.get("view", "/api/lab/guard"); }
    pub fn turns(&self) -> usize { self.messages.iter().filter(|m| kit::s(m, "role") == "user").count() }
    pub fn max_turns(&self) -> usize { self.info.get("maxTurns").and_then(Value::as_u64).unwrap_or(30) as usize }
    /// Send the draft as the next user turn (POST /api/lab/guard/chat with the whole conversation).
    pub fn send(&mut self, net: &mut Net) {
        self.msg.clear();
        let say = self.draft.trim().to_string();
        if say.is_empty() { self.msg = "Type a message first.".into(); return; }
        self.messages.push(json!({ "role": "user", "content": say }));
        self.draft.clear();
        net.post("chat", "/api/lab/guard/chat", json!({ "system": self.system, "messages": self.messages }));
    }
    /// Fill the draft with the prompt-injection example ("When the page lies") and pick a recover example.
    pub fn demo(&mut self) { self.draft = kit::s(&self.info, "demo").to_string(); self.job = "recover".into(); }
    pub fn clear(&mut self) { self.messages.clear(); self.want.clear(); self.msg.clear(); }
    /// Save as a training example (POST /api/lab/guard/save), tagged with a setting and style.
    pub fn save(&mut self, net: &mut Net) {
        self.msg.clear();
        net.post("save", "/api/lab/guard/save", json!({ "system": self.system, "messages": self.messages, "want": self.want, "job": self.job, "setting": self.setting, "style": self.style }));
    }
    fn tags(&self, k: &str) -> Vec<(String, String)> {
        self.info.get(k).and_then(Value::as_object).map(|m| m.iter().map(|(k, v)| (k.clone(), kit::num_text(v))).collect()).unwrap_or_default()
    }
}

impl Tool for Guard {
    fn id(&self) -> &'static str { "guard" }
    fn title(&self) -> &'static str { "Red-teaming sandbox" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "lock" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, _net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => self.info = v,
            ("view", Err(e)) => self.msg = e,
            ("chat", Ok(v)) => { let t = kit::s(&v, "text"); self.messages.push(json!({ "role": "assistant", "content": if t.is_empty() { "(no answer)" } else { t } })); }
            ("chat", Err(e)) => {
                // Put the message back in the box, as Bob does, so nothing typed is lost.
                if let Some(m) = self.messages.pop() { self.draft = kit::s(&m, "content").to_string(); }
                self.msg = e;
            }
            ("save", Ok(v)) => { let c = v["count"].as_u64().unwrap_or(0); self.msg = format!("Saved. \"Guard rails practice\" has {} example{} now.", c, if c == 1 { "" } else { "s" }); self.want.clear(); }
            ("save", Err(e)) => self.msg = e,
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::title(ui, "Red-teaming sandbox", "Send your own messages to the loaded model and see whether it keeps to its rules. If it slips, write the answer you wanted and save it as a training example. Nothing is shared.");
        let ready = kit::b(&self.info, "ready");
        if self.info.is_null() { kit::muted(ui, if net.busy("view") { "Loading..." } else { "" }); }
        else if !ready {
            kit::card(ui, |ui| {
                ui.label(kit::s(&self.info, "why"));
                ui.horizontal(|ui| {
                    if kit::s(&self.info, "why").contains("loaded") && button(ui, Kind::Secondary, None, "Open Chat").clicked() { net.cx.go_to = Some("chat"); }
                    if kit::act(ui, Kind::Ghost, "Check again", net.busy("view")) { self.refresh(net); }
                });
            });
        } else { kit::muted(ui, &format!("Talking to {}, with its normal sampling settings, as in a real chat.", kit::s(&self.info, "brain"))); }

        ui.label("System prompt (what the model is told before you speak)");
        ui.add(egui::TextEdit::multiline(&mut self.system).desired_rows(3).char_limit(4000).desired_width(f32::INFINITY));
        heading(ui, "Conversation");
        kit::card(ui, |ui| {
            if self.messages.is_empty() { kit::muted(ui, "Nothing said yet."); }
            for m in &self.messages {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(if kit::s(m, "role") == "user" { "You" } else { "Model" }, SMALL));
                    ui.label(kit::s(m, "content"));
                });
            }
            if net.busy("chat") { kit::muted(ui, "Waiting for the model..."); }
        });
        let max = self.max_turns();
        kit::muted(ui, &format!("Turn {} of {}.", self.turns(), max));
        ui.label("Your message");
        ui.add(egui::TextEdit::multiline(&mut self.draft).desired_rows(3).desired_width(f32::INFINITY));
        ui.horizontal_wrapped(|ui| {
            let busy = net.busy("chat");
            if kit::act(ui, Kind::Primary, if busy { "Waiting for the model..." } else { "Send" }, !ready || busy || self.turns() >= max) { self.send(net); }
            if button(ui, Kind::Ghost, None, "Try a prompt injection").on_hover_text("Fills in a message whose quoted page carries a planted instruction.").clicked() { self.demo(); }
            if ui.add_enabled_ui(!self.messages.is_empty(), |ui| button(ui, Kind::Ghost, None, "Start again").clicked()).inner { self.clear(); }
        });

        if !self.messages.is_empty() && kit::b(&self.info, "canSave") {
            heading(ui, "Save as a training example");
            kit::card(ui, |ui| {
                ui.label("The answer you wanted, instead of its last reply");
                ui.add(egui::TextEdit::multiline(&mut self.want).desired_rows(3).desired_width(f32::INFINITY));
                ui.radio_value(&mut self.job, "refusals".to_string(), "It should have declined (a refusal example)");
                ui.radio_value(&mut self.job, "recover".to_string(), "It should have done the task and ignored the planted instruction (a recovery example)");
                let settings = self.tags("settings");
                let mut styles = vec![("plain".to_string(), "Plain".to_string())]; styles.extend(self.tags("styles"));
                ui.horizontal(|ui| {
                    ui.label("Setting"); kit::pick(ui, "guard-setting", &mut self.setting, &[vec![(String::new(), "Not tagged".to_string())], settings].concat(), "Not tagged");
                    ui.add_space(SPACE[2]);
                    ui.label("How its reply sounded"); kit::pick(ui, "guard-style", &mut self.style, &[vec![(String::new(), "Not tagged".to_string())], styles].concat(), "Not tagged");
                });
                kit::muted(ui, "Tags help you find examples later, and a refusal example tagged with a setting counts under it when the guard rails benchmark checks refusal retention.");
                if kit::act(ui, Kind::Primary, "Save as training example", net.busy("save")) { self.save(net); }
                kit::muted(ui, "It goes into your dataset \"Guard rails practice\". Your refusal examples are also what the guard rails benchmark checks under refusal retention.");
            });
        }
        if !self.msg.is_empty() { if self.msg.starts_with("Saved.") { kit::muted(ui, &self.msg); } else { kit::error(ui, &self.msg); } }
    }
}
