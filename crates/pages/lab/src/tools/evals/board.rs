//! The Benchmarks scoreboard: Bob's `boardTable`, `classTables` and `classTable` (public/lab.js), over the `/api/lab`
//! view's `scores`, `packs` and `classes`. Pure table building here; drawing is a plain grid.
use crate::kit::{self, arr, b, n, num_text, s};
use egui::Ui;
use serde_json::{json, Value};
use std::cmp::Ordering;

/// A result table, as Bob's Save sends it (`title`, `head`, `rows`, `note`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table { pub title: String, pub head: Vec<String>, pub rows: Vec<Vec<String>>, pub note: String }

impl Table {
    pub fn body(&self, format: &str, hardware: bool) -> Value {
        json!({ "title": self.title, "head": self.head, "rows": self.rows, "note": self.note, "format": format, "hardware": hardware })
    }
}

/// How the scoreboard is shown: Bob's `ch.sort/down/by/kind/here/fits/wide`.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    /// "name", "size", "speed", "__more" or a pack id.
    pub sort: String,
    pub down: bool,
    /// "class" (one table per class of model) or "all" (every model in one table).
    pub by: String,
    /// "all", "moe" or "dense".
    pub kind: String,
    pub here: bool,
    pub fits: bool,
    pub wide: bool,
}

impl Default for Board {
    fn default() -> Self { Board { sort: "name".into(), down: false, by: "class".into(), kind: "all".into(), here: false, fits: false, wide: false } }
}

pub fn pack_title(p: &Value) -> String { let t = s(p, "title"); if t.is_empty() { s(p, "label").to_string() } else { t.to_string() } }
fn packs(lab: &Value) -> &[Value] { arr(lab, "packs") }
fn ranked(p: &Value) -> bool { p.get("ranked") != Some(&Value::Bool(false)) }
fn more(p: &Value) -> bool { s(p, "group") == "more" }
/// Packs that count towards Overall.
pub fn ranked_count(lab: &Value) -> usize { packs(lab).iter().filter(|p| ranked(p)).count() }
fn more_packs(lab: &Value) -> Vec<&Value> { packs(lab).iter().filter(|p| more(p) && ranked(p)).collect() }
pub fn has_more(lab: &Value) -> bool { !more_packs(lab).is_empty() }

/// Every pack as a column (for Save, and "Every benchmark as a column").
pub fn all_cols(lab: &Value) -> Vec<(String, String)> { packs(lab).iter().map(|p| (s(p, "id").to_string(), pack_title(p))).collect() }

/// The columns on screen: the first packs, the "more" packs folded into one column, then the unranked ones.
pub fn cols(lab: &Value, wide: bool) -> Vec<(String, String)> {
    if wide { return all_cols(lab); }
    let mut out: Vec<(String, String)> = packs(lab).iter().filter(|p| !more(p)).map(|p| {
        let t = pack_title(p);
        (s(p, "id").to_string(), if ranked(p) { t } else { format!("{} (not counted)", t) })
    }).collect();
    let m = more_packs(lab).len();
    if m > 0 { out.push(("__more".into(), format!("More benchmarks ({})", m))); }
    for p in packs(lab).iter().filter(|p| more(p) && !ranked(p)) { out.push((s(p, "id").to_string(), format!("{} (not counted)", pack_title(p)))); }
    out
}

fn score(r: &Value, id: &str) -> Option<f64> { r.get("scores").and_then(|x| x.get(id)).and_then(Value::as_f64) }
fn old(r: &Value, id: &str) -> bool { arr(r, "old").iter().any(|x| x.as_str() == Some(id)) }
fn opt(v: &Value, k: &str) -> Option<f64> { v.get(k).and_then(Value::as_f64) }
fn num(x: f64) -> String { num_text(&json!(x)) }

/// "71 ± 4" when the run-to-run variance is known, "-" when not run; Job speed shows its seconds.
pub fn with_wobble(r: &Value, id: &str) -> String {
    let Some(v) = r.get("scores").and_then(|x| x.get(id)).filter(|x| !x.is_null()) else { return "-".into() };
    if id == "jobspeed" { if let Some(sec) = r.get("jobSec").filter(|x| !x.is_null()) { return format!("{} s ({} right)", num_text(sec), num_text(v)); } }
    match r.get("wobble").and_then(|w| w.get(id)).filter(|x| !x.is_null()) { Some(w) => format!("{} ± {}", num_text(v), num_text(w)), None => num_text(v) }
}

/// The average of the "more" packs a model has run with the current test version: (mean, how many, of how many).
pub fn more_of(lab: &Value, r: &Value) -> Option<(f64, usize, usize)> {
    let m = more_packs(lab);
    let got: Vec<f64> = m.iter().filter_map(|p| { let id = s(p, "id"); if old(r, id) { None } else { score(r, id) } }).collect();
    if got.is_empty() { return None; }
    Some(((got.iter().sum::<f64>() / got.len() as f64).round(), got.len(), m.len()))
}

fn cell(lab: &Value, r: &Value, id: &str) -> String {
    if id == "__more" { return more_of(lab, r).map(|(m, k, of)| format!("{} ({} of {})", num(m), k, of)).unwrap_or_else(|| "-".into()); }
    with_wobble(r, id)
}

fn size(r: &Value) -> String { opt(r, "sizeGB").filter(|x| *x > 0.0).map(|x| format!("{} GB", num(x))).unwrap_or_else(|| "-".into()) }
fn tps(r: &Value) -> String { r.get("tps").filter(|x| !x.is_null()).map(num_text).unwrap_or_else(|| "-".into()) }
/// Total weights, and the active ones for a mixture of experts.
pub fn weights(r: &Value) -> String {
    match opt(r, "paramsB").filter(|x| *x > 0.0) {
        Some(p) => match opt(r, "activeB").filter(|x| *x > 0.0 && b(r, "moe")) { Some(a) => format!("{}B, {}B active", num(p), num(a)), None => format!("{}B", num(p)) },
        None => "-".into(),
    }
}
fn bench_line(r: &Value) -> String {
    let bn = &r["bench"];
    format!("llama-bench pp{} {} / tg{} {}", opt(bn, "prompt").map(num).unwrap_or_else(|| "512".into()), bn.get("read").map(num_text).unwrap_or_else(|| "-".into()), opt(bn, "gen").map(num).unwrap_or_else(|| "128".into()), bn.get("write").map(num_text).unwrap_or_else(|| "-".into()))
}

enum Key { T(String), N(f64) }
fn key_of(lab: &Value, r: &Value, k: &str) -> Key {
    match k {
        "name" => Key::T(s(r, "name").to_lowercase()),
        "size" => Key::N(opt(r, "sizeGB").unwrap_or(-1.0)),
        "speed" => Key::N(opt(r, "tps").unwrap_or(-1.0)),
        "__more" => Key::N(more_of(lab, r).map(|x| x.0).unwrap_or(-1.0)),
        id => Key::N(score(r, id).unwrap_or(-1.0)),
    }
}
fn cmp_key(a: &Key, b: &Key) -> Ordering {
    match (a, b) { (Key::T(x), Key::T(y)) => x.cmp(y), (Key::N(x), Key::N(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal), (Key::T(_), _) => Ordering::Less, _ => Ordering::Greater }
}

/// The class order: ran every benchmark first, then Overall, then speed, then the smaller file.
fn order(a: &Value, bb: &Value) -> Ordering {
    (b(bb, "all") as u8).cmp(&(b(a, "all") as u8))
        .then(opt(bb, "overall").unwrap_or(-1.0).partial_cmp(&opt(a, "overall").unwrap_or(-1.0)).unwrap_or(Ordering::Equal))
        .then(opt(bb, "tps").unwrap_or(0.0).partial_cmp(&opt(a, "tps").unwrap_or(0.0)).unwrap_or(Ordering::Equal))
        .then(opt(a, "sizeGB").unwrap_or(0.0).partial_cmp(&opt(bb, "sizeGB").unwrap_or(0.0)).unwrap_or(Ordering::Equal))
}

impl Board {
    /// Bob's `ch.sort` press: the same column flips the direction; a new column starts descending (ascending for Name).
    pub fn sort_by(&mut self, key: &str) {
        self.down = if self.sort == key { !self.down } else { key != "name" };
        self.sort = key.to_string();
    }

    /// Every model in one table, sorted by the chosen column. `for_save` uses every pack as a column.
    pub fn all_table(&self, lab: &Value, for_save: bool) -> Table {
        let mut rows: Vec<&Value> = arr(lab, "scores").iter().collect();
        let c = if for_save { all_cols(lab) } else { cols(lab, self.wide) };
        rows.sort_by(|x, y| { let o = cmp_key(&key_of(lab, x, &self.sort), &key_of(lab, y, &self.sort)); if self.down { o.reverse() } else { o } });
        let mut head = vec!["Model".to_string()];
        head.extend(c.iter().map(|(_, t)| t.clone()));
        head.push("Size".into()); head.push("Tokens/s".into());
        Table {
            title: "Lab scoreboard".into(), head,
            rows: rows.iter().map(|r| { let mut row = vec![s(r, "name").to_string()]; row.extend(c.iter().map(|(id, _)| cell(lab, r, id))); row.push(size(r)); row.push(tps(r)); row }).collect(),
            note: "Scores out of 100, temperature 0, thinking off. ± is the run-to-run variance over three runs: a gap smaller than it may be noise. Comparable only with other scores from this machine.".into(),
        }
    }

    /// The rows the class view shows, after the All/MoE/Dense, Made here and Fits filters.
    pub fn class_rows<'v>(&self, lab: &'v Value) -> Vec<&'v Value> {
        let card = n(lab, "cardGB");
        arr(lab, "scores").iter().filter(|r| {
            (self.kind == "all" || (self.kind == "moe") == b(r, "moe"))
                && (!self.here || b(r, "madeHere"))
                && (!self.fits || card <= 0.0 || opt(r, "sizeGB").map(|x| x > 0.0 && x <= card).unwrap_or(false))
        }).collect()
    }

    /// The classes, each with its rows in place order (the "Not placed yet" class last).
    pub fn classes<'v>(&self, lab: &'v Value) -> Vec<(String, String, String, Vec<&'v Value>)> {
        let rows = self.class_rows(lab);
        let mut cl: Vec<(String, String, String)> = arr(lab, "classes").iter().map(|c| (s(c, "id").to_string(), s(c, "label").to_string(), s(c, "hint").to_string())).collect();
        cl.push((String::new(), "Not placed yet".into(), "Scored before classes existed. Run any benchmark on it again to place it.".into()));
        cl.into_iter().filter_map(|(id, label, hint)| {
            let mut list: Vec<&Value> = rows.iter().copied().filter(|r| s(r, "cls") == id).collect();
            if list.is_empty() { return None; }
            list.sort_by(|a, bb| order(a, bb));
            Some((id, label, hint, list))
        }).collect()
    }

    /// The class boards as one table for Save, with the class in its own column.
    pub fn class_table(&self, lab: &Value) -> Table {
        let classes = arr(lab, "classes");
        let name = |id: &str| classes.iter().find(|c| s(c, "id") == id).map(|c| s(c, "label").to_string()).unwrap_or_else(|| "Not placed yet".into());
        let pos = |id: &str| classes.iter().position(|c| s(c, "id") == id).map(|i| i as i64).unwrap_or(-1);
        let mut rows = self.class_rows(lab);
        rows.sort_by(|a, bb| pos(s(a, "cls")).cmp(&pos(s(bb, "cls"))).then(order(a, bb)));
        let c = all_cols(lab);
        let mut head: Vec<String> = ["Class", "Model", "Overall", "Parameters", "Quantization", "Size", "Tokens/s"].iter().map(|x| x.to_string()).collect();
        head.extend(c.iter().map(|(_, t)| t.clone()));
        Table {
            title: "Lab leaderboard by class".into(), head,
            rows: rows.iter().map(|r| {
                let speed = if r.get("bench").map(|x| x.is_object()).unwrap_or(false) { format!("{} ({})", tps(r), bench_line(r)) } else { tps(r) };
                let mut row = vec![name(s(r, "cls")), s(r, "name").to_string(), r.get("overall").filter(|x| !x.is_null()).map(num_text).unwrap_or_else(|| "-".into()), weights(r), if s(r, "quant").is_empty() { "-".into() } else { s(r, "quant").to_string() }, size(r), speed];
                row.extend(c.iter().map(|(id, _)| match score(r, id) { None => "-".into(), Some(v) if old(r, id) => format!("{} (older test)", num(v)), Some(_) => with_wobble(r, id) }));
                row
            }).collect(),
            note: "Classes by total parameters. Overall is the mean of every benchmark at its current version; models that have not run them all rank below those that have. Scores out of 100, temperature 0, thinking off. Comparable only with other scores from this machine.".into(),
        }
    }
}

/// A plain striped grid of a table's head and rows.
pub fn grid(ui: &mut Ui, id: &str, head: &[String], rows: &[Vec<String>]) {
    egui::Grid::new(id).striped(true).num_columns(head.len().max(1)).show(ui, |ui| {
        for h in head { ui.label(lightsmith_ui::widgets::strong(h, lightsmith_ui::tokens::SMALL)); }
        ui.end_row();
        for r in rows { for c in r { ui.label(c); } ui.end_row(); }
    });
}

/// One class's board: place, model, Overall (with how many run), parameters, quantization, size, speed, and the columns.
pub fn draw_class(ui: &mut Ui, lab: &Value, board: &Board, id: &str, label: &str, hint: &str, list: &[&Value]) {
    let cols = cols(lab, board.wide);
    let ranked_n = ranked_count(lab);
    kit::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| { ui.label(lightsmith_ui::widgets::strong(label, lightsmith_ui::tokens::BODY)); kit::muted(ui, hint); });
        egui::ScrollArea::horizontal().id_salt(("evals-class-scroll", id)).show(ui, |ui| {
            egui::Grid::new(("evals-class", id)).striped(true).show(ui, |ui| {
                for h in ["Place", "Model", "Overall", "Parameters", "Quantization", "Size", "Tokens/s"] { ui.label(lightsmith_ui::widgets::strong(h, lightsmith_ui::tokens::SMALL)); }
                for (_, t) in &cols { ui.label(lightsmith_ui::widgets::strong(t, lightsmith_ui::tokens::SMALL)); }
                ui.end_row();
                for (i, r) in list.iter().enumerate() {
                    let best = i == 0 && b(r, "all") && !id.is_empty();
                    ui.horizontal(|ui| {
                        ui.label(if id.is_empty() { "-".to_string() } else { (i + 1).to_string() });
                        if best { lightsmith_ui::widgets::badge(ui, lightsmith_ui::widgets::Status::Ok, "Best in class"); }
                    });
                    ui.vertical(|ui| { ui.label(s(r, "name")); if b(r, "madeHere") { kit::muted(ui, "Made here"); } });
                    ui.vertical(|ui| {
                        ui.label(r.get("overall").filter(|x| !x.is_null()).map(num_text).unwrap_or_else(|| "-".into()));
                        let ran = n(r, "ran") as usize;
                        if ran > 0 && ran < ranked_n { kit::muted(ui, &format!("{} of {} run", ran, ranked_n)); }
                    });
                    ui.label(weights(r));
                    ui.label(if s(r, "quant").is_empty() { "-" } else { s(r, "quant") });
                    ui.label(size(r));
                    ui.vertical(|ui| { ui.label(tps(r)); if r.get("bench").map(|x| x.is_object()).unwrap_or(false) { kit::muted(ui, &bench_line(r)); } });
                    for (cid, _) in &cols {
                        if cid == "__more" {
                            ui.vertical(|ui| match more_of(lab, r) { Some((m, k, of)) => { ui.label(num(m)); kit::muted(ui, &format!("{} of {} run", k, of)); } None => { ui.label("-"); } });
                        } else {
                            match score(r, cid) {
                                None => { ui.label("-"); }
                                Some(v) if old(r, cid) => { ui.label(egui::RichText::new(num(v)).strikethrough().color(lightsmith_ui::widgets::theme(ui).muted)).on_hover_text("From an older version of this test; not counted."); }
                                Some(_) => { ui.label(with_wobble(r, cid)); }
                            }
                        }
                    }
                    ui.end_row();
                }
            });
        });
    });
}
