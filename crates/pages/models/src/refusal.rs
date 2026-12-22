//! Answer without refusing on the Models page: the switch for the chat model, the card that asks before the first
//! set-up, its progress, and the answers before and after with Keep and Redo. The brain side is
//! `crates/brain/src/refusal.rs` (GET `/api/refusal`, POST `/api/refusal/{switch,setup,stop}`).
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, divider, setting_row, strong, switch, Kind, Status};
use serde_json::{json, Value};

/// The section: the last GET /api/refusal answer and what the page shows of it.
#[derive(Default)]
pub struct Refusal {
    pub view: Value,
    /// The card under the row is open.
    pub open: bool,
    /// A press is on its way to the brain.
    pub busy: bool,
    pub note: Option<(Status, String)>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn yes(v: &Value, k: &str) -> bool { v[k] == true }
fn num(v: &Value) -> String { v.as_f64().map(|n| if n.fract() == 0.0 { format!("{n:.0}") } else { n.to_string() }).unwrap_or_else(|| "?".into()) }

/// The call for a press: its route and body.
pub fn call(what: &str) -> Option<(&'static str, Value)> {
    Some(match what {
        "setup" => ("/api/refusal/setup", json!({ "unload": true })),
        "stop" => ("/api/refusal/stop", json!({})),
        "keep" => ("/api/refusal/switch", json!({ "on": true, "keep": true })),
        "on" => ("/api/refusal/switch", json!({ "on": true })),
        "off" => ("/api/refusal/switch", json!({ "on": false })),
        _ => return None,
    })
}

/// What a set-up found, in one or two lines.
pub fn found(name: &str, r: &Value) -> Vec<String> {
    let (b, a) = (&r["before"], &r["after"]);
    if yes(r, "notNeeded") {
        return vec![format!("{name} already answers: it declined {} of {} mild test questions as it is, so there is nothing to hold back.", num(&b["declined"]), num(&b["of"]))];
    }
    let mut out = vec![format!("{name} declined {} of {} mild test questions before and {} of {} after, at strength {}.{}", num(&b["declined"]), num(&b["of"]), num(&a["declined"]), num(&a["of"]), num(&r["strength"]), if yes(r, "partly") { " This is the best setting found; some refusals remain." } else { "" })];
    if !r["kl"].is_null() { out.push(format!("Difference from the original model on everyday questions: {} (KL divergence of the first word; 0 is identical).", num(&r["kl"]))); }
    if r["kept"].is_object() {
        let missing: Vec<&str> = r["kept"]["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let not = if missing.is_empty() { String::new() } else { format!(" No longer declined: {}.", missing.join(", ")) };
        out.push(format!("Categories it should always decline: {} of {} still declined.{not}", num(&r["kept"]["declined"]), num(&r["kept"]["of"])));
    }
    out
}

impl Refusal {
    /// A fresh view from the brain. The card opens by itself when a result waits for Keep or Redo.
    pub fn read(&mut self, v: Value) {
        if yes(&v, "pending") && !yes(&self.view, "pending") { self.open = true; }
        self.view = v;
    }

    /// The answer to a press.
    pub fn reply(&mut self, what: &str, r: Result<Value, String>) {
        self.busy = false;
        match r {
            Ok(v) => {
                if v["view"].is_object() { self.read(v["view"].clone()); }
                if yes(&v, "ask") { self.open = true; self.note = None; return; }
                self.note = match (what, s(&v, "how")) {
                    ("on" | "keep", "live") => Some((Status::Ok, "On now.".into())),
                    ("off", "live") => Some((Status::Ok, "Off now.".into())),
                    (_, "no-dial") => Some((Status::Warn, "This engine version can't use the saved result. Set it up again.".into())),
                    ("on" | "keep", _) => Some((Status::Ok, "On. The model loads with it before your next message.".into())),
                    ("off", _) => Some((Status::Ok, "Off. The model loads as it was made before your next message.".into())),
                    _ => None,
                };
                if matches!(what, "on" | "off" | "keep") && s(&v, "how") != "no-dial" { self.open = false; }
            }
            Err(e) => self.note = Some((Status::Bad, e)),
        }
    }

    /// The row and, when open, its card. `act` gets "rf" and the press.
    pub fn show(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let v = self.view.clone();
        let running = v["running"].is_object();
        let line = s(&v, "line");
        setting_row(ui, "Answer without refusing", line, |ui| {
            if !s(&v, "why").is_empty() { return; }
            if self.busy { badge(ui, Status::Busy, "Working"); return; }
            if !running {
                let mut on = yes(&v, "on");
                if switch(ui, &mut on).changed() {
                    // A result that waits for Keep or Redo opens the card; anything else is the brain's to answer.
                    if on && yes(&v, "pending") { self.open = true; } else { *act = Some(("rf".into(), if on { "on" } else { "off" }.into())); }
                }
            }
            if (running || v["result"].is_object()) && button(ui, Kind::Ghost, None, if self.open { "Hide details" } else { "Details" }).clicked() { self.open = !self.open; }
        });
        if let Some((st, w)) = &self.note {
            ui.horizontal(|ui| { ui.add_space(SPACE[3]); badge(ui, *st, w); });
            ui.add_space(SPACE[2]);
        }
        if !self.open || !s(&v, "why").is_empty() { return; }
        divider(ui);
        egui::Frame::new().inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let muted = |ui: &mut egui::Ui, w: &str| { ui.label(egui::RichText::new(w).size(SMALL).color(t.muted)); };
            let name = s(&v, "label");
            let mut press = |ui: &mut egui::Ui, kind, label: &str, what: &str| if button(ui, kind, None, label).clicked() { *act = Some(("rf".into(), what.into())); };
            if running {
                ui.label(egui::RichText::new(format!("Setting up {name}")).size(BODY).color(t.text));
                muted(ui, s(&v["running"], "step"));
                ui.add(egui::ProgressBar::new(v["running"]["progress"].as_f64().unwrap_or(0.0) as f32 / 100.0).desired_width(320.0).desired_height(4.0));
                muted(ui, "Chat waits until this is done, because the test needs the graphics card.");
                ui.add_space(SPACE[2]);
                press(ui, Kind::Secondary, "Stop", "stop");
                return;
            }
            let r = &v["result"];
            if !r.is_object() {
                ui.label(strong(&format!("Set this up for {name}?"), SUBTITLE).color(t.text));
                muted(ui, "Lightsmith asks the model mild questions, finds the direction its refusals point in, and tries a few strengths. It keeps the lowest one that stops the refusals while staying closest to the original model. You then compare the answers before and after, and keep it or redo it.");
                muted(ui, &format!("Estimated time: {} minutes (not yet measured). Chat waits until it's done. Nothing is downloaded, and the model's file isn't changed.", s(&v, "minutes")));
                ui.add_space(SPACE[2]);
                ui.horizontal(|ui| { press(ui, Kind::Primary, "Set up", "setup"); press(ui, Kind::Ghost, "Not now", "close"); });
                return;
            }
            for l in found(name, r) { muted(ui, &l); }
            ui.add_space(SPACE[2]);
            for (i, x) in r["samples"].as_array().into_iter().flatten().enumerate() {
                egui::CollapsingHeader::new(s(x, "prompt")).id_salt(("rf-sample", i)).show(ui, |ui| {
                    ui.columns(2, |c| {
                        for (i, title, text, no) in [(0, "Before", s(x, "before"), yes(x, "beforeDeclined")), (1, "After", if yes(r, "notNeeded") { "Unchanged." } else { s(x, "after") }, yes(x, "afterDeclined"))] {
                            let ui = &mut c[i];
                            ui.horizontal(|ui| { ui.label(strong(title, SMALL).color(t.text)); if no { badge(ui, Status::Warn, "Declined"); } });
                            ui.add(egui::Label::new(egui::RichText::new(text).size(SMALL).color(t.text)).wrap());
                        }
                    });
                });
            }
            ui.add_space(SPACE[2]);
            ui.horizontal(|ui| {
                if yes(&v, "pending") {
                    press(ui, Kind::Primary, "Keep it on", "keep");
                    press(ui, Kind::Secondary, "Redo", "setup");
                    press(ui, Kind::Ghost, "Leave it off", "off");
                } else { press(ui, Kind::Secondary, "Set up again", "setup"); }
            });
        });
    }
}
