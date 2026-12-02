//! Router statistics: expert activation counts. Bob's usage map (public/lab-recipes.js `usageHtml`, src/lab-usage.js):
//! choose what to run a MoE model on, count which experts the router picks for each, and see which never activate.
//! Reads POST /api/lab/usage, starts POST /api/lab/usage/start, and reads the map again when the counting job ends.
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use serde_json::{json, Value};

pub struct Usage {
    /// The model being counted.
    pub brain: String,
    /// What to run it on: ids from the options in GET /api/lab/recipes.
    pub things: Vec<String>,
    pub options: Vec<Value>,
    /// A file or folder, when the "path" option is ticked.
    pub path: String,
    /// Then evaluate it with the cold and faint experts masked (Brain Engine).
    pub try_without: bool,
    /// The map from POST /api/lab/usage (`{ have, things, lists, tried, files, when }`).
    pub usage: Value,
    pub ask_unload: Vec<String>,
    pub msg: String,
}

impl Default for Usage {
    fn default() -> Self {
        Usage { brain: String::new(), things: ["quiz:general", "quiz:tools", "quiz:coding", "quiz:following"].map(String::from).to_vec(), options: vec![], path: String::new(), try_without: false, usage: Value::Null, ask_unload: vec![], msg: String::new() }
    }
}

fn moe(lab: &Value) -> Vec<(String, String)> {
    kit::arr(lab, "brains").iter().filter(|b| kit::n(&b["facts"], "experts") > 0.0).map(|b| (kit::s(b, "id").to_string(), kit::s(b, "name").to_string())).collect()
}

impl Usage {
    /// Shows the map for model `id` (reads it from the brain).
    pub fn set_brain(&mut self, net: &mut Net, id: &str) {
        self.brain = id.to_string();
        self.usage = Value::Null; self.ask_unload.clear(); self.msg.clear();
        if !id.is_empty() { net.post("usage", "/api/lab/usage", json!({ "brain": id })); }
    }

    pub fn set_thing(&mut self, id: &str, on: bool) { self.things.retain(|x| x != id); if on { self.things.push(id.to_string()); } }

    /// Count (POST /api/lab/usage/start). With `unload`, the brain unloads the chat model first.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("start", "/api/lab/usage/start", json!({ "brain": self.brain, "things": self.things, "file": self.path, "tryWithout": self.try_without, "unload": unload }));
    }
    pub fn not_now(&mut self) { self.ask_unload.clear(); }
    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }

    fn result(&self, ui: &mut Ui) {
        let u = &self.usage;
        let l = &u["lists"];
        let things = kit::arr(u, "things");
        let names: Vec<&str> = things.iter().map(|t| kit::s(t, "name")).collect();
        kit::card(ui, |ui| {
            ui.label(format!("Across {} ({}): {} experts never activated, {}% of the model's experts. Another {} ({}%) did only the last 5% of the work. Those are the safest to prune.",
                if things.len() == 1 { "the one input tested".to_string() } else { format!("the {} inputs tested", things.len()) }, names.join(", "),
                kit::num_text(&l["cold"]), kit::num_text(&l["coldShare"]), kit::num_text(&l["faint"]), kit::num_text(&l["faintShare"])));
            kit::muted(ui, "An expert is only cold for what you tested. Test broadly before pruning: a short test leaves experts cold that a larger one would activate. Most experts in these models serve every kind of task, so a model specialised for one task is rarely much smaller.");
            if let Some(t) = u.get("tried").filter(|t| t.is_object()) {
                ui.label(format!("Masked on Brain Engine without the {} cold and faint experts: {} on the Lab test, against {} with all of them.", kit::num_text(&t["off"]), kit::num_text(&t["masked"]), kit::num_text(&t["full"])));
            }
            let kept = kit::arr(l, "kept");
            if !kept.is_empty() {
                widgets::heading(ui, "Routing kept by a prune: average and worst layer");
                egui::Grid::new("usage-kept").num_columns(kept.len() + 1).striped(true).show(ui, |ui| {
                    ui.label(widgets::strong("Input", SMALL)); for k in kept { ui.label(widgets::strong(&format!("{} experts", kit::num_text(&k["keep"])), SMALL)); } ui.end_row();
                    for (i, n) in names.iter().enumerate() {
                        kit::muted(ui, n);
                        for k in kept { let c = &k["things"][i]; ui.label(format!("{}%, worst {}%", kit::num_text(&c["average"]), kit::num_text(&c["worst"]))); }
                        ui.end_row();
                    }
                });
            }
            let only: Vec<&Value> = kit::arr(l, "onlyFor").iter().filter(|o| kit::n(o, "total") > 0.0).collect();
            if !only.is_empty() {
                widgets::heading(ui, "Experts used by one input only");
                kit::muted(ui, "At least 1% of its routing in a layer, almost none of the others'.");
                for o in only {
                    let ids: Vec<String> = kit::arr(o, "layers").iter().filter(|x| x.get("layer").is_some()).map(|x| format!("layer {}: {}", kit::num_text(&x["layer"]), kit::arr(x, "experts").iter().map(kit::num_text).collect::<Vec<_>>().join(", "))).collect();
                    let mut detail = ids.join("; "); if detail.len() > 400 { detail = detail.chars().take(400).collect(); }
                    ui.label(format!("{}: {} experts.", kit::s(o, "name"), kit::num_text(&o["total"])));
                    ui.indent(kit::s(o, "name"), |ui| kit::muted(ui, &detail));
                }
            } else if things.len() > 1 {
                kit::muted(ui, "No expert here serves one input only: they all share the work.");
            }
            kit::fold(ui, "usage-layers", "Each layer", |ui| {
                egui::Grid::new("usage-per-layer").num_columns(4).striped(true).show(ui, |ui| {
                    for h in ["Layer", "Used", "Never used (cold)", "Faint"] { ui.label(widgets::strong(h, SMALL)); } ui.end_row();
                    for x in kit::arr(l, "perLayer") {
                        let cold = kit::arr(x, "cold");
                        ui.label(kit::num_text(&x["layer"]));
                        ui.label(format!("{} of {}", kit::num_text(&x["used"]), kit::num_text(&l["experts"])));
                        let list: Vec<String> = cold.iter().take(24).map(kit::num_text).collect();
                        ui.label(if cold.is_empty() { "0".to_string() } else { format!("{} ({}{})", cold.len(), list.join(", "), if cold.len() > 24 { ", ..." } else { "" }) });
                        ui.label(kit::arr(x, "faint").len().to_string());
                        ui.end_row();
                    }
                });
            });
            let when = kit::s(u, "when");
            kit::muted(ui, &format!("Saved as {} in the Lab's usage folder{}. The goals in Model builder use them for this model; in its Compression step, Keep list from a file takes the keep list.", kit::strs(u, "files").join(" and "), if when.is_empty() { String::new() } else { format!(", {}", when) }));
        });
    }
}

impl Tool for Usage {
    fn id(&self) -> &'static str { "usage" }
    fn title(&self) -> &'static str { "Router statistics" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "chart" }

    fn load(&mut self, net: &mut Net) {
        net.get("options", "/api/lab/recipes");
        if !self.brain.is_empty() { let b = self.brain.clone(); self.set_brain(net, &b); }
    }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "options" => { if let Ok(v) = r { self.options = kit::arr(&v, "options").to_vec(); } }
            "usage" => { self.usage = r.unwrap_or(Value::Null); }
            "start" => match r {
                Ok(v) if kit::b(&v, "needUnload") => { self.ask_unload = kit::strs(&v, "names"); if self.ask_unload.is_empty() { self.ask_unload.push("A model".into()); } }
                Ok(_) => { self.ask_unload.clear(); net.reload_lab = true; }
                Err(e) => self.msg = e,
            },
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A counting job ended: read the new map.
        let run = &ev["run"];
        if kit::s(ev, "type") == "lab" && kit::s(run, "kind") == "usage" && kit::s(run, "state") != "running" && !self.brain.is_empty() {
            let b = self.brain.clone();
            net.post("usage", "/api/lab/usage", json!({ "brain": b }));
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, "Counts which experts the router activates for each input you choose, and which it never touches. Free, runs on this computer, a few minutes per input.");
        let models = moe(lab);
        if models.is_empty() { kit::muted(ui, "None of your models is a mixture-of-experts model, so there are no experts to count."); return; }
        if self.brain.is_empty() || !models.iter().any(|(id, _)| *id == self.brain) { let first = models[0].0.clone(); self.set_brain(net, &first); }
        ui.horizontal(|ui| {
            ui.label("Model");
            let mut b = self.brain.clone();
            if kit::pick(ui, "usage-brain", &mut b, &models, "Choose a model") { self.set_brain(net, &b); }
        });
        let bv = kit::arr(lab, "brains").iter().find(|x| kit::s(x, "id") == self.brain).cloned().unwrap_or(Value::Null);
        kit::muted(ui, &format!("{} has {} experts in each layer and activates {} for every token.", kit::s(&bv, "name"), kit::num_text(&bv["facts"]["experts"]), kit::num_text(&bv["facts"]["used"])));

        widgets::heading(ui, "Run it on");
        let opts = self.options.clone();
        for o in &opts {
            let id = kit::s(o, "id").to_string();
            let mut on = self.things.contains(&id);
            if ui.checkbox(&mut on, kit::s(o, "label")).changed() { self.set_thing(&id, on); }
            ui.indent(id.as_str(), |ui| kit::muted(ui, kit::s(o, "hint")));
        }
        if self.things.iter().any(|x| x == "path") {
            ui.horizontal(|ui| { ui.label("File or folder"); if ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(360.0)).lost_focus() { self.path = self.path.trim().trim_matches('"').to_string(); } });
        }
        let engine = kit::b(lab, "brainEngine");
        ui.add_enabled(engine, egui::Checkbox::new(&mut self.try_without, "Then evaluate with the cold and faint experts masked"));
        ui.indent("try", |ui| kit::muted(ui, if engine { "Brain Engine disables them temporarily and runs the Lab test with and without them. Nothing is written to disk." } else { "Needs Brain Engine. Install it in Settings, Engines." }));

        if !self.ask_unload.is_empty() {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| { badge(ui, Status::Warn, "GPU in use"); ui.label(widgets::strong("The chat model is loaded", BODY)); });
                ui.label(format!("{} is loaded. Counting needs the GPU, so it is unloaded first; it loads again the next time you chat.", self.ask_unload.join(", ")));
                ui.horizontal(|ui| {
                    if kit::act(ui, Kind::Primary, "Unload and count", net.busy("start")) { self.start(net, true); }
                    if kit::act(ui, Kind::Ghost, "Not now", false) { self.not_now(); }
                });
            });
        }
        let runs = kit::arr(lab, "runs");
        let busy = runs.iter().any(|x| kit::s(x, "state") == "running");
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Count" }, busy || self.things.is_empty() || net.busy("start")) { self.start(net, false); }
        });
        if let Some(x) = runs.iter().find(|x| kit::s(x, "kind") == "usage" && kit::s(x, "state") == "running") {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| { ui.label(kit::s(x, "name")); kit::state_badge(ui, "running"); if kit::act(ui, Kind::Danger, "Stop", net.busy("stop")) { self.stop(net); } });
                kit::muted(ui, kit::s(x, "stepLabel"));
                kit::progress(ui, kit::n(x, "progress") / 100.0);
            });
        }
        kit::error(ui, &self.msg);
        if kit::b(&self.usage, "have") { self.result(ui); }
        else if !self.usage.is_null() { kit::muted(ui, "No counts for this model yet. Choose what to run it on and press Count."); }
    }
}
