//! Quantization ladder: Bob's Playground "Smaller" page (public/lab-playground.js). One small full-size (F16/BF16)
//! model is quantized into up to six types, Q8_0 down to Q2_K, and each is measured the same way (size, Lab score,
//! tokens a second, perplexity), so you see where smaller starts to cost quality. Then the same question, asked of
//! every type. Routes: POST /api/lab/ladder/plan, /api/lab/ladder, /api/lab/ladder/ask, /api/lab/ladder/delete,
//! /api/lab/queue (add), /api/lab/save, /api/lab/stop. Ladders, `ladderSteps` and `playMaxGB` come from the Lab view.
pub mod common;

use crate::kit::{self, arr, b, n, s, Group, Net, Tool};
use common::{Save, Table};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Bob's default question for "Same question, every type".
pub const QUESTION: &str = "Explain what a black hole is to a ten-year-old, in three sentences.";

/// What the GPU offer is for: making the ladder, or asking a ladder (by id).
#[derive(Clone, Debug, PartialEq)]
pub enum Unload { Ladder(Vec<String>), Ask(String, Vec<String>) }

pub struct Ladder {
    /// The model to start from (a brain id), empty until picked.
    pub from: String,
    /// The types to make; empty means all of `ladderSteps`.
    pub types: Vec<String>,
    /// The last `/api/lab/ladder/plan` answer.
    pub plan: Value,
    /// Only the answer to the latest plan request is kept.
    plan_seq: u64,
    /// The last error.
    pub msg: String,
    /// A line after a delete or a queue add.
    pub note: String,
    pub unload: Option<Unload>,
    pub question: String,
    /// The ladder whose question box is open.
    pub open: String,
    /// The ladder whose delete is waiting for a confirm.
    pub confirm_del: String,
    pub saves: HashMap<String, Save>,
}

impl Default for Ladder {
    fn default() -> Self {
        Ladder { from: String::new(), types: Vec::new(), plan: Value::Null, plan_seq: 0, msg: String::new(), note: String::new(), unload: None, question: QUESTION.into(), open: String::new(), confirm_del: String::new(), saves: HashMap::new() }
    }
}

/// The largest full-size file the ladder takes, in GB (`playMaxGB`, 9 when missing).
pub fn max_gb(lab: &Value) -> f64 { let m = n(lab, "playMaxGB"); if m > 0.0 { m } else { 9.0 } }

/// Models the ladder can start from: full size (F16/BF16) and at most `playMaxGB`.
pub fn starts(lab: &Value) -> Vec<&Value> {
    let max = max_gb(lab);
    arr(lab, "brains").iter().filter(|x| x.get("facts").map(|f| b(f, "fullSize") && n(f, "sizeGB") <= max).unwrap_or(false)).collect()
}

/// Why a model can't start the ladder (Bob's `fullSizeWhyNot`).
pub fn why_not(x: &Value, max: f64) -> String {
    let Some(f) = x.get("facts").filter(|f| f.is_object()) else {
        let e = s(x, "error"); return if e.is_empty() { "its file could not be read".into() } else { e.into() };
    };
    if !b(f, "fullSize") { let t = s(f, "fileType"); return format!("already quantized ({}), not the full-size F16/BF16 file", if t.is_empty() { "quantized" } else { t }); }
    if n(f, "sizeGB") > max { return format!("{} GB at full size; the ladder takes models up to {} GB", common::plain(n(f, "sizeGB")), common::plain(max)); }
    String::new()
}

/// The ladder types from the Lab view as `(type, label)`.
pub fn steps(lab: &Value) -> Vec<(String, String)> { arr(lab, "ladderSteps").iter().map(|x| (s(x, "type").to_string(), s(x, "label").to_string())).collect() }

/// One ladder from the Lab view as a table (Bob's `table(l)`), for the page and for Save.
pub fn ladder_table(l: &Value) -> Table {
    let name = l.get("brain").map(|x| s(x, "name")).unwrap_or("");
    let rows = arr(l, "rows");
    // KLD and same top word, on ladders that measured them; the quality bar, on ladders with a step to judge.
    let kld = rows.iter().any(|r| r.get("kld").is_some());
    let bar = rows.iter().any(|r| r.get("bar").is_some());
    let vs = if s(l, "kldVs").is_empty() { "full size".to_string() } else { s(l, "kldVs").to_string() };
    let mut head: Vec<String> = ["Type", "Size on disk", "Lab score", "Tokens/s", "Perplexity", "PPL vs Q8", "Verdict"].map(String::from).to_vec();
    if kld { head.extend([format!("KLD vs {vs}"), "Same top token".into()]); }
    if bar { head.extend(["PPL vs level above".into(), "Quality bar".into()]); }
    let dash = |x: String| if x.is_empty() { "-".to_string() } else { x };
    let mut note = "Perplexity is measured on held-out text the importance matrix never saw: lower is better. Lab score is out of 100, at temperature 0.".to_string();
    if kld { note.push_str(&format!(" KLD is how far each type's next-token probabilities drift from the {vs} file's (lower is better); same top token is how often both pick the same most likely next token.")); }
    if bar {
        let pct = |k: &str| l.get("bar").and_then(|b| b.get(k)).and_then(Value::as_f64).map(|x| format!("{}%", common::plain(x))).unwrap_or_else(|| "-".into());
        note.push_str(&format!(" Quality bar: each level may be at most {} worse in perplexity than the level above; up to {} passes only after a held-out jobs check and is never the default; more fails. Provisional until the Models project's rules arrive.", pct("pass"), pct("check")));
    }
    Table {
        title: format!("Quantization ladder: {}", name),
        head,
        rows: rows.iter().map(|r| {
            let rel = r.get("rel").and_then(Value::as_f64).map(|x| format!("{:.2}x", x)).unwrap_or_else(|| "-".into());
            let verdict = if s(r, "verdict").is_empty() { "-".to_string() } else { s(r, "verdict").to_string() };
            let mut row = vec![s(r, "label").to_string(), common::cell(r.get("sizeGB").unwrap_or(&Value::Null), " GB"), common::cell(r.get("score").unwrap_or(&Value::Null), ""),
                 common::cell(r.get("tps").unwrap_or(&Value::Null), ""), common::cell(r.get("ppl").unwrap_or(&Value::Null), ""), rel, verdict];
            if kld {
                row.push(dash(r.get("kld").and_then(Value::as_f64).map(|x| format!("{:.4}", x)).unwrap_or_default()));
                row.push(dash(r.get("sameTop").and_then(Value::as_f64).map(|x| format!("{:.1}%", x)).unwrap_or_default()));
            }
            if bar {
                row.push(dash(r.get("step").and_then(Value::as_f64).map(|x| format!("{}{:.1}%", if x >= 0.0 { "+" } else { "" }, x)).unwrap_or_default()));
                row.push(dash(bar_word(s(r, "bar")).to_string()));
            }
            row
        }).collect(),
        note,
    }
}

/// The quality bar under the table: which types need a held-out jobs check and where the bar first fails.
pub fn bar_line(rows: &[Value]) -> String {
    let names = |v: &str| rows.iter().filter(|r| s(r, "bar") == v).map(|r| s(r, "label").to_string()).collect::<Vec<_>>();
    let (check, fail) = (names("jobs check"), names("fails"));
    let mut out = vec![];
    if !check.is_empty() { out.push(format!("{} {} a held-out jobs check before use: run Held-out jobs on {} in Benchmarks.", check.join(", "), if check.len() == 1 { "needs" } else { "need" }, if check.len() == 1 { "it" } else { "them" })); }
    if let Some(f) = fail.first() { out.push(format!("Quality bar: {} fails (too much worse than the level above).", f)); }
    out.join(" ")
}

/// The quality bar's verdict in words.
pub fn bar_word(bar: &str) -> &'static str {
    match bar { "passes" => "Passes", "jobs check" => "Needs a jobs check", "fails" => "Fails", _ => "" }
}

fn find<'a>(lab: &'a Value, id: &str) -> Option<&'a Value> { arr(lab, "ladders").iter().find(|l| s(l, "id") == id) }

impl Ladder {
    /// Picks the model to start from and asks for a plan.
    pub fn select(&mut self, net: &mut Net, id: &str) { self.from = id.to_string(); self.msg.clear(); self.replan(net); }

    /// Ticks or unticks one type (Bob's `data-playtype`): all ticked is kept as "none picked".
    pub fn toggle_type(&mut self, net: &mut Net, lab: &Value, ty: &str, on: bool) {
        let all: Vec<String> = steps(lab).into_iter().map(|(t, _)| t).collect();
        let cur = if self.types.is_empty() { all.clone() } else { self.types.clone() };
        self.types = if on { all.iter().filter(|t| cur.contains(t) || t.as_str() == ty).cloned().collect() } else { cur.into_iter().filter(|t| t != ty).collect() };
        if self.types.len() == all.len() { self.types.clear(); }
        self.msg.clear();
        self.replan(net);
    }

    pub fn replan(&mut self, net: &mut Net) {
        self.plan = Value::Null;
        if self.from.is_empty() { return; }
        self.plan_seq += 1;
        net.post(&format!("plan:{}", self.plan_seq), "/api/lab/ladder/plan", json!({ "from": self.from, "types": self.types }));
    }

    /// Make the ladder; `unload` answers the GPU offer.
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear(); self.note.clear();
        net.post("start", "/api/lab/ladder", json!({ "from": self.from, "types": self.types, "unload": unload }));
    }

    /// Adds the same request to the Lab's job queue.
    pub fn queue(&mut self, net: &mut Net, lab: &Value) {
        let name = arr(lab, "brains").iter().find(|x| s(x, "id") == self.from).map(|x| s(x, "name").to_string()).unwrap_or_else(|| "a model".into());
        self.msg.clear(); self.note.clear();
        net.post("queue", "/api/lab/queue", json!({ "add": { "kind": "ladder", "body": { "from": self.from, "types": self.types }, "label": format!("Quantization ladder for {}", name) } }));
    }

    /// Opens or closes a ladder's question box.
    pub fn toggle_ask(&mut self, id: &str) { self.open = if self.open == id { String::new() } else { id.to_string() }; self.msg.clear(); }

    /// Asks every type of ladder `id` the question; `unload` answers the GPU offer.
    pub fn ask(&mut self, net: &mut Net, id: &str, unload: bool) {
        self.msg.clear();
        net.post(&format!("ask:{}", id), "/api/lab/ladder/ask", json!({ "id": id, "question": self.question, "unload": unload }));
    }

    /// First press asks for a confirm; a second press on the same ladder cancels it.
    pub fn toggle_delete(&mut self, id: &str) { self.confirm_del = if self.confirm_del == id { String::new() } else { id.to_string() }; self.msg.clear(); }

    /// Deletes a ladder's quantized files (the results stay).
    pub fn delete(&mut self, net: &mut Net, id: &str) {
        self.msg.clear(); self.note.clear();
        net.post("delete", "/api/lab/ladder/delete", json!({ "id": id }));
    }

    /// Answers the GPU offer: unload and go, or not now.
    pub fn answer_unload(&mut self, net: &mut Net, go: bool) {
        let Some(u) = self.unload.clone() else { return };
        if !go { self.unload = None; return; }
        match u { Unload::Ladder(_) => self.start(net, true), Unload::Ask(id, _) => self.ask(net, &id, true) }
    }

    /// Saves ladder `id`'s table (Bob's Save on a result).
    pub fn save(&mut self, net: &mut Net, lab: &Value, id: &str) {
        let Some(l) = find(lab, id) else { return };
        let key = format!("ladder-{}", id);
        let st = self.saves.entry(key.clone()).or_default();
        net.post(&format!("save:{}", key), "/api/lab/save", common::save_body(&ladder_table(l), st));
    }

    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }

    fn picker(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let list = starts(lab);
        let max = max_gb(lab);
        ui.label(widgets::strong("Model", BODY));
        if list.is_empty() {
            ui.label(format!("No model here can start the ladder yet. It needs a small model's full-size file (F16 or BF16, up to {} GB), such as a 1B to 4B model. Downloads are usually already quantized, so import a full-size model first.", common::plain(max)));
            if widgets::button(ui, Kind::Secondary, None, "Import a full-size model").clicked() { net.open = Some("fullsize"); }
        }
        let mut pick = None;
        for x in &list {
            ui.horizontal(|ui| {
                if ui.radio(self.from == s(x, "id"), RichText::new(s(x, "name")).size(BODY)).clicked() && self.from != s(x, "id") { pick = Some(s(x, "id").to_string()); }
                kit::muted(ui, &format!("{} GB full size", common::plain(x.get("facts").map(|f| n(f, "sizeGB")).unwrap_or(0.0))));
            });
        }
        if let Some(id) = pick { self.select(net, &id); }
        let others: Vec<&Value> = arr(lab, "brains").iter().filter(|x| !list.iter().any(|y| s(y, "id") == s(x, "id"))).collect();
        if !others.is_empty() {
            kit::fold(ui, "ladder-others", &format!("{} other model{} cannot start the ladder", others.len(), if others.len() == 1 { "" } else { "s" }), |ui| {
                for x in others { ui.label(format!("{}: {}.", s(x, "name"), why_not(x, max))); }
            });
        }
    }

    fn ladder_view(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, l: &Value) {
        let id = s(l, "id").to_string();
        let t = widgets::theme(ui);
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(widgets::strong(l.get("brain").map(|x| s(x, "name")).unwrap_or(""), SUBTITLE));
                let state = s(l, "state");
                if !state.is_empty() { kit::state_badge(ui, state); }
                kit::muted(ui, s(l, "when"));
            });
            let rows = arr(l, "rows");
            if rows.is_empty() { kit::muted(ui, "No types finished yet."); } else {
                let tb = ladder_table(l);
                common::table(ui, &format!("ladder-t-{}", id), &tb);
                // Two bars per type: size on disk, and perplexity next to Q8 (longer is worse).
                let big = rows.iter().map(|r| n(r, "sizeGB")).fold(0.1, f64::max);
                let worst = rows.iter().map(|r| r.get("rel").and_then(Value::as_f64).unwrap_or(1.0)).fold(1.3, f64::max);
                ui.add_space(SPACE[1]);
                egui::Grid::new(format!("ladder-bars-{}", id)).num_columns(3).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
                    kit::muted(ui, ""); kit::muted(ui, "Size on disk"); kit::muted(ui, "Perplexity vs Q8 (longer is worse)"); ui.end_row();
                    for r in rows {
                        ui.label(RichText::new(s(r, "label")).size(SMALL));
                        common::bar(ui, n(r, "sizeGB") / big, 200.0, t.accent);
                        let rel = r.get("rel").and_then(Value::as_f64).unwrap_or(0.0);
                        let c = match s(r, "verdict") { "same quality" => t.success, "a little worse" => t.warning, "" => t.muted, _ => t.danger };
                        common::bar(ui, rel / worst, 200.0, c);
                        ui.end_row();
                    }
                });
                let saw = s(l, "saw");
                if !saw.is_empty() { ui.label(RichText::new(format!("Summary: {}", saw)).size(BODY)); }
                let bar = bar_line(rows);
                if !bar.is_empty() { ui.label(RichText::new(bar).size(BODY)); }
            }
            for x in kit::strs(l, "notes") { kit::muted(ui, &x); }
            if !rows.is_empty() {
                let key = format!("ladder-{}", id);
                let busy = net.busy(&format!("save:{}", key));
                let st = self.saves.entry(key).or_default();
                if common::save_panel(ui, &format!("ladder-save-{}", id), st, s(lab, "hardware"), busy) { self.save(net, lab, &id); }
            }
            if b(l, "deleted") {
                kit::muted(ui, "The quantized files are deleted. The table stays, so you can still read and save it.");
            } else {
                ui.horizontal(|ui| {
                    if widgets::button(ui, Kind::Ghost, None, "Same question, every type").clicked() { self.toggle_ask(&id); }
                    let disk = n(l, "diskGB");
                    let label = if disk > 0.0 { format!("Delete all (about {} GB)", common::plain(disk)) } else { "Delete all".into() };
                    if widgets::button(ui, Kind::Ghost, None, &label).clicked() { self.toggle_delete(&id); }
                });
                if self.confirm_del == id {
                    kit::card(ui, |ui| {
                        ui.label(widgets::strong("Delete every quantized file of this ladder? The results table is kept.", BODY));
                        ui.horizontal(|ui| {
                            if kit::act(ui, Kind::Danger, "Delete", net.busy("delete")) { self.delete(net, &id); }
                            if widgets::button(ui, Kind::Ghost, None, "Cancel").clicked() { self.confirm_del.clear(); }
                        });
                    });
                }
                if self.open == id {
                    kit::card(ui, |ui| {
                        ui.label("Your question");
                        ui.add(egui::TextEdit::multiline(&mut self.question).desired_rows(2).char_limit(500).desired_width(f32::INFINITY));
                        kit::muted(ui, "Each type is loaded and asked in turn at temperature 0, so the only difference is the quantization. This takes a minute or two.");
                        if let Some(Unload::Ask(aid, names)) = self.unload.clone() {
                            if aid == id { if let Some(go) = common::unload_offer(ui, &names, net.any_busy()) { self.answer_unload(net, go); } }
                        }
                        let busy = common::lab_busy(lab);
                        if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Ask every type" }, busy || net.busy(&format!("ask:{}", id))) { self.ask(net, &id, false); }
                    });
                }
            }
            if let Some(a) = l.get("asked").filter(|a| a.is_object()) {
                ui.add_space(SPACE[1]);
                ui.horizontal_wrapped(|ui| { ui.label(widgets::strong(&format!("\"{}\"", s(a, "question")), BODY)); kit::muted(ui, s(a, "when")); });
                for x in arr(a, "answers") {
                    ui.horizontal(|ui| { ui.label(widgets::strong(s(x, "label"), SMALL)); kit::muted(ui, &format!("{} s", common::cell(x.get("seconds").unwrap_or(&Value::Null), ""))); });
                    let text = s(x, "text");
                    if text.is_empty() { kit::muted(ui, "(no answer)"); } else { ui.label(RichText::new(text).size(SMALL)); }
                }
            }
        });
    }
}

impl Tool for Ladder {
    fn id(&self) -> &'static str { "ladder" }
    fn title(&self) -> &'static str { "Quantization ladder" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "chart" }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        if let Some(key) = tag.strip_prefix("save:") { common::save_reply(self.saves.entry(key.to_string()).or_default(), r); return; }
        match tag {
            t if t.strip_prefix("plan:").and_then(|x| x.parse::<u64>().ok()) == Some(self.plan_seq) => match r { Ok(v) => self.plan = v, Err(e) => self.msg = e },
            "start" => {
                match r {
                    Ok(v) => match common::need_unload(&v) { Some(names) => self.unload = Some(Unload::Ladder(names)), None => { self.unload = None; self.from.clear(); self.plan = Value::Null; } },
                    Err(e) => self.msg = e,
                }
                net.reload_lab = true;
            }
            "queue" => {
                match r { Ok(_) => { self.from.clear(); self.plan = Value::Null; self.note = "Added to the queue.".into(); } Err(e) => self.msg = e }
                net.reload_lab = true;
            }
            "delete" => {
                match r {
                    Ok(v) => { self.open.clear(); self.confirm_del.clear(); self.note = format!("Deleted. {} GB freed.", common::plain(n(&v, "freedGB"))); }
                    Err(e) => self.msg = e,
                }
                net.reload_lab = true;
            }
            "stop" => { if let Err(e) = r { self.msg = e; } net.reload_lab = true; }
            t if t.starts_with("ask:") => {
                let id = &t[4..];
                match r { Ok(v) => self.unload = common::need_unload(&v).map(|names| Unload::Ask(id.to_string(), names)), Err(e) => self.msg = e }
                net.reload_lab = true;
            }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let st = steps(lab);
        let names: Vec<&str> = st.iter().map(|(_, l)| l.as_str()).collect();
        kit::title(ui, "Quantization ladder with perplexity", &format!(
            "Quantizes one small model into up to six types{} and measures each for size, speed, Lab score and perplexity, so you see where smaller starts to cost quality. Runs locally; the disk space needed is shown first.",
            if names.is_empty() { String::new() } else { format!(" ({})", names.join(", ")) }));
        if common::runs(ui, lab, &["ladder", "ladder-ask"], net.busy("stop")) { self.stop(net); }
        kit::card(ui, |ui| self.picker(ui, net, lab));
        ui.add_space(SPACE[1]);
        if !st.is_empty() {
            kit::card(ui, |ui| {
                ui.label(widgets::strong("Types to make", BODY));
                kit::muted(ui, "All by default. Untick the ones you don't need for a shorter, quicker ladder.");
                let mut flip = None;
                ui.horizontal_wrapped(|ui| {
                    for (ty, label) in &st {
                        let mut on = self.types.is_empty() || self.types.contains(ty);
                        if ui.checkbox(&mut on, format!("{} ({})", label, ty)).changed() { flip = Some((ty.clone(), on)); }
                    }
                });
                if let Some((ty, on)) = flip { self.toggle_type(net, lab, &ty, on); }
            });
            ui.add_space(SPACE[1]);
        }
        if !self.plan.is_null() {
            common::plan_status(ui, &self.plan, &format!("Ready. The ladder takes about {} GB of disk. Delete all frees it, and the results stay.", common::plain(n(&self.plan, "diskGB"))));
        } else if net.busy(&format!("plan:{}", self.plan_seq)) { kit::muted(ui, "Checking the plan..."); }
        if let Some(Unload::Ladder(names)) = self.unload.clone() {
            if let Some(go) = common::unload_offer(ui, &names, net.any_busy()) { self.answer_unload(net, go); }
        }
        let busy = common::lab_busy(lab);
        let ready = !self.from.is_empty() && common::plan_ok(&self.plan);
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Build the ladder" }, !ready || busy || net.busy("start")) { self.start(net, false); }
            if kit::act(ui, Kind::Secondary, "Add to the queue", !ready || net.busy("queue")) { self.queue(net, lab); }
        });
        kit::error(ui, &self.msg);
        if !self.note.is_empty() { kit::muted(ui, &self.note); }
        ui.add_space(SPACE[2]);
        for l in arr(lab, "ladders") { self.ladder_view(ui, net, lab, l); ui.add_space(SPACE[1]); }
    }
}
