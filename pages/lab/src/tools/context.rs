//! Context length: Bob's Playground "Longer" page (public/lab-context.js, sums in public/lab-context-math.js, ported
//! to `math`). The memory meter (weights, KV cache and compute buffer against the GPU) moves with the slider; the
//! needle-in-a-haystack run (speed against length, the note found or not at each size, YaRN stretch, the truncation
//! demo) runs as a Lab job. Routes: GET /api/lab/context, POST /api/lab/context/plan, /start, /use.
pub mod math;

use super::ladder::common::{self, Save, Table, Watch};
use crate::kit::{self, arr, b, n, s, Group, Net, Tool};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use math::Where;
use serde_json::{json, Value};
use std::collections::HashMap;

pub struct Context {
    /// The brain's `/api/lab/context` view.
    pub view: Value,
    pub from: String,
    /// The slider's index into the model's stops.
    pub at: usize,
    pub squeeze: String,
    pub stretch: u64,
    pub sizes: Vec<u64>,
    pub forget: bool,
    pub plan: Value,
    /// Only the answer to the latest plan request is kept.
    plan_seq: u64,
    pub msg: String,
    /// The answer to Apply.
    pub used: String,
    pub unload: Option<Vec<String>>,
    pub saves: HashMap<String, Save>,
    watch: Watch,
}

impl Default for Context {
    fn default() -> Self {
        Context { view: Value::Null, from: String::new(), at: 5, squeeze: "half".into(), stretch: 1, sizes: vec![1024, 4096, 16384, 32768], forget: true, plan: Value::Null, plan_seq: 0, msg: String::new(), used: String::new(), unload: None, saves: HashMap::new(), watch: Watch::default() }
    }
}

fn max_of(x: &Value) -> Option<u64> { x.get("max").and_then(Value::as_u64).filter(|m| *m > 0) }

/// One result as a table (Bob's `saveTable('ctx-i')`).
pub fn result_table(rec: &Value) -> Table {
    let name = rec.get("brain").map(|x| s(x, "name")).unwrap_or("");
    let stretch = n(rec, "stretch");
    Table {
        title: format!("Context length: {}", name),
        head: ["Size", "Prompt tokens", "Time to first token (s)", "Prompt tokens/s", "Generation tokens/s", "Needle found"].map(String::from).to_vec(),
        rows: arr(rec, "rows").iter().map(|r| {
            let found = if b(r, "found") { "Yes".to_string() } else { let a = s(r, "answer"); if a.is_empty() { "No".into() } else { format!("No (\"{}\")", a) } };
            vec![format!("{}{}", s(r, "label"), if b(r, "past") { " (YaRN)" } else { "" }), common::cell(r.get("tokens").unwrap_or(&Value::Null), ""), common::cell(r.get("firstWordS").unwrap_or(&Value::Null), ""),
                 common::cell(r.get("readTps").unwrap_or(&Value::Null), ""), common::cell(r.get("writeTps").unwrap_or(&Value::Null), ""), found]
        }).collect(),
        note: format!("The needle was placed a quarter, half or three quarters of the way in. YaRN: {}.", if stretch > 1.0 { format!("{}x", common::plain(stretch)) } else { "off".into() }),
    }
}

impl Context {
    fn brain(&self) -> Option<&Value> { arr(&self.view, "brains").iter().find(|x| s(x, "id") == self.from) }

    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/context"); }

    /// Picks the model; the slider goes back to its start and a new plan is asked for.
    pub fn select(&mut self, net: &mut Net, id: &str) { self.from = id.to_string(); self.at = 5; self.used.clear(); self.replan(net); }
    pub fn set_squeeze(&mut self, net: &mut Net, id: &str) { self.squeeze = id.to_string(); self.replan(net); }
    pub fn set_stretch(&mut self, net: &mut Net, k: u64) { self.stretch = k; self.replan(net); }
    pub fn toggle_size(&mut self, net: &mut Net, size: u64, on: bool) {
        if on { if !self.sizes.contains(&size) { self.sizes.push(size); } } else { self.sizes.retain(|x| *x != size); }
        self.replan(net);
    }
    pub fn set_forget(&mut self, net: &mut Net, on: bool) { self.forget = on; self.replan(net); }

    pub fn replan(&mut self, net: &mut Net) {
        self.plan = Value::Null;
        if self.from.is_empty() { return; }
        self.plan_seq += 1;
        net.post(&format!("plan:{}", self.plan_seq), "/api/lab/context/plan", json!({ "brain": self.from, "sizes": self.sizes, "stretch": self.stretch, "squeeze": self.squeeze, "forget": self.forget }));
    }

    /// Starts the run; `unload` answers the GPU offer.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        net.post("start", "/api/lab/context/start", json!({ "brain": self.from, "sizes": self.sizes, "stretch": self.stretch, "squeeze": self.squeeze, "forget": self.forget, "unload": unload }));
    }

    /// Writes `ctx` tokens into the model's context size in Settings (0: the largest that stays on the GPU).
    pub fn apply(&mut self, net: &mut Net, ctx: u64) { net.post("use", "/api/lab/context/use", json!({ "brain": self.from, "ctx": ctx })); }

    pub fn not_now(&mut self) { self.unload = None; }

    /// Saves result `i` (of the shown results).
    pub fn save(&mut self, net: &mut Net, i: usize) {
        let Some(rec) = self.shown().get(i).cloned() else { return };
        let key = format!("ctx-{}", i);
        let st = self.saves.entry(key.clone()).or_default();
        net.post(&format!("save:{}", key), "/api/lab/save", common::save_body(&result_table(&rec), st));
    }

    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }

    /// Results for the picked model (all when none is picked).
    fn shown(&self) -> Vec<Value> { arr(&self.view, "runs").iter().filter(|r| self.from.is_empty() || r.get("brain").map(|x| s(x, "id")) == Some(self.from.as_str())).cloned().collect() }

    fn meter_view(&mut self, ui: &mut Ui, net: &mut Net, x: &Value) {
        let t = widgets::theme(ui);
        let name = s(x, "name").to_string();
        let (card, ram) = (n(&self.view, "cardBytes"), n(&self.view, "ramBytes"));
        let (file, per) = (n(x, "fileBytes"), n(x, "perToken"));
        kit::card(ui, |ui| {
            ui.label(widgets::strong("KV cache size", SUBTITLE));
            kit::muted(ui, "Every token in the context is kept in the KV cache next to the model. Move the slider to see how much GPU memory a longer context takes.");
            if per <= 0.0 { ui.label(format!("The shape of {} could not be read from its file, so the meter cannot be drawn for it.", name)); return; }
            let list = math::stops(max_of(x), self.stretch);
            if list.is_empty() { return; }
            let mut i = self.at.min(list.len() - 1);
            let ctx = list[i];
            ui.horizontal(|ui| {
                ui.label(format!("Context: {} tokens (about {} words)", math::k_label(ctx), math::thousands((ctx as f64 * 0.75).round() as u64)));
                if ui.add(egui::Slider::new(&mut i, 0..=list.len() - 1).show_value(false)).changed() { self.at = i; }
            });
            let m = math::meter(file, per, ctx, &self.squeeze, card, ram);
            let scale = m.total_gb.max(m.card_gb).max(1.0);
            // The stacked bar: weights, KV cache, compute buffer, and where the GPU ends.
            let w = ui.available_width().min(560.0);
            let (r, _) = ui.allocate_exact_size(egui::vec2(w, 14.0), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, egui::CornerRadius::same(3), t.surface2);
            let mut x0 = r.left();
            for (gbv, c) in [(m.brain_gb, t.accent), (m.kv_gb, t.warning), (m.work_gb, t.muted)] {
                let wd = (gbv / scale).clamp(0.0, 1.0) as f32 * w;
                let seg = egui::Rect::from_min_size(egui::pos2(x0, r.top()), egui::vec2(wd.min(r.right() - x0), r.height()));
                p.rect_filled(seg, egui::CornerRadius::ZERO, c);
                x0 += wd;
            }
            if m.card_gb > 0.0 {
                let lx = r.left() + (m.card_gb / scale).clamp(0.0, 1.0) as f32 * w;
                p.line_segment([egui::pos2(lx, r.top() - 3.0), egui::pos2(lx, r.bottom() + 3.0)], egui::Stroke::new(2.0_f32, t.text));
            }
            kit::muted(ui, &format!("Weights {} GB, KV cache {} GB, compute buffer {} GB{}", common::plain(m.brain_gb), common::plain(m.kv_gb), common::plain(m.work_gb),
                if m.card_gb > 0.0 { format!("; the line marks the GPU at {} GB", common::plain(m.card_gb)) } else { String::new() }));
            match m.place {
                Where::Card => { ui.horizontal(|ui| { widgets::badge(ui, widgets::Status::Ok, "Fits on the GPU"); kit::muted(ui, &format!("{} GB left on the GPU.", common::plain(m.left_gb))); }); }
                Where::Spill => { ui.horizontal(|ui| { widgets::badge(ui, widgets::Status::Warn, "Spills to RAM"); kit::muted(ui, "Part of it runs from system RAM: it still runs, but slower."); }); }
                Where::No => { ui.horizontal(|ui| { widgets::badge(ui, widgets::Status::Bad, "Does not fit"); kit::error(ui, "It does not fit on this computer at this size."); }); }
            }
            ui.add_space(SPACE[1]);
            ui.label(widgets::strong("KV cache quantization", BODY));
            let mut pick = None;
            for q in math::SQUEEZE.iter() {
                ui.horizontal(|ui| { if ui.radio(self.squeeze == q.id, q.label).clicked() && self.squeeze != q.id { pick = Some(q.id); } kit::muted(ui, q.hint); });
            }
            if let Some(q) = pick { self.set_squeeze(net, q); }
            let top = max_of(x).unwrap_or(32768) * self.stretch;
            let fit = math::fits_answer(&name, file, per, Some(top), &self.squeeze, card, ram);
            ui.label(RichText::new(format!("Fits this GPU: {}", fit.line)).size(BODY));
            let use_at = if fit.card > 0 { fit.card } else if m.place != Where::No { ctx } else { 0 };
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, "Apply to model settings", use_at == 0 || net.busy("use")) { self.apply(net, use_at); }
                if !self.used.is_empty() { ui.label(RichText::new(&self.used).size(SMALL)); }
            });
            kit::muted(ui, &if fit.card > 0 {
                format!("Apply sets the context size of {} in Settings to the largest that stays on the GPU ({}). Chat uses a Q8_0 KV cache.", name, math::k_label(fit.card))
            } else {
                format!("{} never fits on the GPU whole, so Apply sets the size on the slider{}. Chat uses a Q8_0 KV cache.", name, if use_at > 0 { format!(" ({})", math::k_label(use_at)) } else { String::new() })
            });
        });
    }

    fn run_view(&mut self, ui: &mut Ui, net: &mut Net, x: &Value, lab: &Value) {
        let name = s(x, "name").to_string();
        let max = max_of(x);
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Needle in a haystack", SUBTITLE));
            kit::muted(ui, &format!("{} reads one long text at each size you tick, with a note hidden in it, and is asked for the note at the end. Time to first token and generation speed are measured, so you see the slow-down.", name));
            ui.label(widgets::strong("Sizes", BODY));
            let mut flip = None;
            ui.horizontal_wrapped(|ui| {
                for sz in math::ladder_sizes(max, self.stretch) {
                    ui.add_enabled_ui(sz.ok, |ui| {
                        let mut on = sz.ok && self.sizes.contains(&sz.n);
                        let label = if sz.ok && sz.past { format!("{} (YaRN)", sz.label) } else { sz.label.clone() };
                        let r = ui.checkbox(&mut on, label);
                        if r.changed() { flip = Some((sz.n, on)); }
                        if !sz.ok { r.on_disabled_hover_text("Past its context window. Enable YaRN to try."); }
                    });
                }
            });
            if let Some((sz, on)) = flip { self.toggle_size(net, sz, on); }
            ui.label(widgets::strong("YaRN (RoPE scaling)", BODY));
            let mut pick = None;
            ui.horizontal_wrapped(|ui| {
                for k in math::STRETCH {
                    let label = if k == 1 { "Off".to_string() } else { format!("{}x (up to {})", k, math::k_label(max.unwrap_or(32768) * k)) };
                    if ui.radio(self.stretch == k, label).clicked() && self.stretch != k { pick = Some(k); }
                }
            });
            if let Some(k) = pick { self.set_stretch(net, k); }
            kit::muted(ui, "YaRN spreads the model's positions out so it can read further. It trades a little precision everywhere for reach: run it with and without, and compare which needles it finds.");
            let mut f = self.forget;
            if ui.checkbox(&mut f, "Context truncation demo").changed() { self.set_forget(net, f); }
            kit::muted(ui, "A 20-turn chat that is too long for a 2K window. The model is asked about the first turn with the whole chat, and again with only what fits.");
            common::plan_status(ui, &self.plan, "Ready. It runs locally on this GPU.");
            if let Some(names) = self.unload.clone() {
                if let Some(go) = common::unload_offer(ui, &names, net.busy("start")) { if go { self.start(net, true); } else { self.not_now(); } }
            }
            let busy = common::lab_busy(lab);
            if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Run it" }, !common::plan_ok(&self.plan) || busy || net.busy("start")) { self.start(net, false); }
        });
    }

    fn result_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, i: usize, rec: &Value) {
        let t = widgets::theme(ui);
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(rec.get("brain").map(|x| s(x, "name")).unwrap_or(""), SUBTITLE));
                let st = n(rec, "stretch");
                kit::muted(ui, &format!("{}{} - KV cache {}", s(rec, "when"), if st > 1.0 { format!(" - YaRN {}x", common::plain(st)) } else { String::new() }, math::squeeze_of(s(rec, "squeeze")).label));
            });
            let tb = result_table(rec);
            common::table(ui, &format!("ctx-t-{}", i), &tb);
            let rows = arr(rec, "rows");
            let top = rows.iter().map(|r| n(r, "writeTps")).fold(1.0, f64::max);
            egui::Grid::new(format!("ctx-bars-{}", i)).num_columns(3).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
                for r in rows {
                    ui.label(RichText::new(s(r, "label")).size(SMALL));
                    common::bar(ui, n(r, "writeTps") / top, 220.0, t.accent);
                    if b(r, "found") { widgets::badge(ui, widgets::Status::Ok, "Found"); } else { widgets::badge(ui, widgets::Status::Bad, "Missed"); }
                    ui.end_row();
                }
            });
            if let Some(f) = rec.get("forget").filter(|f| f.is_object()) {
                let w = f.get("window").and_then(Value::as_u64).unwrap_or(2048);
                ui.label(RichText::new(format!(
                    "Context truncation: the chat was {} tokens; in a {} window only turns {} to {} fit. Asked \"What is my cat called?\": with the whole chat, \"{}\"; with what fits, \"{}\".",
                    common::cell(f.get("totalTokens").unwrap_or(&Value::Null), ""), math::k_label(w), common::cell(f.get("keptFrom").unwrap_or(&Value::Null), ""), common::cell(f.get("turns").unwrap_or(&Value::Null), ""),
                    f.get("whole").map(|x| s(x, "text")).unwrap_or(""), f.get("windowed").map(|x| s(x, "text")).unwrap_or(""))).size(SMALL));
            }
            let saw = s(rec, "saw");
            if !saw.is_empty() { ui.label(RichText::new(format!("Summary: {}", saw)).size(BODY)); }
            let key = format!("ctx-{}", i);
            let busy = net.busy(&format!("save:{}", key));
            let st = self.saves.entry(key).or_default();
            if common::save_panel(ui, &format!("ctx-save-{}", i), st, s(lab, "hardware"), busy) { self.save(net, i); }
        });
    }
}

impl Tool for Context {
    fn id(&self) -> &'static str { "context" }
    fn title(&self) -> &'static str { "Context length" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "document" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        if let Some(key) = tag.strip_prefix("save:") { common::save_reply(self.saves.entry(key.to_string()).or_default(), r); return; }
        match tag {
            "view" => match r { Ok(v) => { self.view = v; } Err(e) => self.msg = e },
            t if t.strip_prefix("plan:").and_then(|x| x.parse::<u64>().ok()) == Some(self.plan_seq) => self.plan = match r { Ok(v) => v, Err(e) => json!({ "problems": [e], "notes": [] }) },
            "use" => self.used = match r { Ok(v) => s(&v, "line").to_string(), Err(e) => e },
            "start" => {
                match r { Ok(v) => self.unload = common::need_unload(&v), Err(e) => self.msg = e }
                self.reload(net);
                net.reload_lab = true;
            }
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        // When this tool's job ends, read its results again.
        if self.watch.finished(lab, &["context"]) { self.reload(net); }
        kit::title(ui, "Context length: KV cache size, needle in a haystack, YaRN", "How much context a model can hold, what more costs in memory and speed, and what it loses past that. Runs locally.");
        if common::runs(ui, lab, &["context"], net.busy("stop")) { self.stop(net); }
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let models = arr(&self.view, "brains").to_vec();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Model", BODY));
            if models.is_empty() {
                crate::kit::get_models(ui, net, "There are no models here yet. Download one first.");
            }
            let mut pick = None;
            for x in &models {
                ui.horizontal(|ui| {
                    if ui.radio(self.from == s(x, "id"), RichText::new(s(x, "name")).size(BODY)).clicked() && self.from != s(x, "id") { pick = Some(s(x, "id").to_string()); }
                    kit::muted(ui, &format!("{} GB{}", common::plain(n(x, "sizeGB")), max_of(x).map(|m| format!(", trained for {}", math::k_label(m))).unwrap_or_default()));
                });
            }
            if let Some(id) = pick { self.select(net, &id); }
        });
        ui.add_space(SPACE[1]);
        if let Some(x) = self.brain().cloned() {
            self.meter_view(ui, net, &x);
            ui.add_space(SPACE[1]);
            self.run_view(ui, net, &x, lab);
            ui.add_space(SPACE[1]);
        }
        kit::error(ui, &self.msg);
        for (i, rec) in self.shown().iter().enumerate() { self.result_view(ui, net, lab, i, rec); ui.add_space(SPACE[1]); }
    }
}
