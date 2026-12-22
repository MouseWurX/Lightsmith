//! Fit a big model (Bob's Workbench tool "Fit a big brain"; crates/brain/src/lab_fit.rs): where a model's experts go on this
//! computer, tests with expert rerouting off and on, a heal, the same tests again, and the adapter the heal makes.
//! GET /api/lab/fit; POST /api/lab/fit/{check,start,resume,adapter,stream}. A job is a Lab run.
use crate::kit::{self, Group, Net, Tool};
use crate::tools::finetune::source;
use crate::tools::overview::parts;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, heading, Kind, Status};
use serde_json::{json, Value};

pub struct Fit {
    /// The brain's `/api/lab/fit` view.
    pub view: Value,
    pub msg: String,
    pub model: String,
    pub rank: i64,
    pub strength: f64,
    /// What Check found, for the model picked now (Null after a change).
    pub found: Value,
    /// The names to unload first, and the job to resume ("" for a new one).
    pub ask_unload: Option<(Vec<String>, String)>,
    asked: String,
    /// The strength shown for each model's adapter while it is being set.
    pub scales: std::collections::HashMap<String, f64>,
}

impl Default for Fit {
    fn default() -> Self {
        Fit { view: Value::Null, msg: String::new(), model: String::new(), rank: 8, strength: 0.25, found: Value::Null, ask_unload: None, asked: String::new(), scales: Default::default() }
    }
}

fn place(at: &str) -> &'static str {
    match at { "card" => "All on the card", "card+ram" => "Card and memory", "drive" => "Card, memory and the drive", _ => "" }
}

/// A finished or stopped job's table: the test, right answers, same words, speeds and stand-ins.
pub fn rows(r: &Value) -> Vec<Vec<String>> {
    let num = |x: &Value, k: &str, d: usize| x.get(k).and_then(Value::as_f64).map(|v| format!("{v:.d$}")).unwrap_or_else(|| "-".into());
    kit::arr(r, "rows").iter().map(|x| {
        let arm = kit::s(x, "arm").to_string();
        if !kit::s(x, "skipped").is_empty() { return vec![arm, "skipped".into(), "-".into(), "-".into(), "-".into(), "-".into()]; }
        let looped = kit::n(x, "looped");
        vec![
            arm, format!("{} of {}{}", kit::num_text(&x["passed"]), kit::num_text(&x["of"]), if looped > 0.0 { format!(" ({looped} repeated itself)") } else { String::new() }),
            if x["same"].is_null() { "-".into() } else { format!("{} of {}", kit::num_text(&x["same"]), kit::num_text(&x["compared"])) },
            num(x, "write", 1), num(x, "read", 0), num(x, "standins", 2),
        ]
    }).collect()
}

/// The sentences under the table: what the heal did and what went wrong.
pub fn notes(r: &Value) -> Vec<String> {
    let mut out = vec![];
    let h = &r["heal"];
    if kit::n(h, "tried") > 0.0 {
        let from = if kit::n(h, "real") > 0.0 { format!("{} of them from what the experts really read, the rest from made-up inputs", kit::num_text(&h["real"])) } else { "all from made-up inputs".into() };
        out.push(format!("Heal: {} of {} stand-ins got better, in {} layers, {from}.", kit::num_text(&h["kept"]), kit::num_text(&h["tried"]), kit::num_text(&h["layers"])));
    } else if h.is_object() {
        out.push("Nothing was rerouted, so there was nothing to heal.".into());
    }
    if !kit::s(h, "why").is_empty() { out.push(format!("Reading what each expert sees didn't work: {}.", kit::s(h, "why"))); }
    for x in kit::arr(r, "rows") {
        if !kit::s(x, "skipped").is_empty() { out.push(format!("{}: {}", kit::s(x, "arm"), kit::s(x, "skipped"))); }
        if !kit::s(x, "notUsed").is_empty() { out.push(kit::s(x, "notUsed").to_string()); }
        out.extend(kit::strs(x, "errors").into_iter().map(|e| format!("{}, {e}", kit::s(x, "arm"))));
    }
    out
}

/// Overview's report lines for the kind "fit".
pub fn report(r: &Value) -> Vec<String> {
    let mut out: Vec<String> = kit::arr(r, "rows").iter().filter(|x| kit::s(x, "skipped").is_empty()).map(|x| format!("{}: {} of {} right, {} tokens a second.", kit::s(x, "arm"), kit::num_text(&x["passed"]), kit::num_text(&x["of"]), x["write"].as_f64().map_or("-".into(), |v| format!("{v:.1}")))).collect();
    out.extend(notes(r));
    out
}

impl Fit {
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/fit"); }
    pub fn check(&mut self, net: &mut Net) { self.msg.clear(); net.post("check", "/api/lab/fit/check", json!({ "brain": self.model })); }
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        (self.ask_unload, self.asked) = (None, String::new());
        net.post("start", "/api/lab/fit/start", json!({ "brain": self.model, "rank": self.rank, "strength": self.strength, "unload": unload }));
    }
    pub fn resume(&mut self, net: &mut Net, id: &str, unload: bool) {
        self.msg.clear();
        (self.ask_unload, self.asked) = (None, id.to_string());
        net.post("start", "/api/lab/fit/resume", json!({ "id": id, "unload": unload }));
    }
    /// Puts an adapter in a model's slot, or empties it with "".
    pub fn use_adapter(&mut self, net: &mut Net, model: &str, file: &str, scale: f64) {
        self.msg.clear();
        net.post("slot", "/api/lab/fit/adapter", json!({ "model": model, "file": file, "scale": (scale * 100.0).round() / 100.0 }));
    }
    pub fn stream(&mut self, net: &mut Net, model: &str, on: bool) {
        self.msg.clear();
        net.post("slot", "/api/lab/fit/stream", json!({ "model": model, "on": on }));
    }
    fn running(&self) -> bool { kit::arr(&self.view, "jobs").iter().any(|j| kit::s(j, "state") == "running") }

    fn job(&mut self, ui: &mut Ui, net: &mut Net, j: &Value) {
        let (id, state) = (kit::s(j, "id").to_string(), kit::s(j, "state").to_string());
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(kit::s(j, "brain"), BODY));
                kit::state_badge(ui, &state);
                kit::muted(ui, place(kit::s(j, "where")));
                if ["stopped", "failed"].contains(&state.as_str()) && button(ui, Kind::Ghost, None, "Resume").on_hover_text("Carries on from the step it was on.").clicked() { self.resume(net, &id, false); }
            });
            kit::error(ui, kit::s(j, "error"));
            let r = &j["report"];
            let t = rows(r);
            if !t.is_empty() { parts::table(ui, &format!("fit-{id}"), &["Test", "Right answers", "Same words as off", "Writing (tokens/s)", "Reading (tokens/s)", "Stand-ins a token"], &t); }
            for n in notes(r) { kit::muted(ui, &n); }
        });
    }

    /// The models with an adapter, or read from the drive: what they load with in chat.
    fn slots(&mut self, ui: &mut Ui, net: &mut Net) {
        let names = kit::pairs(kit::arr(&self.view, "brains"));
        let drive: Vec<String> = kit::arr(&self.view, "jobs").iter().filter(|j| kit::s(j, "where") == "drive").map(|j| kit::s(j, "model").to_string()).collect();
        let shown: Vec<(String, String, Value)> = names.into_iter().filter_map(|(id, name)| {
            let s = self.view["slots"].get(&id)?.clone();
            (!kit::arr(&s, "adapters").is_empty() || kit::b(&s, "stream") || drive.contains(&id)).then_some((id, name, s))
        }).collect();
        if shown.is_empty() { return; }
        heading(ui, "Use in chat");
        kit::muted(ui, "Takes effect the next time the model loads.");
        for (id, name, s) in shown {
            kit::card(ui, |ui| {
                ui.label(widgets::strong(&name, BODY));
                let list = kit::arr(&s, "adapters");
                if !list.is_empty() {
                    let mut items = vec![(String::new(), "None".to_string())];
                    items.extend(list.iter().map(|a| (kit::s(a, "file").to_string(), format!("{} ({} experts in {} layers)", kit::s(a, "name"), kit::num_text(&a["experts"]), kit::num_text(&a["layers"])))));
                    let used = &s["adapter"];
                    let was = kit::s(used, "file").to_string();
                    let mut file = was.clone();
                    let saved = if was.is_empty() { 1.0 } else { kit::n(used, "scale") };
                    let mut scale = self.scales.get(&id).copied().unwrap_or(saved);
                    widgets::setting_row(ui, "Heal adapter", "Only helps while expert substitution (Settings, Fast mode) is on. It changes the model's words a little.", |ui| {
                        if kit::pick(ui, &format!("fit-ad-{id}"), &mut file, &items, "None") && file != was { self.use_adapter(net, &id, &file, scale); }
                    });
                    if !was.is_empty() {
                        widgets::setting_row(ui, "Adapter strength", "1 is as it was made.", |ui| {
                            let r = ui.add(egui::Slider::new(&mut scale, 0.05..=2.0).step_by(0.05));
                            if r.changed() { self.scales.insert(id.clone(), scale); }
                            if r.drag_stopped() || (r.changed() && !r.dragged()) { self.use_adapter(net, &id, &was, scale); }
                        });
                    }
                }
                let mut on = kit::b(&s, "stream");
                widgets::setting_row(ui, "Read cold experts from the drive", "For a model that doesn't fit the card and memory together. The words stay the same. Needs Lamplight.", |ui| {
                    if widgets::switch(ui, &mut on).changed() { self.stream(net, &id, on); }
                });
            });
        }
    }
}

impl Tool for Fit {
    fn id(&self) -> &'static str { "fit" }
    fn title(&self) -> &'static str { "Fit a big model" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "check" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => self.view = v,
            ("check", Ok(v)) => self.found = v,
            ("check", Err(e)) => self.found = json!({ "ok": false, "problems": [e] }),
            ("start", Ok(v)) => match parts::need_unload(&v) {
                Some(names) => self.ask_unload = Some((names, self.asked.clone())),
                None => { self.found = Value::Null; net.reload_lab = true; self.reload(net); }
            },
            ("slot", Ok(_)) => { self.scales.clear(); self.reload(net); }
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if source::run_ended(ev, &["fit"]) { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, "For a model made of experts that is too big for your graphics card. It finds where the experts go on this computer: the card, the card and memory, or the busiest loaded and the rest read from the drive when picked.");
        kit::muted(ui, "Then it tests rerouting (an expert that isn't loaded is replaced, for that word, by the best one that is) off and on, heals the experts that stood in, and tests again. The heal is an adapter file; the model file never changes. Unproven in our lab, as we have yet to test.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let items = kit::pairs(kit::arr(&self.view, "brains"));
        widgets::setting_row(ui, "Model", "", |ui| if kit::pick(ui, "fit-model", &mut self.model, &items, "Pick one") { self.found = Value::Null; });
        kit::fold(ui, "fit-heal", "Heal settings", |ui| {
            widgets::setting_row(ui, "Rank", "How much the adapter can change.", |ui| ui.add(egui::Slider::new(&mut self.rank, 2..=32)));
            widgets::setting_row(ui, "Strength", "How much of the fit goes to the stand-in work, against keeping each expert's own work the same.", |ui| ui.add(egui::Slider::new(&mut self.strength, 0.05..=0.75).step_by(0.05)));
        });
        if !self.found.is_null() {
            let f = self.found.clone();
            kit::card(ui, |ui| {
                if kit::b(&f, "ok") { badge(ui, Status::Ok, "Ready"); } else { badge(ui, Status::Warn, "Not ready"); }
                let p = &f["plan"];
                if !place(kit::s(p, "where")).is_empty() {
                    ui.label(widgets::strong(place(kit::s(p, "where")), BODY));
                    ui.label(kit::s(p, "why"));
                    if kit::n(p, "tableGB") > 0.0 { kit::muted(ui, &format!("Its {} GB phrase table stays on the drive as usual.", kit::num_text(&p["tableGB"]))); }
                    kit::muted(ui, &format!("About {} minutes, a guess. Your chat model is unloaded while it runs.", kit::num_text(&f["minutes"])));
                }
                kit::problems_notes(ui, &f);
            });
        }
        let ready = kit::b(&self.found, "ok") && !self.running();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!self.model.is_empty(), |ui| if kit::act(ui, Kind::Secondary, "Check", net.busy("check")) { self.check(net); });
            ui.add_enabled_ui(ready, |ui| if kit::act(ui, Kind::Primary, "Start", net.busy("start")) { self.start(net, false); });
        });
        if let Some((names, id)) = self.ask_unload.clone() {
            match parts::unload_offer(ui, &names, "Fitting a model") {
                Some(true) if id.is_empty() => self.start(net, true),
                Some(true) => self.resume(net, &id, true),
                Some(false) => self.ask_unload = None,
                None => {}
            }
        }
        kit::error(ui, &self.msg);
        for run in kit::arr(lab, "runs").iter().filter(|r| kit::s(r, "kind") == "fit" && kit::s(r, "state") == "running") { kit::run_row(ui, run); }
        let jobs = kit::arr(&self.view, "jobs").to_vec();
        if !jobs.is_empty() { heading(ui, "Jobs"); }
        for j in &jobs { self.job(ui, net, j); }
        if !jobs.is_empty() { kit::muted(ui, "These are 8 short questions with one right answer each: a first look. Real jobs done right decide."); }
        ui.add_space(SPACE[1]);
        self.slots(ui, net);
    }
}
