//! Quality dials: see where a model loses quality, part by part (the Models project's spec, Bob
//! app/model-lab/specs/quality-dials/). Every part is coded once at each width and kept as a piece; a setting of the
//! dials is put together from pieces and measured with the quick drift (and, on a button, the 12 quick jobs). The
//! model map shows every part (layers down, kinds across, the tables on top); a cell opens its dial, an experts cell
//! opens the expert grid with cut switches. Sweeps lower (or raise) one cell at a time and colour the map. Brain side:
//! brain/src/lab_dials.rs and lab_dials_run.rs. Routes: POST /api/lab/dials, /api/lab/dials/{estimate, name, clear,
//! fill, drift, jobs, sweep/plan, sweep, save}, /api/lab/stop.
use super::ladder::common;
use crate::kit::{self, arr, b, n, s, Group, Net, Tool};
use egui::{Color32, RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind, Status};
use serde_json::{json, Map, Value};

/// What the graphics card offer is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending { Fill, Drift, Jobs, Sweep }

/// Seconds after the last dial move before the quick drift starts by itself.
pub const SETTLE: f64 = 1.0;

pub struct Dials {
    /// The model (a brain id), empty until picked.
    pub model: String,
    /// The brain's last /api/lab/dials answer.
    pub view: Value,
    /// The setting being dialled, in the spec's shape (setting.schema.json); the brain fills in version and parent.
    pub setting: Value,
    /// The last estimate of the setting (size, problems, the pick of every part, its saved run).
    pub estimate: Value,
    seq: u64,
    /// Stock widths ticked to fill.
    pub fill: Vec<String>,
    /// The cell whose dial is open: a part name, or "experts:<layer>".
    pub open: String,
    /// Sweeps: "lower" or "raise"; "layer", "kind", "layer:N" or "table-keep"; and the width moved to.
    pub mode: String,
    pub by: String,
    pub to: String,
    pub sweep_plan: Value,
    /// Measure the drift by itself about a second after the dials stop.
    pub auto: bool,
    /// When the dials last moved (egui time), while a drift is owed.
    pub owed: Option<f64>,
    /// Two runs' hashes to compare.
    pub compare: Vec<String>,
    pub save_name: String,
    pub name_edit: String,
    pub unload: Option<(Pending, Vec<String>)>,
    pub msg: String,
    pub note: String,
}

impl Default for Dials {
    fn default() -> Self {
        Dials {
            model: String::new(), view: Value::Null, setting: base_setting(), estimate: Value::Null, seq: 0, fill: vec![], open: String::new(),
            mode: "lower".into(), by: "layer".into(), to: String::new(), sweep_plan: Value::Null, auto: true, owed: None, compare: vec![],
            save_name: String::new(), name_edit: String::new(), unload: None, msg: String::new(), note: String::new(),
        }
    }
}

fn base_setting() -> Value { json!({ "base": { "method": "stock", "type": "Q8_0" } }) }

/// A pick's key for the pickers: "" (no pick), "full", "stock:Q4_K", "trellis:TRL3".
pub fn pick_key(p: &Value) -> String {
    match s(p, "method") { "" => String::new(), "full" => "full".into(), m => format!("{m}:{}", s(p, "type")) }
}

pub fn key_pick(k: &str) -> Value {
    match k.split_once(':') { Some((m, t)) => json!({ "method": m, "type": t }), None if k == "full" => json!({ "method": "full" }), None => Value::Null }
}

fn pick_words(p: &Value) -> String { match s(p, "method") { "full" => "Full".into(), _ => s(p, "type").to_string() } }

/// A sequential colour for a drift: the surface for none, the danger colour at `top` and above (log scale, so small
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

fn drift_words(d: &Value) -> String {
    if d.get("kld").and_then(Value::as_f64).is_none() { return "-".into(); }
    format!("{} ± {}, same top {}%", f(d, "kld", 4), f(d, "pm", 4), f(d, "sameTop", 1))
}

fn verdict_badge(ui: &mut Ui, v: &str) {
    match v {
        "closer" => widgets::badge(ui, Status::Ok, "Closer than the bar file"),
        "same" => widgets::badge(ui, Status::Ok, "Same as the bar file"),
        "further" => widgets::badge(ui, Status::Bad, "Further than the bar file"),
        "finalist" => widgets::badge(ui, Status::Ok, "Finalist: worth the full checks"),
        "drop" => widgets::badge(ui, Status::Bad, "Drop"),
        "ok" => widgets::badge(ui, Status::Ok, "Jobs ok"),
        "fault" => widgets::badge(ui, Status::Warn, "Jobs fault"),
        "not measured" => widgets::badge(ui, Status::Off, "Not measured"),
        _ => widgets::badge(ui, Status::Off, "Not measured"),
    };
}

impl Dials {
    fn reload(&mut self, net: &mut Net) {
        let body = if self.model.is_empty() { json!({}) } else { json!({ "model": self.model, "setting": self.setting }) };
        net.post("view", "/api/lab/dials", body);
    }

    pub fn pick(&mut self, net: &mut Net, model: &str) {
        *self = Dials { model: model.to_string(), view: self.view.clone(), seq: self.seq, auto: self.auto, ..Default::default() };
        self.reload(net);
        self.replan_sweep(net);
    }

    /// After any dial moves: the size, the picks, what stands in the way, and a drift owed.
    pub fn changed(&mut self, net: &mut Net) {
        if self.model.is_empty() { return; }
        self.seq += 1;
        self.owed = Some(f64::NAN);
        net.post(&format!("estimate:{}", self.seq), "/api/lab/dials/estimate", json!({ "model": self.model, "setting": self.setting }));
    }

    pub fn replan_sweep(&mut self, net: &mut Net) {
        if self.model.is_empty() { return; }
        net.post("sweep-plan", "/api/lab/dials/sweep/plan", self.sweep_body(None));
    }

    fn sweep_body(&self, unload: Option<bool>) -> Value {
        let mut v = json!({ "model": self.model, "setting": self.setting, "mode": self.mode, "by": self.by });
        if !self.to.is_empty() { v["to"] = key_pick(&self.to); }
        if let Some(u) = unload { v["unload"] = json!(u); }
        v
    }

    /// Sets the base (a pick key).
    pub fn set_base(&mut self, net: &mut Net, key: &str) {
        self.setting["base"] = key_pick(key);
        self.changed(net);
    }

    /// Sets a group's pick ("" takes it out). Later groups win, so a group set again moves to the end.
    pub fn set_group(&mut self, net: &mut Net, group: &str, key: &str) {
        let mut g: Vec<Value> = arr(&self.setting, "groups").iter().filter(|x| s(x, "group") != group).cloned().collect();
        if !key.is_empty() { g.push(json!({ "group": group, "pick": key_pick(key) })); }
        if g.is_empty() { self.setting.as_object_mut().map(|o| o.remove("groups")); } else { self.setting["groups"] = Value::Array(g); }
        self.changed(net);
    }

    pub fn group_key(&self, group: &str) -> String {
        arr(&self.setting, "groups").iter().find(|x| s(x, "group") == group).map(|x| pick_key(&x["pick"])).unwrap_or_default()
    }

    /// Sets one part's pick ("" takes it out).
    pub fn set_part(&mut self, net: &mut Net, part: &str, key: &str) {
        let mut parts = self.setting.get("parts").and_then(Value::as_object).cloned().unwrap_or_default();
        if key.is_empty() { parts.remove(part); } else { parts.insert(part.to_string(), key_pick(key)); }
        self.put("parts", parts);
        self.changed(net);
    }

    fn put(&mut self, k: &str, m: Map<String, Value>) {
        if m.is_empty() { self.setting.as_object_mut().map(|o| o.remove(k)); } else { self.setting[k] = Value::Object(m); }
    }

    pub fn is_cut(&self, layer: u64, expert: u64) -> bool {
        arr(&self.setting["experts"], "cut").iter().any(|c| n(c, "layer") as u64 == layer && n(c, "expert") as u64 == expert)
    }

    /// Cuts an expert (0 bits, never picked) or puts it back.
    pub fn set_cut(&mut self, net: &mut Net, layer: u64, expert: u64, cut: bool) {
        let mut list: Vec<Value> = arr(&self.setting["experts"], "cut").iter().filter(|c| !(n(c, "layer") as u64 == layer && n(c, "expert") as u64 == expert)).cloned().collect();
        if cut { list.push(json!({ "layer": layer, "expert": expert })); }
        let mut ex = self.setting.get("experts").and_then(Value::as_object).cloned().unwrap_or_default();
        if list.is_empty() { ex.remove("cut"); } else { ex.insert("cut".into(), Value::Array(list)); }
        self.put("experts", ex);
        self.changed(net);
    }

    pub fn set_switch(&mut self, net: &mut Net, k: &str, on: bool) {
        if on { self.setting[k] = json!(true); } else { self.setting.as_object_mut().map(|o| o.remove(k)); }
        self.changed(net);
    }

    /// The share of the word-pair table's rows kept (100 keeps every row).
    pub fn set_keep_top(&mut self, net: &mut Net, top: u32) {
        let mut t = self.setting.get("tables").and_then(Value::as_object).cloned().unwrap_or_default();
        if top >= 100 { t.remove("keep_top"); } else { t.insert("keep_top".into(), json!(top)); }
        self.put("tables", t);
        self.changed(net);
    }

    pub fn load_setting(&mut self, net: &mut Net, st: &Value) {
        let mut s2 = st.clone();
        if let Some(o) = s2.as_object_mut() { o.remove("version"); o.remove("parent"); }
        self.setting = s2;
        self.changed(net);
    }

    pub fn fill_pieces(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("fill", "/api/lab/dials/fill", json!({ "model": self.model, "types": self.fill, "unload": unload }));
    }

    pub fn drift(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        self.owed = None;
        net.post("drift", "/api/lab/dials/drift", json!({ "model": self.model, "setting": self.setting, "unload": unload }));
    }

    pub fn jobs(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("jobs", "/api/lab/dials/jobs", json!({ "model": self.model, "setting": self.setting, "unload": unload }));
    }

    pub fn sweep(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("sweep", "/api/lab/dials/sweep", self.sweep_body(Some(unload)));
    }

    pub fn save(&mut self, net: &mut Net) {
        self.msg.clear();
        net.post("save", "/api/lab/dials/save", json!({ "model": self.model, "setting": self.setting, "name": self.save_name }));
    }

    pub fn name_run(&mut self, net: &mut Net, hash: &str, name: &str) {
        net.post("name", "/api/lab/dials/name", json!({ "model": self.model, "hash": hash, "name": name }));
    }

    /// The stock widths every part has a piece of, as picker items, with Full first.
    fn made_items(&self, empty: &str) -> Vec<(String, String)> {
        let mut out = vec![(String::new(), empty.to_string()), ("full".into(), "Full (the parent's own bytes)".into())];
        for p in arr(&self.view, "pieces") {
            let key = format!("{}:{}", s(p, "method"), s(p, "type"));
            let whole = n(p, "have") >= n(p, "of") && n(p, "of") > 0.0;
            let words = if whole { s(p, "type").to_string() } else if s(p, "method") == "stock" { format!("{} (fill first)", s(p, "type")) } else { format!("{} (waiting)", s(p, "type")) };
            out.push((key, words));
        }
        out
    }

    fn started(&mut self, r: Result<Value, String>, what: Pending, net: &mut Net) {
        match r {
            Ok(v) => match common::need_unload(&v) { Some(names) => { self.unload = Some((what, names)); self.owed = None; } None => self.unload = None },
            Err(e) => self.msg = e,
        }
        net.reload_lab = true;
    }

    fn run(&self) -> &Value { if self.estimate.is_object() { &self.estimate["run"] } else { &self.view["run"] } }

    fn ask_here(&self, id: &str) -> bool { arr(&self.view, "asks").iter().any(|a| s(a, "id") == id && b(a, "here")) }

    /// The newest sweep's change at a cell of the map: its own part, its layer or its kind.
    fn sweep_at(&self, part: &str, layer: Option<u64>, kind: &str) -> Option<f64> {
        let sw = arr(&self.view, "sweeps").last()?;
        let rows = arr(sw, "rows");
        let find = |id: &str| rows.iter().find(|r| s(r, "id") == id).and_then(|r| r.get("delta").and_then(Value::as_f64));
        find(&format!("part:{part}")).or_else(|| layer.and_then(|l| find(&format!("layer:{l}")))).or_else(|| find(&format!("kind:{kind}")))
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
            if models.is_empty() && !self.view.is_null() { kit::muted(ui, "The dials start from a full-size model (BF16, F16 or F32), the parent every piece is coded from. Bring one in with Full-size models."); }
            kit::error(ui, s(&self.view, "problem"));
        });
    }

    fn pieces_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Pieces", BODY));
            kit::muted(ui, "Every part coded once at each width. A setting is put together from these pieces by copying, so they are made once per model.");
            let mut flip = None;
            egui::Grid::new("dials-pieces").num_columns(3).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                for p in arr(&self.view, "pieces").to_vec() {
                    let ty = s(&p, "type").to_string();
                    let stock = s(&p, "method") == "stock";
                    let whole = n(&p, "have") >= n(&p, "of") && n(&p, "of") > 0.0;
                    let mut on = self.fill.contains(&ty);
                    ui.add_enabled_ui(stock && !whole, |ui| { if ui.checkbox(&mut on, &ty).changed() { flip = Some((ty.clone(), on)); } });
                    if whole { widgets::badge(ui, Status::Ok, "Made"); } else if stock { widgets::badge(ui, Status::Off, &format!("{} of {} parts", kit::num_text(&p["have"]), kit::num_text(&p["of"]))); } else { widgets::badge(ui, Status::Off, "Waiting for the Models coder"); }
                    kit::muted(ui, &if stock { format!("{} bits a weight", kit::num_text(&p["bits"])) } else { "Trellis".into() });
                    ui.end_row();
                }
            });
            if let Some((t, on)) = flip { if on { self.fill.push(t) } else { self.fill.retain(|x| *x != t) } }
            if !b(&self.view["specs"]["cache"], "ready") { kit::muted(ui, s(&self.view["specs"]["cache"], "waiting")); }
            if !b(&self.view["tools"], "quantize") { kit::error(ui, "llama-quantize isn't in the Lab's engine folder, so stock pieces can't be made (Settings, Engine)."); }
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Make the pieces" }, busy || self.fill.is_empty() || net.busy("fill")) { self.fill_pieces(net, false); }
                if kit::act(ui, Kind::Ghost, "Free the disk", busy || net.busy("clear")) { net.post("clear", "/api/lab/dials/clear", json!({ "model": self.model })); }
            });
            kit::muted(ui, "Free the disk removes the pieces and the quick reference odds. Measured settings, bar files and sweeps stay.");
        });
    }

    fn totals_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        let e = self.estimate.clone();
        let run = self.run().clone();
        let bar = if e.is_object() { e["bar"].clone() } else { self.view["bar"].clone() };
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} GB, {} bits a weight", kit::num_text(&e["sizeGB"]), kit::num_text(&e["bitsPerWeight"]))).size(BODY).strong());
                ui.separator();
                ui.label("Predicted: waiting for the WickBook ladder");
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Drift {}", drift_words(&run["drift"])));
                if let Some(v) = run["verdict"]["drift"].as_str() { verdict_badge(ui, v); }
            });
            if run["base"]["drift"].is_object() { kit::muted(ui, &format!("Base file ({}): {}", s(&run["base"], "type"), drift_words(&run["base"]["drift"]))); }
            if bar.is_object() {
                let r = &bar["result"]["drift"];
                kit::muted(ui, &format!("Bar file: the whole {} file{}", s(&bar, "type"), if r.is_object() { format!(", {}", drift_words(r)) } else { ", not measured yet".into() }));
            }
            if run["cut"].is_object() { kit::muted(ui, &format!("The cut's cost: {} (the same file measured the server way, without and with the cut)", f(&run["cut"], "cost", 4))); }
            let jv = &run["jobsVerdict"];
            if jv.is_object() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Jobs: {} of {} passed", kit::num_text(&jv["passed"]), kit::num_text(&jv["of"])));
                    verdict_badge(ui, s(jv, "verdict"));
                    kit::muted(ui, s(jv, "why"));
                });
            }
            if let Some(r) = run["result"].as_str() { verdict_badge(ui, r); }
            if e.is_object() { kit::problems_notes(ui, &e); }
            let ok = e.is_object() && arr(&e, "problems").is_empty();
            ui.horizontal(|ui| {
                if widgets::switch(ui, &mut self.auto).changed() && !self.auto { self.owed = None; }
                ui.label("Measure the drift as I turn the dials");
            });
            let qj = self.view["quickJobs"].clone();
            let qj = &qj;
            let runnable = n(qj, "runnable") > 0.0;
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Measure the drift" }, busy || !ok || net.busy("drift")) { self.drift(net, false); }
                if runnable && kit::act(ui, Kind::Secondary, "Run the 12 quick jobs", busy || !ok || net.busy("jobs")) { self.jobs(net, false); }
                if !runnable { widgets::badge(ui, Status::Off, "Jobs not run"); }
            });
            if !runnable {
                kit::muted(ui, "The 12 quick-check jobs are tool jobs, scored by their own scorers, and the Lab has no tool-job runner yet. The quick check is drift only until it does.");
            } else if !arr(qj, "missing").is_empty() {
                kit::muted(ui, &format!("{} of the 12 quick-check jobs aren't in your held-out file as one-prompt jobs, so the jobs result shows as a fault.", arr(qj, "missing").len()));
            }
            kit::muted(ui, "Drift: wikitext-2 test, the first 4 chunks of 2048 tokens, against the full model's saved odds. Jobs: the 12 quick-check jobs, once, on this setting and the bar file.");
        });
    }

    fn dials_card(&mut self, ui: &mut Ui, net: &mut Net) {
        let items = self.made_items("Base");
        let base_items: Vec<(String, String)> = items.iter().skip(1).cloned().collect();
        let groups: Vec<(&str, &str)> = [("attn", "Attention"), ("linattn", "Linear attention"), ("ffn", "Feed-forward"), ("experts", "Experts")]
            .into_iter()
            .filter(|(g, _)| arr(&self.view, "parts").iter().any(|p| part_group(s(p, "kind")) == *g))
            .collect();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Dials", BODY));
            egui::Grid::new("dials-groups").num_columns(2).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                ui.label("Every part");
                let mut k = pick_key(&self.setting["base"]);
                if kit::pick(ui, "dials-base", &mut k, &base_items, "Q8_0") { self.set_base(net, &k); }
                ui.end_row();
                for (g, label) in &groups {
                    ui.label(*label);
                    let mut k = self.group_key(g);
                    if kit::pick(ui, &format!("dials-group-{g}"), &mut k, &items, "Base") { self.set_group(net, g, &k); }
                    ui.end_row();
                }
            });
            kit::muted(ui, "Most specific wins: every part, then a group, then the cell you set on the map.");
            if arr(&self.view, "parts").iter().any(|p| s(p, "kind") == "wordpair") {
                let can = self.ask_here("A11");
                let mut top = self.setting["tables"].get("keep_top").and_then(Value::as_u64).unwrap_or(100) as u32;
                ui.horizontal(|ui| {
                    ui.label("Word-pair table rows kept");
                    ui.add_enabled_ui(can, |ui| { if ui.add(egui::Slider::new(&mut top, 1..=100).suffix("%")).drag_stopped() { self.set_keep_top(net, top); } });
                });
                if !can { kit::muted(ui, "Dropping rows needs Lamplight's table row mask and row counts (asks A11, A11b) in this engine."); }
            }
            let heal_ready = b(&self.view["specs"]["heal"], "ready");
            let mut heal = b(&self.setting, "heal");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(heal_ready || heal, |ui| { if widgets::switch(ui, &mut heal).changed() { self.set_switch(net, "heal", heal); } });
                ui.label("Heal");
                kit::muted(ui, "Uses a healed copy of this exact setting. Heal applies to trellis and WickBook parts, which wait on the Models coders.");
            });
            let mut lookup = b(&self.setting, "lookup");
            ui.horizontal(|ui| {
                if widgets::switch(ui, &mut lookup).changed() { self.set_switch(net, "lookup", lookup); }
                ui.label("Knowledge lookup");
                kit::muted(ui, "The quick jobs can call lookup on the knowledge library. Drift doesn't change.");
            });
        });
    }

    fn map_card(&mut self, ui: &mut Ui, net: &mut Net) {
        let parts = arr(&self.view, "parts").to_vec();
        let picks = self.estimate["picks"].clone();
        let mut kinds: Vec<String> = vec![];
        for p in parts.iter().filter(|p| p["layer"].is_u64()) { if !kinds.iter().any(|k| k == s(p, "kind")) { kinds.push(s(p, "kind").to_string()); } }
        let layers = n(&self.view["model"], "layers") as u64;
        let tables: Vec<Value> = parts.iter().filter(|p| !p["layer"].is_u64()).cloned().collect();
        let top = arr(&self.view, "sweeps").last().map(|sw| arr(sw, "rows").iter().filter_map(|r| r["delta"].as_f64()).fold(0.0f64, f64::max)).unwrap_or(0.0);
        let mut open = None;
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Model map", BODY));
            kit::muted(ui, "Rows are layers, columns are kinds of part, the tables are on top. A cell shows its width, coloured by the newest sweep (darker loses more). Click a cell to set it; click an experts cell to cut experts.");
            let t = widgets::theme(ui);
            let mut cell = |ui: &mut Ui, id: String, words: String, delta: Option<f64>, hover: String| {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(84.0, 22.0), egui::Sense::click());
                ui.painter().rect_filled(rect, egui::CornerRadius::same(3), match delta { Some(d) => heat(&t, d, top), None => t.surface });
                if self.open == id { ui.painter().rect_stroke(rect, egui::CornerRadius::same(3), egui::Stroke::new(2.0_f32, t.accent), egui::StrokeKind::Inside); }
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, words, egui::FontId::proportional(SMALL), t.text);
                if resp.on_hover_text(hover).clicked() { open = Some(id); }
            };
            egui::ScrollArea::both().id_salt("dials-map").max_height(420.0).show(ui, |ui| {
                egui::Grid::new("dials-map-grid").num_columns(kinds.len().max(tables.len()) + 1).spacing([2.0, 2.0]).show(ui, |ui| {
                    ui.label(RichText::new("Tables").size(SMALL));
                    for p in &tables {
                        let name = s(p, "name").to_string();
                        let d = self.sweep_at(&name, None, s(p, "kind"));
                        cell(ui, name.clone(), format!("{} {}", s(p, "kind"), picks[&name].as_str().unwrap_or("-")), d, format!("{name}: drift change {}", d.map(|x| format!("{x:.4}")).unwrap_or("-".into())));
                    }
                    ui.end_row();
                    ui.label("");
                    for k in &kinds { ui.label(RichText::new(k).size(SMALL)); }
                    ui.end_row();
                    for l in 0..layers {
                        ui.label(RichText::new(format!("Layer {l}")).size(SMALL));
                        for k in &kinds {
                            let name = format!("blk.{l}.{k}");
                            if !parts.iter().any(|p| s(p, "name") == name) { ui.label(""); continue; }
                            let d = self.sweep_at(&name, Some(l), k);
                            let words = picks[&name].as_str().unwrap_or("-").to_string();
                            let words = if k.ends_with("_exps") { let c = arr(&self.setting["experts"], "cut").iter().filter(|c| n(c, "layer") as u64 == l).count(); if c > 0 { format!("{words}, {c} cut") } else { words } } else { words };
                            let id = if k.ends_with("_exps") { format!("experts:{l}") } else { name.clone() };
                            cell(ui, id, words, d, format!("{name}: drift change {}", d.map(|x| format!("{x:.4}")).unwrap_or("-".into())));
                        }
                        ui.end_row();
                    }
                });
            });
        });
        if let Some(id) = open { self.open = if self.open == id { String::new() } else { id }; }
        if !self.open.is_empty() { self.cell_card(ui, net); }
    }

    fn cell_card(&mut self, ui: &mut Ui, net: &mut Net) {
        let items = self.made_items("As its group");
        let open = self.open.clone();
        kit::card(ui, |ui| {
            if let Some(l) = open.strip_prefix("experts:").and_then(|x| x.parse::<u64>().ok()) {
                ui.label(widgets::strong(&format!("Experts of layer {l}"), BODY));
                let names: Vec<String> = arr(&self.view, "parts").iter().filter(|p| p["layer"].as_u64() == Some(l) && s(p, "kind").ends_with("_exps")).map(|p| s(p, "name").to_string()).collect();
                egui::Grid::new("dials-exp-parts").num_columns(2).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                    for name in &names {
                        ui.label(name);
                        let mut k = self.setting["parts"].get(name).map(pick_key).unwrap_or_default();
                        if kit::pick(ui, &format!("dials-cell-{name}"), &mut k, &items, "As its group") { self.set_part(net, name, &k); }
                        ui.end_row();
                    }
                });
                let experts = n(&self.view["model"], "experts") as u64;
                let usage = self.view["usage"][l as usize].clone();
                kit::muted(ui, "Cut an expert to 0 bits: the router never picks it. Uses come from the usage map when it was run. Bits per expert wait on Lamplight's expert groups (A2, A3); merging waits on the Models coder.");
                egui::Grid::new("dials-experts").num_columns(8).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
                    for e in 0..experts {
                        let mut cut = self.is_cut(l, e);
                        let uses = usage.get(e as usize).and_then(Value::as_f64).map(|u| format!(" ({u:.0})")).unwrap_or_default();
                        if ui.checkbox(&mut cut, format!("{e}{uses}")).changed() { self.set_cut(net, l, e, cut); }
                        if e % 8 == 7 { ui.end_row(); }
                    }
                });
            } else {
                ui.label(widgets::strong(&open, BODY));
                ui.horizontal(|ui| {
                    let mut k = self.setting["parts"].get(&open).map(pick_key).unwrap_or_default();
                    if kit::pick(ui, "dials-cell", &mut k, &items, "As its group") { self.set_part(net, &open, &k); }
                    kit::muted(ui, &format!("Now: {}", self.estimate["picks"][&open].as_str().unwrap_or("-")));
                });
            }
        });
    }

    fn sweep_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        let mut again = false;
        let layers = n(&self.view["model"], "layers") as u64;
        let has_table = arr(&self.view, "parts").iter().any(|p| s(p, "kind") == "wordpair");
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Sweeps", BODY));
            kit::muted(ui, "Lower one cell at a time (or raise one) against this setting and measure each drift. Coarse first: by layer or by kind, then the parts of one layer. Drifts don't add, so each cell is measured on its own.");
            ui.horizontal(|ui| {
                let mut m = self.mode.clone();
                ui.radio_value(&mut m, "lower".to_string(), "Lower one");
                ui.radio_value(&mut m, "raise".to_string(), "Raise one");
                if m != self.mode { self.mode = m; again = true; }
            });
            ui.horizontal(|ui| {
                ui.label("By");
                let mut by_items: Vec<(String, String)> = vec![("layer".into(), "Layer".into()), ("kind".into(), "Kind of part".into())];
                by_items.extend((0..layers).map(|l| (format!("layer:{l}"), format!("The parts of layer {l}"))));
                if has_table { by_items.push(("table-keep".into(), "Word-pair table rows kept".into())); }
                let mut by = self.by.clone();
                if kit::pick(ui, "dials-by", &mut by, &by_items, "Layer") { self.by = by; again = true; }
                if self.by != "table-keep" {
                    ui.label("to");
                    let mut to = self.to.clone();
                    let items = self.made_items(if self.mode == "raise" { "Full" } else { "The smallest made width" });
                    if kit::pick(ui, "dials-to", &mut to, &items, "") { self.to = to; again = true; }
                }
            });
            let p = &self.sweep_plan;
            if p.is_object() {
                if arr(p, "problems").is_empty() { kit::muted(ui, &format!("{} cells, about {} minutes on this computer. {}", kit::num_text(&p["cells"]), kit::num_text(&p["minutes"]), s(p, "note"))); } else { kit::problems_notes(ui, p); }
            }
            let ok = p.is_object() && arr(p, "problems").is_empty();
            if kit::act(ui, Kind::Secondary, if busy { "The Lab is busy" } else { "Run the sweep" }, busy || !ok || net.busy("sweep")) { self.sweep(net, false); }
            let sweeps = arr(&self.view, "sweeps").to_vec();
            if let Some(sw) = sweeps.last() {
                ui.add_space(SPACE[1]);
                kit::muted(ui, &format!("Newest: {} one to {}, by {}. Start: {}.{}", s(sw, "mode"), s(sw, "toWords"), s(sw, "by"), drift_words(&sw["start"]), if s(sw, "state") == "running" { " Still running." } else { "" }));
                let mut rows = arr(sw, "rows").to_vec();
                rows.sort_by(|a, b| n(b, "delta").partial_cmp(&n(a, "delta")).unwrap_or(std::cmp::Ordering::Equal));
                let top = rows.first().map(|r| n(r, "delta")).unwrap_or(0.0);
                let t = widgets::theme(ui);
                egui::Grid::new("dials-sweep-rows").num_columns(3).spacing([SPACE[2], 2.0]).show(ui, |ui| {
                    for r in rows.iter().take(24) {
                        ui.label(RichText::new(s(r, "label")).size(SMALL));
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(160.0, 12.0), egui::Sense::hover());
                        let w = if top > 0.0 { (n(r, "delta") / top).clamp(0.0, 1.0) as f32 } else { 0.0 };
                        ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * w, rect.height())), egui::CornerRadius::same(2), heat(&t, n(r, "delta"), top));
                        kit::muted(ui, &format!("{} ({} GB)", f(r, "delta", 4), f(r, "sizeGB", 2)));
                        ui.end_row();
                    }
                });
                kit::muted(ui, "The predicted map and its rank agreement with the measured one wait on the WickBook ladder.");
            }
        });
        if again { self.replan_sweep(net); }
    }

    fn runs_card(&mut self, ui: &mut Ui, net: &mut Net, busy: bool) {
        let runs = arr(&self.view, "runs").to_vec();
        let mut load = None;
        let mut name = None;
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Measured settings", BODY));
            if runs.is_empty() { kit::muted(ui, "Every setting you measure is kept here by its hash. Tick two to compare."); }
            egui::Grid::new("dials-runs").num_columns(8).striped(true).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
                if !runs.is_empty() {
                    for h in ["", "Setting", "Size GB", "Drift", "Bar file", "Jobs", "Result", ""] { ui.label(RichText::new(h).size(SMALL)); }
                    ui.end_row();
                }
                for r in runs.iter().rev() {
                    let hash = s(r, "hash").to_string();
                    let mut on = self.compare.contains(&hash);
                    if ui.checkbox(&mut on, "").changed() {
                        if on { self.compare.push(hash.clone()); while self.compare.len() > 2 { self.compare.remove(0); } } else { self.compare.retain(|x| *x != hash); }
                    }
                    ui.label(RichText::new(if s(r, "name").is_empty() { hash.clone() } else { s(r, "name").to_string() }).size(SMALL));
                    ui.label(f(&r["drift"], "sizeGB", 2));
                    ui.label(drift_words(&r["drift"]));
                    match r["verdict"]["drift"].as_str() { Some(v) => verdict_badge(ui, v), None => { ui.label("-"); } }
                    ui.label(if r["jobsVerdict"].is_object() { format!("{} of {}", kit::num_text(&r["jobsVerdict"]["passed"]), kit::num_text(&r["jobsVerdict"]["of"])) } else { "-".into() });
                    match r["result"].as_str() { Some(v) => verdict_badge(ui, v), None => { ui.label("-"); } }
                    if kit::act(ui, Kind::Ghost, "Load", false) { load = Some(r["setting"].clone()); }
                    ui.end_row();
                }
            });
            let run = self.run().clone();
            if run.is_object() {
                ui.horizontal(|ui| {
                    ui.label("Name this setting");
                    ui.text_edit_singleline(&mut self.name_edit);
                    if kit::act(ui, Kind::Ghost, "Name it", net.busy("name")) { name = Some((s(&run, "hash").to_string(), self.name_edit.clone())); }
                });
            }
            if self.compare.len() == 2 {
                let pair: Vec<Value> = self.compare.iter().filter_map(|h| runs.iter().find(|r| s(r, "hash") == h).cloned()).collect();
                if pair.len() == 2 { compare_table(ui, &pair[0], &pair[1]); }
            }
            ui.add_space(SPACE[1]);
            let ok = self.estimate.is_object() && arr(&self.estimate, "problems").is_empty();
            ui.horizontal(|ui| {
                ui.label("Save as file");
                ui.text_edit_singleline(&mut self.save_name);
                if kit::act(ui, Kind::Secondary, "Save", busy || !ok || net.busy("save")) { self.save(net); }
            });
            kit::muted(ui, "Writes this setting as one GGUF in the Lab's models folder, with a .dials.json beside it naming every part's width.");
        });
        if let Some(st) = load { self.load_setting(net, &st); }
        if let Some((h, nm)) = name { self.name_run(net, &h, &nm); }
    }

    fn asks_card(&self, ui: &mut Ui) {
        kit::fold(ui, "dials-asks", "Engine features", |ui| {
            for a in arr(&self.view, "asks") {
                ui.horizontal(|ui| {
                    widgets::badge(ui, if b(a, "here") { Status::Ok } else { Status::Off }, if b(a, "here") { "In this engine" } else { "Not in this engine yet" });
                    ui.label(format!("{}: {}", s(a, "id"), s(a, "what")));
                });
            }
            kit::muted(ui, "Asked of Lamplight. Each opens its dial when the engine's llama-server --help names its key.");
        });
    }
}

/// The group a kind of part belongs to (as lab_dials.rs groups_of).
pub fn part_group(kind: &str) -> &'static str {
    if kind.starts_with("attn_") { "attn" } else if kind.starts_with("ssm_") || kind.starts_with("linattn") { "linattn" } else if kind.ends_with("_exps") { "experts" } else if kind.starts_with("ffn_") { "ffn" } else { "" }
}

/// Two measured settings side by side: what differs and their numbers.
fn compare_table(ui: &mut Ui, a: &Value, b2: &Value) {
    let (sa, sb) = (&a["setting"], &b2["setting"]);
    let mut keys: Vec<String> = vec![];
    for st in [sa, sb] { if let Some(o) = st.as_object() { for k in o.keys() { if !keys.contains(k) && !["version", "parent", "name", "note"].contains(&k.as_str()) { keys.push(k.clone()); } } } }
    egui::Grid::new("dials-compare").num_columns(3).striped(true).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
        ui.label("");
        for r in [a, b2] { ui.label(RichText::new(if s(r, "name").is_empty() { s(r, "hash") } else { s(r, "name") }).strong()); }
        ui.end_row();
        for k in keys.iter().filter(|k| sa.get(*k) != sb.get(*k)) {
            ui.label(k.as_str());
            for st in [sa, sb] { ui.label(RichText::new(summary(&st[k.as_str()])).size(SMALL)); }
            ui.end_row();
        }
        for (label, f2) in [("Size GB", "sizeGB"), ("Drift", "kld"), ("±", "pm"), ("Same top %", "sameTop")] {
            ui.label(label);
            for r in [a, b2] { ui.label(f(&r["drift"], f2, 4)); }
            ui.end_row();
        }
        ui.label("Jobs");
        for r in [a, b2] { ui.label(if r["jobsVerdict"].is_object() { format!("{} of {}", kit::num_text(&r["jobsVerdict"]["passed"]), kit::num_text(&r["jobsVerdict"]["of"])) } else { "-".into() }); }
        ui.end_row();
    });
}

fn summary(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::Object(o) if o.contains_key("method") => pick_words(v),
        Value::Object(o) => o.iter().map(|(k, x)| format!("{k}: {}", summary(x))).collect::<Vec<_>>().join(", "),
        Value::Array(a) => format!("{} set", a.len()),
        o => o.to_string(),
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
        if s(ev, "type") == "lab-done" || (mine && s(&ev["run"], "state") != "running") { self.reload(net); self.changed_quiet(net); }
    }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "view" => match r {
                Ok(v) => {
                    if self.estimate.is_null() && v["plan"].is_object() {
                        let mut e = v["plan"].clone();
                        e["run"] = v["run"].clone();
                        e["bar"] = v["bar"].clone();
                        self.estimate = e;
                    }
                    self.view = v;
                }
                Err(e) => self.msg = e,
            },
            t if t.strip_prefix("estimate:").and_then(|x| x.parse::<u64>().ok()) == Some(self.seq) => {
                self.estimate = match r { Ok(v) => v, Err(e) => json!({ "problems": [e] }) };
            }
            "sweep-plan" => self.sweep_plan = match r { Ok(v) => v, Err(e) => json!({ "problems": [e] }) },
            "fill" => { if r.is_ok() { self.fill.clear(); } self.started(r, Pending::Fill, net) }
            "drift" => self.started(r, Pending::Drift, net),
            "jobs" => self.started(r, Pending::Jobs, net),
            "sweep" => self.started(r, Pending::Sweep, net),
            "save" => self.started(r, Pending::Fill, net),
            "name" => { if let Err(e) = r { self.msg = e; } self.reload(net); }
            "clear" => { match r { Ok(_) => self.note = "Freed. Measured settings, bar files and sweeps stay.".into(), Err(e) => self.msg = e } self.reload(net); self.replan_sweep(net); }
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::title(ui, "Quality dials", "See where a model loses quality, part by part. Each part is coded once at each width; a setting is put together from those pieces and measured with the quick drift.");
        if common::runs(ui, lab, &["dials-fill", "dials-drift", "dials-jobs", "dials-sweep", "dials-save"], net.busy("stop")) { net.post("stop", "/api/lab/stop", json!({})); }
        let busy = common::lab_busy(lab) || b(&self.view, "busy") && arr(lab, "runs").is_empty();
        self.model_card(ui, net);
        if let Some((what, names)) = self.unload.clone() {
            if let Some(go) = common::unload_offer(ui, &names, net.any_busy()) {
                self.unload = None;
                if go { match what { Pending::Fill => self.fill_pieces(net, true), Pending::Drift => self.drift(net, true), Pending::Jobs => self.jobs(net, true), Pending::Sweep => self.sweep(net, true) } }
            }
        }
        kit::error(ui, &self.msg);
        if !self.note.is_empty() { kit::muted(ui, &self.note); }
        if self.model.is_empty() || !self.view["model"].is_object() { return; }
        self.auto_drift(ui, net, lab);
        ui.add_space(SPACE[1]);
        self.totals_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.dials_card(ui, net);
        ui.add_space(SPACE[1]);
        self.map_card(ui, net);
        ui.add_space(SPACE[1]);
        self.sweep_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.runs_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.pieces_card(ui, net, busy);
        ui.add_space(SPACE[1]);
        self.asks_card(ui);
    }
}

impl Dials {
    /// After a job ends: the estimate again, without owing a drift.
    fn changed_quiet(&mut self, net: &mut Net) {
        let owed = self.owed;
        self.changed(net);
        self.owed = owed;
    }

    /// The quick drift by itself about a second after the dials stop, when the setting can be measured and hasn't
    /// been. A newer move stops a drift still running (the brain does that).
    fn auto_drift(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let now = ui.input(|i| i.time);
        let Some(at) = self.owed else { return };
        if at.is_nan() { self.owed = Some(now); ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(SETTLE)); return; }
        if !self.auto || self.unload.is_some() { return; }
        if now - at < SETTLE { ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(SETTLE - (now - at))); return; }
        let ready = self.estimate.is_object() && arr(&self.estimate, "problems").is_empty() && !self.estimate["run"]["drift"].is_object();
        let other = common::lab_busy(lab) && !arr(lab, "runs").iter().any(|r| s(r, "kind") == "dials-drift" && s(r, "state") == "running");
        if !ready || other || net.busy("drift") { self.owed = None; return; }
        self.drift(net, false);
    }
}
