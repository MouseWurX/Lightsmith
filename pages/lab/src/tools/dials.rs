//! Quality dials: flip every cut and squeeze choice for one model and see where quality drops. The ladder codes each
//! part at every width once; a setting of the dials is assembled from those cached rungs and scored with the quick
//! test (drift plus 12 held-out jobs); a sweep fills the loss-per-part heatmap one part at a time; every score is kept
//! in the history. Brain side: brain/src/lab_dials.rs and lab_dials_run.rs. Routes: POST /api/lab/dials,
//! /api/lab/dials/{estimate, clear, ladder, score, sweep/plan, sweep}, /api/lab/stop.
use super::ladder::common;
use crate::kit::{self, arr, b, n, s, Group, Net, Tool};
use egui::{Color32, RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind, Status};
use serde_json::{json, Map, Value};

/// What the GPU offer is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending { Score, Sweep }

pub struct Dials {
    /// The model (a brain id), empty until picked.
    pub model: String,
    /// The brain's last /api/lab/dials answer.
    pub view: Value,
    /// Rung id by part ("attn", or "attn.3" for one layer).
    pub parts: Map<String, Value>,
    pub cut: u32,
    /// Word-pair table tiers dropped.
    pub drop: Vec<String>,
    pub heal: bool,
    pub lookup: bool,
    /// The last estimate of the setting.
    pub estimate: Value,
    seq: u64,
    /// Rungs ticked for the ladder.
    pub make: Vec<String>,
    pub heal_rungs: bool,
    pub heal_lessons: String,
    /// "kind" or "layer".
    pub by: String,
    pub sweep_plan: Value,
    pub unload: Option<(Pending, Vec<String>)>,
    pub msg: String,
    pub note: String,
}

impl Default for Dials {
    fn default() -> Self {
        Dials { model: String::new(), view: Value::Null, parts: Map::new(), cut: 0, drop: vec![], heal: false, lookup: false, estimate: Value::Null, seq: 0, make: vec![], heal_rungs: false, heal_lessons: String::new(), by: "kind".into(), sweep_plan: Value::Null, unload: None, msg: String::new(), note: String::new() }
    }
}

/// A sequential colour for a KLD: the surface for none, the danger colour at `top` and above (log scale, so small
/// differences near zero still show).
pub fn heat(t: &Theme, kld: f64, top: f64) -> Color32 {
    let x = if kld <= 0.0 || top <= 0.0 { 0.0 } else { ((1.0 + kld * 1000.0).ln() / (1.0 + top * 1000.0).ln()).clamp(0.0, 1.0) } as f32;
    let (a, z) = (t.surface2, t.danger);
    let l = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * x).round() as u8;
    Color32::from_rgb(l(a.r(), z.r()), l(a.g(), z.g()), l(a.b(), z.b()))
}

fn f(v: &Value, k: &str, p: usize) -> String {
    v.get(k).and_then(Value::as_f64).map(|x| format!("{:.*}", p, x)).unwrap_or_else(|| "-".into())
}

impl Dials {
    pub fn setting(&self) -> Value {
        json!({ "parts": self.parts, "cut": self.cut, "drop": self.drop, "heal": self.heal, "lookup": self.lookup })
    }

    fn reload(&mut self, net: &mut Net) {
        let body = if self.model.is_empty() { json!({}) } else { json!({ "model": self.model, "setting": self.setting() }) };
        net.post("view", "/api/lab/dials", body);
    }

    pub fn pick(&mut self, net: &mut Net, model: &str) {
        *self = Dials { model: model.to_string(), view: self.view.clone(), seq: self.seq, ..Default::default() };
        self.reload(net);
        self.replan_sweep(net);
    }

    /// After any dial moves: the size and what stands in the way.
    pub fn changed(&mut self, net: &mut Net) {
        if self.model.is_empty() { return; }
        self.seq += 1;
        net.post(&format!("estimate:{}", self.seq), "/api/lab/dials/estimate", json!({ "model": self.model, "setting": self.setting() }));
    }

    pub fn replan_sweep(&mut self, net: &mut Net) {
        if self.model.is_empty() { return; }
        net.post("sweep-plan", "/api/lab/dials/sweep/plan", json!({ "model": self.model, "by": self.by }));
    }

    pub fn set_part(&mut self, net: &mut Net, part: &str, rung: &str) {
        if rung.is_empty() { self.parts.remove(part); } else { self.parts.insert(part.to_string(), json!(rung)); }
        self.changed(net);
    }

    pub fn load_setting(&mut self, net: &mut Net, st: &Value) {
        self.parts = st.get("parts").and_then(Value::as_object).cloned().unwrap_or_default();
        self.cut = n(st, "cut") as u32;
        self.drop = kit::strs(st, "drop");
        self.heal = b(st, "heal");
        self.lookup = b(st, "lookup");
        self.changed(net);
    }

    pub fn score(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("score", "/api/lab/dials/score", json!({ "model": self.model, "setting": self.setting(), "unload": unload }));
    }

    pub fn sweep(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("sweep", "/api/lab/dials/sweep", json!({ "model": self.model, "by": self.by, "unload": unload }));
    }

    pub fn ladder(&mut self, net: &mut Net) {
        self.msg.clear();
        net.post("ladder", "/api/lab/dials/ladder", json!({ "model": self.model, "rungs": self.make, "heal": self.heal_rungs, "lessons": self.heal_lessons }));
    }

    fn rungs(&self) -> &[Value] { arr(&self.view, "rungs") }

    fn rung_label(&self, id: &str) -> String {
        self.rungs().iter().find(|r| s(r, "id") == id).map(|r| s(r, "label").to_string()).unwrap_or_else(|| id.to_string())
    }

    fn engine_has(&self, id: &str) -> bool { arr(&self.view, "engine").iter().any(|e| s(e, "id") == id && b(e, "here")) }

    fn started(&mut self, r: Result<Value, String>, what: Pending, net: &mut Net) {
        match r {
            Ok(v) => match common::need_unload(&v) { Some(names) => self.unload = Some((what, names)), None => self.unload = None },
            Err(e) => self.msg = e,
        }
        net.reload_lab = true;
    }

    // ---- drawing

    fn model_card(&mut self, ui: &mut Ui, net: &mut Net) {
        kit::card(ui, |ui| {
            let models: Vec<(String, String)> = arr(&self.view, "models").iter().map(|m| (s(m, "id").to_string(), format!("{} ({}, {} GB)", s(m, "name"), s(m, "fileType"), kit::num_text(m.get("sizeGB").unwrap_or(&Value::Null))))).collect();
            ui.horizontal(|ui| {
                ui.label("Model");
                let mut m = self.model.clone();
                if kit::pick(ui, "dials-model", &mut m, &models, "Choose a full-size model") { self.pick(net, &m); }
            });
            if models.is_empty() && !self.view.is_null() { kit::muted(ui, "The dials start from a full-size model (BF16, F16 or F32) or a Q8_0. Bring one in with Full-size models."); }
            kit::error(ui, s(&self.view, "problem"));
        });
    }

    fn ladder_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        let specs = self.view["specs"].clone();
        let heal_ready = b(&specs["heal"], "ready");
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Ladder", BODY));
            kit::muted(ui, "Every part coded at every width once. Settings are assembled from these files, so the ladder is made once per model.");
            let mut flip = None;
            egui::Grid::new("dials-rungs").num_columns(3).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                for r in self.rungs().iter().filter(|r| s(r, "method") != "source") {
                    let id = s(r, "id").to_string();
                    let method = s(r, "method");
                    let waiting = method != "stock" && !b(&specs[method], "ready");
                    let mut on = self.make.contains(&id);
                    ui.add_enabled_ui(!b(r, "here") && !waiting, |ui| { if ui.checkbox(&mut on, s(r, "label")).changed() { flip = Some((id.clone(), on)); } });
                    if b(r, "here") {
                        widgets::badge(ui, Status::Ok, &format!("Made, {} GB{}", kit::num_text(&r["sizeGB"]), if b(r, "healed") { ", healed" } else { "" }));
                    } else if waiting {
                        widgets::badge(ui, Status::Off, "Waiting for the Models coder");
                    } else {
                        widgets::badge(ui, Status::Off, "Not made");
                    }
                    kit::muted(ui, &format!("{} bits a weight", kit::num_text(&r["bits"])));
                    ui.end_row();
                }
            });
            if let Some((id, on)) = flip { if on { self.make.push(id) } else { self.make.retain(|x| *x != id) } }
            for k in ["wickbook", "trellis"] { if !b(&specs[k], "ready") { kit::muted(ui, s(&specs[k], "waiting")); } }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(heal_ready, |ui| ui.checkbox(&mut self.heal_rungs, "Heal the WickBook and trellis rungs"));
                if !heal_ready { kit::muted(ui, s(&specs["heal"], "waiting")); }
            });
            if self.heal_rungs && heal_ready {
                ui.horizontal(|ui| { ui.label("Lesson set for the heal"); ui.text_edit_singleline(&mut self.heal_lessons); });
            }
            if !b(&self.view["tools"], "quantize") { kit::error(ui, "llama-quantize isn't in the Lab's engine folder, so stock rungs can't be made (Settings, Engine)."); }
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Make the ladder" }, busy || (self.make.is_empty() && !self.heal_rungs) || net.busy("ladder")) { self.ladder(net); }
                if kit::act(ui, Kind::Ghost, "Free the disk", busy || net.busy("clear")) { net.post("clear", "/api/lab/dials/clear", json!({ "model": self.model })); }
            });
            kit::muted(ui, "Free the disk removes the rungs, the last assembled file and the saved reference odds. The history and heatmap stay.");
        });
    }

    fn dials_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        let mut changed = false;
        let rung_items: Vec<(String, String)> = std::iter::once((String::new(), format!("Base ({})", self.rung_label(s(&self.view, "base")))))
            .chain(self.rungs().iter().filter(|r| s(r, "method") != "source").map(|r| (s(r, "id").to_string(), format!("{}{}", s(r, "label"), if b(r, "here") { "" } else { " (not made)" }))))
            .collect();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Dials", BODY));
            egui::Grid::new("dials-parts").num_columns(3).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                for p in arr(&self.view, "parts").to_vec() {
                    let id = s(&p, "id").to_string();
                    ui.label(s(&p, "label"));
                    let mut v = self.parts.get(&id).and_then(Value::as_str).unwrap_or("").to_string();
                    if kit::pick(ui, &format!("dials-part-{id}"), &mut v, &rung_items, "Base") { self.set_part(net, &id, &v); }
                    let layers = self.parts.keys().filter(|k| k.starts_with(&format!("{id}."))).count();
                    ui.horizontal(|ui| {
                        kit::muted(ui, &format!("{} B weights, {} GB in the model", kit::num_text(&p["paramsB"]), kit::num_text(&p["sourceGB"])));
                        if layers > 0 {
                            kit::muted(ui, &format!("{layers} layers set from the heatmap"));
                            if kit::act(ui, Kind::Ghost, "Clear", false) { self.parts.retain(|k, _| !k.starts_with(&format!("{id}."))); changed = true; }
                        }
                    });
                    ui.end_row();
                }
            });
            ui.add_space(SPACE[1]);
            let experts = n(&self.view["model"], "experts") as u32;
            let used = n(&self.view["model"], "used") as u32;
            if experts > 0 {
                let can = b(&self.view, "usageMap");
                ui.horizontal(|ui| {
                    ui.label("Experts cut per layer");
                    ui.add_enabled_ui(can, |ui| { if ui.add(egui::Slider::new(&mut self.cut, 0..=experts.saturating_sub(used.max(1)))).changed() { changed = true; } });
                    kit::muted(ui, &format!("of {experts}, the least used first (0 bits)"));
                });
                if !can { kit::muted(ui, "Needs the usage map's counts first (Interpretability, Expert usage)."); }
            }
            if arr(&self.view, "parts").iter().any(|p| s(p, "id") == "table") {
                let can = self.engine_has("tableKeep") && b(&self.view, "tableRows");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Word-pair table rows kept");
                    ui.add_enabled_ui(can, |ui| {
                        for t in arr(&self.view, "tiers").to_vec() {
                            let id = s(&t, "id").to_string();
                            let mut keep = !self.drop.contains(&id);
                            if ui.checkbox(&mut keep, s(&t, "label")).changed() { if keep { self.drop.retain(|x| *x != id) } else { self.drop.push(id) } changed = true; }
                        }
                    });
                });
                if !self.engine_has("tableKeep") { kit::muted(ui, "Dropping rows needs the engine's table row mask (Lamplight ask A11)."); } else if !b(&self.view, "tableRows") { kit::muted(ui, "Dropping rows needs the row-use counts from the Models project."); }
            }
            let heal_any = self.rungs().iter().any(|r| b(r, "healed"));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(heal_any || self.heal, |ui| { if widgets::switch(ui, &mut self.heal).changed() { changed = true; } });
                ui.label("Heal");
                kit::muted(ui, if heal_any { "Uses the healed copy of each WickBook or trellis rung." } else { "No healed rungs yet. Heal them on the ladder." });
            });
            let lookup_ok = b(&self.view, "lookup");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(lookup_ok || self.lookup, |ui| { if widgets::switch(ui, &mut self.lookup).changed() { changed = true; } });
                ui.label("Knowledge lookup");
                kit::muted(ui, if lookup_ok { "The held-out jobs can call lookup on the knowledge library." } else { "No knowledge library yet (Settings, Knowledge)." });
            });
            ui.add_space(SPACE[1]);
            let e = &self.estimate;
            if e.is_object() {
                ui.label(RichText::new(format!("About {} GB, {} bits a weight", kit::num_text(&e["sizeGB"]), kit::num_text(&e["bitsPerWeight"]))).size(BODY));
                kit::problems_notes(ui, e);
            }
            let held = &self.view["heldOut"];
            kit::muted(ui, &if n(held, "scored") > 0.0 { format!("The quick test: drift from the full model, then {} held-out jobs.", (n(held, "scored") as usize).min(12)) } else { "The quick test: drift from the full model. No held-out jobs can be scored yet, so jobs are skipped.".to_string() });
            let ok = e.is_object() && arr(e, "problems").is_empty();
            if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Score this setting" }, busy || !ok || net.busy("score")) { self.score(net, false); }
        });
        if changed { self.changed(net); }
    }

    fn heatmap_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        let map = self.view["heatmap"].clone();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Loss per part", BODY));
            kit::muted(ui, "A sweep moves one part at a time to each made rung, with everything else at the base, and measures drift (KLD against the full model). Darker means more loss. Click a cell to set that part to that width.");
            ui.horizontal(|ui| {
                let mut by = self.by.clone();
                ui.radio_value(&mut by, "kind".to_string(), "By part");
                ui.radio_value(&mut by, "layer".to_string(), "By part and layer");
                if by != self.by { self.by = by; self.replan_sweep(net); }
            });
            let p = &self.sweep_plan;
            if p.is_object() {
                if arr(p, "problems").is_empty() { kit::muted(ui, &format!("{} settings, about {} minutes on this computer. {}", kit::num_text(&p["cells"]), kit::num_text(&p["minutes"]), s(p, "note"))); } else { kit::problems_notes(ui, p); }
            }
            let ok = p.is_object() && arr(p, "problems").is_empty();
            if kit::act(ui, Kind::Secondary, if busy { "The Lab is busy" } else { "Run the sweep" }, busy || !ok || net.busy("sweep")) { self.sweep(net, false); }
            if !map.is_object() { kit::muted(ui, "No sweep yet."); return; }
            ui.add_space(SPACE[1]);
            let rungs = arr(&map, "rungs").to_vec();
            let rows = arr(&map, "rows").to_vec();
            let top = rows.iter().flat_map(|r| r["cells"].as_object().into_iter().flat_map(|c| c.values().filter_map(|x| x["kld"].as_f64()))).fold(0.0f64, f64::max);
            let base = &map["base"];
            kit::muted(ui, &format!("Base: {}, KLD {}{}", self.rung_label(s(base, "rung")), f(&base["drift"], "kld", 4), if s(&map, "state") == "running" { ". Still running; cells fill in as they finish." } else { "" }));
            let t = widgets::theme(ui);
            let mut set = None;
            egui::ScrollArea::horizontal().id_salt("dials-heat").show(ui, |ui| {
                egui::Grid::new("dials-heat-grid").num_columns(rungs.len() + 1).spacing([2.0, 2.0]).show(ui, |ui| {
                    ui.label("");
                    for r in &rungs { ui.label(RichText::new(s(r, "label")).size(SMALL)); }
                    ui.end_row();
                    for row in &rows {
                        let rid = s(row, "id");
                        ui.label(RichText::new(s(row, "label")).size(SMALL));
                        for r in &rungs {
                            let c = &row["cells"][s(r, "id")];
                            let kld = c["kld"].as_f64();
                            let chosen = self.parts.get(rid).and_then(Value::as_str) == Some(s(r, "id"));
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(72.0, 22.0), egui::Sense::click());
                            ui.painter().rect_filled(rect, egui::CornerRadius::same(3), match kld { Some(k) => heat(&t, k, top), None => t.surface });
                            if chosen { ui.painter().rect_stroke(rect, egui::CornerRadius::same(3), egui::Stroke::new(2.0_f32, t.accent), egui::StrokeKind::Inside); }
                            let words = kld.map(|k| format!("{k:.4}")).unwrap_or_else(|| "-".into());
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, words, egui::FontId::proportional(SMALL), t.text);
                            let resp = resp.on_hover_text(format!("KLD {}, same top token {}%, perplexity {} ({}%), {} GB", f(c, "kld", 4), f(c, "sameTop", 1), f(c, "ppl", 2), f(c, "step", 1), f(c, "sizeGB", 1)));
                            if resp.clicked() && kld.is_some() { set = Some((rid.to_string(), s(r, "id").to_string())); }
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some((part, rung)) = set { self.set_part(net, &part, &rung); }
        });
    }

    fn history_card(&mut self, ui: &mut Ui, net: &mut Net) {
        let hist = arr(&self.view, "history").to_vec();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("History", BODY));
            if hist.is_empty() { kit::muted(ui, "Every setting you score is kept here."); return; }
            let mut load = None;
            egui::Grid::new("dials-history").num_columns(9).striped(true).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
                for h in ["Setting", "Size GB", "Bits a weight", "KLD", "Same top token", "Perplexity step", "Jobs", "Quality bar", ""] { ui.label(RichText::new(h).size(SMALL)); }
                ui.end_row();
                for (i, h) in hist.iter().enumerate().rev() {
                    let st = &h["setting"];
                    let mut what: Vec<String> = st["parts"].as_object().map(|m| m.iter().map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or(""))).collect()).unwrap_or_default();
                    if n(st, "cut") > 0.0 { what.push(format!("{} experts cut", n(st, "cut"))); }
                    if !kit::strs(st, "drop").is_empty() { what.push(format!("table drops {}", kit::strs(st, "drop").join(", "))); }
                    if b(st, "heal") { what.push("heal".into()); }
                    if b(st, "lookup") { what.push("lookup".into()); }
                    ui.label(RichText::new(if what.is_empty() { "All at the base".into() } else { what.join(", ") }).size(SMALL));
                    ui.label(kit::num_text(&h["sizeGB"]));
                    ui.label(kit::num_text(&h["bitsPerWeight"]));
                    let d = &h["drift"];
                    ui.label(f(d, "kld", 4));
                    ui.label(format!("{}%", f(d, "sameTop", 1)));
                    ui.label(format!("{}%", f(d, "step", 1)));
                    let j = &h["jobs"];
                    ui.label(if j.is_object() { format!("{} of {}", kit::num_text(&j["right"]), kit::num_text(&j["of"])) } else { "-".into() });
                    match s(d, "bar") { "passes" => widgets::badge(ui, Status::Ok, "Passes"), "jobs check" => widgets::badge(ui, Status::Warn, "Jobs check"), "fails" => widgets::badge(ui, Status::Bad, "Fails"), _ => ui.label("-") };
                    if kit::act(ui, Kind::Ghost, "Load", false) { load = Some(i); }
                    ui.end_row();
                }
            });
            if let Some(i) = load { let st = hist[i]["setting"].clone(); self.load_setting(net, &st); }
        });
    }

    fn engine_card(&self, ui: &mut Ui) {
        kit::fold(ui, "dials-engine", "Engine features", |ui| {
            for e in arr(&self.view, "engine") {
                ui.horizontal(|ui| {
                    widgets::badge(ui, if b(e, "here") { Status::Ok } else { Status::Off }, if b(e, "here") { "Available" } else { "Not in this engine" });
                    ui.label(s(e, "what"));
                });
                kit::muted(ui, &format!("{} Looked for: {}.", s(e, "ask"), s(e, "key")));
            }
            if b(&self.view, "routerBias") { kit::muted(ui, "This model's router has a bias, so cut experts are masked in the file itself and the drift check sees the cut."); }
        });
    }
}

impl Tool for Dials {
    fn id(&self) -> &'static str { "dials" }
    fn title(&self) -> &'static str { "Quality dials" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "settings" }

    fn load(&mut self, net: &mut Net) { self.reload(net); if !self.model.is_empty() { self.replan_sweep(net); } }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        let mine = s(&ev["run"], "kind").starts_with("dials");
        if s(ev, "type") == "lab-done" || (mine && s(&ev["run"], "state") != "running") { self.reload(net); self.replan_sweep(net); }
    }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "view" => match r {
                Ok(v) => {
                    if v.get("estimate").is_some() { self.estimate = v["estimate"].clone(); }
                    self.view = v;
                }
                Err(e) => self.msg = e,
            },
            t if t.strip_prefix("estimate:").and_then(|x| x.parse::<u64>().ok()) == Some(self.seq) => {
                self.estimate = match r { Ok(v) => v, Err(e) => json!({ "problems": [e] }) };
            }
            "sweep-plan" => self.sweep_plan = match r { Ok(v) => v, Err(e) => json!({ "problems": [e] }) },
            "score" => self.started(r, Pending::Score, net),
            "sweep" => self.started(r, Pending::Sweep, net),
            "ladder" => { match r { Ok(_) => self.make.clear(), Err(e) => self.msg = e } net.reload_lab = true; }
            "clear" => { match r { Ok(_) => self.note = "Freed. The history and heatmap stay.".into(), Err(e) => self.msg = e } self.reload(net); self.replan_sweep(net); }
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::title(ui, "Quality dials", "Flip every cut and squeeze choice for one model and see where quality drops. Each part is coded at every width once; a setting is assembled from those pieces in seconds and scored with the quick test.");
        if common::runs(ui, lab, &["dials-ladder", "dials-score", "dials-sweep"], net.busy("stop")) { net.post("stop", "/api/lab/stop", json!({})); }
        let busy = common::lab_busy(lab) || b(&self.view, "busy") && arr(lab, "runs").is_empty();
        self.model_card(ui, net);
        if let Some((what, names)) = self.unload.clone() {
            if let Some(go) = common::unload_offer(ui, &names, net.any_busy()) {
                self.unload = None;
                if go { match what { Pending::Score => self.score(net, true), Pending::Sweep => self.sweep(net, true) } }
            }
        }
        kit::error(ui, &self.msg);
        if !self.note.is_empty() { kit::muted(ui, &self.note); }
        if self.model.is_empty() || !self.view["model"].is_object() { return; }
        ui.add_space(SPACE[1]);
        self.dials_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.heatmap_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.history_card(ui, net);
        ui.add_space(SPACE[1]);
        self.ladder_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.engine_card(ui);
    }
}
