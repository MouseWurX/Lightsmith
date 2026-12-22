// The Lab's POST jobs that only read and write the Lab's files (lab-routes.js and the Lab class it calls): saving a
// recipe, Save for a result table, Compare (and its saved copy), the Lab's engine pick, the Forge's start switch, your
// own challenge packs, a Challenges run's question log. Nothing here runs an engine, rents a card or reads a key.
//
// Group "lab-writes" (off by default): they write files Node reads on each call, but some read the run list, which
// Node holds in memory (lab.runs, read from runs.json at start), so they switch on at the cut-over with the rest of
// the Lab's writes. Everything a Lab route throws answers 400 with its words, as labRoute's catch does; another device
// gets 403 before any of these runs (Compare without saving excepted, as in Node).

use crate::config::Settings;
use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_models_dir};
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) fn body(c: &Call) -> Value {
    let mut b = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    js::normalize(&mut b);
    b
}

pub(crate) fn not_local() -> Reply {
    Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.")
}

fn lab_table() -> &'static Value {
    &crate::voice::tables()["lab"]
}

fn view_table() -> &'static Value {
    &crate::voice::tables()["labView"]
}

/// What a JavaScript TypeError says when a field is read off null or undefined.
pub(crate) fn cannot_read(what: &Value, field: &str) -> String {
    format!("Cannot read properties of {} (reading '{field}')", if what.is_null() { "null" } else { "undefined" })
}

/// lab-measure.js slugOf: lower case, runs of anything but a-z0-9 one dash, none at the ends, 48 long, or lab-brain.
pub fn slug_of(v: Option<&Value>) -> String {
    static RUNS: OnceLock<Regex> = OnceLock::new();
    let low = js::string_or_empty(v).to_lowercase();
    let dashed = RUNS.get_or_init(|| Regex::new("[^a-z0-9]+").unwrap()).replace_all(&low, "-");
    let s = js::slice(dashed.trim_matches('-'), 48);
    if s.is_empty() {
        "lab-brain".into()
    } else {
        s
    }
}

/// `new Date(ms).toISOString().replace(/[:T]/g, '-').slice(0, 19)`: a file name's time stamp.
pub(crate) fn stamp(ms: f64) -> String {
    js::iso_time(ms).replace([':', 'T'], "-").chars().take(19).collect()
}

/// lab-measure.js writeJson: spaced by one, through a .part file.
pub(crate) fn write_json(f: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = PathBuf::from(format!("{}.part", f.display()));
    std::fs::write(&part, crate::saving::spaced(v, 1))?;
    std::fs::rename(&part, f)
}

pub(crate) fn io(e: std::io::Error) -> Reply {
    Reply::err(400, &e.to_string())
}

/// `[...new Set(list)]`: the first of each value, in order.
pub(crate) fn unique(list: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for x in list {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

// ---------------------------------------------------------------- saving a recipe (lab.js saveRecipe)

/// lab-measure.js cleanRecipe: a recipe as the page sends it, cleaned. `r` is not null or undefined.
pub fn clean_recipe(r: &Value) -> Value {
    let empty = json!({});
    let s = js::or(get(r, "smaller"), &empty);
    let sc = get(s, "cut");
    let how = sc.and_then(|c| get(c, "how")).and_then(Value::as_str).filter(|h| matches!(*h, "file" | "cover" | "reap")).unwrap_or("busiest");
    let cut = match sc {
        Some(c @ (Value::Object(_) | Value::Array(_))) => {
            let mut o = Map::new();
            o.insert("how".into(), json!(how));
            let n = js::number(get(c, "keep"));
            let keep = if how == "cover" && (n.is_nan() || n == 0.0) { 0.0 } else { (if n.is_nan() { 0.0 } else { n }).clamp(1.0, 1024.0) };
            o.insert("keep".into(), js::num(keep));
            o.insert("file".into(), get(c, "file").filter(|f| f.is_string()).cloned().unwrap_or(json!("")));
            if get(c, "fold") == Some(&json!(true)) {
                o.insert("fold".into(), json!(true));
            }
            // Lightsmith: cutting in steps (lab_plans.rs checks the numbers against the model).
            let steps: Vec<Value> = get(c, "steps").and_then(Value::as_array).into_iter().flatten().map(|x| js::number(Some(x))).filter(|n| n.is_finite() && *n >= 1.0).take(8).map(|n| js::num(n.trunc().min(1024.0))).collect();
            if !steps.is_empty() {
                o.insert("steps".into(), Value::Array(steps));
            }
            if how == "cover" {
                let cover = js::number(get(c, "cover"));
                o.insert("cover".into(), js::num(if [0.9, 0.95, 0.99].contains(&cover) { cover } else { 0.95 }));
                let strong: Vec<Value> = js::concat_list(get(c, "strong")).iter().map(|x| json!(js::slice(&js::string(Some(x)), 40))).collect();
                o.insert("strong".into(), Value::Array(unique(strong).into_iter().take(30).collect()));
            }
            Value::Object(o)
        }
        _ => Value::Null,
    };
    let l = js::or(get(r, "lessons"), &empty);
    let kind = get(l, "kind").and_then(Value::as_str).filter(|k| matches!(*k, "file" | "chats" | "none" | "set")).unwrap_or("none");
    let chunks = {
        let n = js::number(get(l, "chunks"));
        let n = if n.is_nan() || n == 0.0 { 200.0 } else { n };
        n.clamp(20.0, 2000.0)
    };
    let types: Vec<Value> = view_table()["runningTypes"].as_array().cloned().unwrap_or_default();
    // Q2_K is Lightsmith's own addition to the running types (with Q2_0 for odd shapes).
    let files = unique(js::concat_list(get(s, "files")).into_iter().filter(|t| types.contains(t) || t == "Q2_K").collect());
    let has_cut = !cut.is_null();
    let tries = has_cut && get(s, "try") == Some(&json!(true));
    let fit = js::number(get(s, "fit"));
    let odd_q2 = get(s, "oddQ2") == Some(&json!(true));
    let template = get(r, "template").filter(|t| lab_table()["templates"].as_array().is_some_and(|l| l.iter().any(|x| Some(&x["template"]) == Some(*t)))).cloned().unwrap_or(json!(""));
    let mut out = json!({
        "template": template,
        "name": js::slice(js::trim(&js::string_or_empty(get(r, "name")).replace(['\r', '\n'], " ")), 60),
        "from": js::slice(&js::string_or_empty(get(r, "from")), 120),
        "lessons": {
            "kind": kind,
            "file": get(l, "file").filter(|f| f.is_string()).cloned().unwrap_or(json!("")),
            "set": if get(l, "kind") == Some(&json!("set")) { json!(slug_of(get(l, "set"))) } else { json!("") },
            "chunks": js::num(chunks),
        },
        "smaller": {
            "sight": get(s, "sight") == Some(&json!(true)),
            "hearing": get(s, "hearing") == Some(&json!(true)),
            "cut": cut,
            "files": files,
            "measure": get(s, "measure") == Some(&json!(true)),
            "try": tries,
            "tryStop": tries && get(s, "tryStop") != Some(&json!(false)),
        },
        "test": { "compare": get(r, "test").and_then(|t| get(t, "compare")) != Some(&json!(false)) },
    });
    // Lightsmith's squeeze options go only when set, so other recipes keep Bob's exact shape.
    if fit.is_finite() && fit > 0.0 {
        out["smaller"]["fit"] = js::num(fit.min(4000.0));
    }
    if odd_q2 {
        out["smaller"]["oddQ2"] = json!(true);
    }
    out
}

/// POST /api/lab/recipe: lab.js saveRecipe. A saved recipe holds choices, not paths (the lesson file and the keep
/// list's file are blanked), the newest 50 by name are kept, and the answer is the whole list as it was before the
/// trim (Node returns the list it built, not the one it wrote).
pub fn recipe(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let r = match get(&bd, "recipe") {
        None => json!({}),
        Some(Value::Null) => return Reply::err(400, &cannot_read(&Value::Null, "smaller")),
        Some(v) => v.clone(),
    };
    match save_recipe(&b.cfg(), &r) {
        Ok(list) => Reply::ok(json!({ "recipes": list })),
        Err(e) => Reply::err(400, &e),
    }
}

/// lab.js saveRecipe: the recipe cleaned, its files blanked, saved over one of the same name (the newest 50 kept).
/// Gives the whole list as it was before the trim, as Node does.
pub(crate) fn save_recipe(cfg: &Value, r: &Value) -> Result<Vec<Value>, String> {
    let mut r = clean_recipe(r);
    if r["name"] == "" {
        return Err("Give the recipe a name.".into());
    }
    r["lessons"]["file"] = json!("");
    if let Some(cut) = r["smaller"]["cut"].as_object_mut() {
        cut.insert("file".into(), json!(""));
    }
    let file = lab_dir(cfg).join("recipes.json");
    let mut list = match js::read_json_strict(&file) {
        None => vec![],
        Some(Value::Array(a)) => a,
        Some(Value::Null) => return Err(cannot_read(&Value::Null, "filter")),
        Some(_) => return Err("readJson(...).filter is not a function".into()),
    };
    if let Some(bad) = list.iter().find(|x| x.is_null()) {
        return Err(cannot_read(bad, "name"));
    }
    list.retain(|x| get(x, "name") != Some(&r["name"]));
    if let Value::Object(o) = &mut r {
        o.insert("at".into(), js::num(js::now_ms().floor()));
    }
    list.push(r);
    let kept: Vec<Value> = list[list.len().saturating_sub(50)..].to_vec();
    write_json(&file, &Value::Array(kept)).map_err(|e| e.to_string())?;
    Ok(list)
}

// ---------------------------------------------------------------- Save (lab-challenge-jobs.js saveResult)

/// lab-measure.js cell: plain text, line breaks as one space, 200 long.
fn cell(v: &Value) -> String {
    static BREAKS: OnceLock<Regex> = OnceLock::new();
    if v.is_null() {
        return String::new();
    }
    let t = BREAKS.get_or_init(|| Regex::new(r"[\r\n]+").unwrap()).replace_all(&js::string(Some(v)), " ").into_owned();
    js::slice(&t, 200)
}

/// lab-measure.js resultText: the table as CSV, JSON or Markdown, with the foot line (not in CSV).
fn result_text(r: &Value, version: &str, hardware: &str, when: &str) -> String {
    let foot: Vec<String> = [format!("Made with Bob{}'s Computer Science Lab", if version.is_empty() { String::new() } else { format!(" {version}") }), when.to_string(), hardware.to_string()].into_iter().filter(|s| !s.is_empty()).collect();
    let foot = foot.join(" · ");
    let strs = |v: &Value| v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default();
    let head = strs(&r["head"]);
    let rows: Vec<Vec<String>> = r["rows"].as_array().map(|a| a.iter().map(strs).collect()).unwrap_or_default();
    match r["format"].as_str() {
        Some("csv") => {
            let q = |v: &String| if v.contains(['"', ',', '\n']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.clone() };
            let lines: Vec<String> = std::iter::once(&head).chain(rows.iter()).map(|l| l.iter().map(q).collect::<Vec<_>>().join(",")).collect();
            lines.join("\n") + "\n"
        }
        Some("json") => {
            let mut o = Map::new();
            o.insert("title".into(), r["title"].clone());
            o.insert("head".into(), r["head"].clone());
            o.insert("rows".into(), r["rows"].clone());
            if r["note"] != "" {
                o.insert("note".into(), r["note"].clone());
            }
            o.insert("made".into(), json!(foot));
            crate::saving::spaced(&Value::Object(o), 1)
        }
        _ => {
            let esc = |v: &String| v.replace('|', "\\|");
            let note = r["note"].as_str().unwrap_or("");
            format!(
                "# {}\n\n| {} |\n|{}|\n{}\n\n{}_{foot}_\n",
                r["title"].as_str().unwrap_or(""),
                head.iter().map(esc).collect::<Vec<_>>().join(" | "),
                head.iter().map(|_| " --- ").collect::<Vec<_>>().join("|"),
                rows.iter().map(|l| format!("| {} |", l.iter().map(esc).collect::<Vec<_>>().join(" | "))).collect::<Vec<_>>().join("\n"),
                if note.is_empty() { String::new() } else { format!("{note}\n\n") },
            )
        }
    }
}

/// Buffer.from(text, 'base64') for text of base64 letters, '+', '/' and '='. Node stops at the first '='; None for
/// text with letters after one (unproven in our lab, as we have yet to test how Node reads those).
fn base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if body.contains('=') {
        return None;
    }
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for &c in body.as_bytes() {
        acc = (acc << 6) | u32::from(val(c));
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// POST /api/lab/save: lab-challenge-jobs.js saveResult. The page's table (or a picture of it) as a file in the Lab's
/// results folder; the answer names the file only.
pub fn save(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let head: Vec<Value> = js::concat_list(get(&bd, "head")).iter().take(20).map(|v| json!(cell(v))).collect();
    let width = if head.is_empty() { 20 } else { head.len() };
    let rows: Vec<Value> = js::concat_list(get(&bd, "rows")).iter().take(200).map(|r| Value::Array(js::concat_list(Some(r)).iter().take(width).map(|v| json!(cell(v))).collect())).collect();
    let format = get(&bd, "format").and_then(Value::as_str).filter(|f| matches!(*f, "md" | "csv" | "json" | "png")).unwrap_or("md");
    let title = js::slice(&cell(get(&bd, "title").unwrap_or(&Value::Null)), 80);
    let title = if title.is_empty() { "Lab result".to_string() } else { title };
    let r = json!({ "title": title, "head": head, "rows": rows, "note": cell(get(&bd, "note").unwrap_or(&Value::Null)), "format": format, "hardware": get(&bd, "hardware") == Some(&json!(true)) });
    if head.is_empty() {
        return Reply::err(400, "There's nothing to save yet.");
    }
    let cfg = b.cfg();
    let dir = lab_dir(&cfg).join("results");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return io(e);
    }
    let now = js::now_ms();
    let file = dir.join(format!("{}-{}.{format}", slug_of(Some(&json!(title))), stamp(now)));
    let bytes = if format == "png" {
        static PNG: OnceLock<Regex> = OnceLock::new();
        let text = js::string_or_empty(get(&bd, "png"));
        let Some(m) = PNG.get_or_init(|| Regex::new(r"^data:image/png;base64,([A-Za-z0-9+/=]+)$").unwrap()).captures(&text) else {
            return Reply::err(400, "The picture didn't come through. Try again.");
        };
        let Some(buf) = base64(&m[1]) else { return Reply::err(501, "not ported yet: a picture whose base64 has letters after its padding") };
        if buf.len() > 8 * 1024 * 1024 || buf.get(1..4) != Some(b"PNG".as_slice()) {
            return Reply::err(400, "That isn't a picture I can save.");
        }
        buf
    } else {
        let hardware = if r["hardware"] == true { crate::lab_view::hardware_line(&cfg, &b.machine) } else { String::new() };
        result_text(&r, &crate::catalog::version_label(), &hardware, &js::iso_time(now)[..10]).into_bytes()
    };
    if let Err(e) = std::fs::write(&file, bytes) {
        return io(e);
    }
    Reply::ok(json!({ "file": file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }))
}

// ---------------------------------------------------------------- Compare (lab.js compare, lab-measure.js compareTable)

/// lab.js measures with each record: <lab models>/<brain>/measure.json and measure-parent.json.
pub(crate) fn measures_with_records(cfg: &Value) -> Vec<(String, Value)> {
    let root = lab_models_dir(cfg);
    let mut dirs: Vec<String> = std::fs::read_dir(&root).map(|r| r.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    dirs.sort();
    let mut out = vec![];
    for d in dirs {
        for f in ["measure.json", "measure-parent.json"] {
            let Some(rec) = js::read_json_strict(&root.join(&d).join(f)) else { continue };
            if truthy(js::at(&rec, &["brain", "name"])) {
                out.push((format!("{d}/{f}"), rec));
            }
        }
    }
    out
}

/// lab-measure.js flat: nested objects as dotted keys (lists and plain values kept), in JavaScript's key order.
fn flat(o: &Value, pre: &str, out: &mut Map<String, Value>) {
    let Value::Object(m) = o else { return };
    for (k, v) in m {
        let key = if pre.is_empty() { k.clone() } else { format!("{pre}.{k}") };
        match v {
            Value::Object(_) => flat(v, &key, out),
            _ => {
                out.insert(key, v.clone());
            }
        }
    }
}

const FIELD_LABELS: [(&str, &str); 11] = [
    ("brain.sizeGB", "Size (GB)"),
    ("brain.expertsKept", "Experts per layer"),
    ("brain.quant", "File type"),
    ("brain.template", "Template"),
    ("brain.parent", "Made from"),
    ("where.place", "Where"),
    ("where.card", "Card"),
    ("where.engine", "Engine"),
    ("when", "Tested on"),
    ("speed.tps", "Words a second"),
    ("speed.prefillTps", "Reading speed (words a second)"),
];

/// lab-measure.js compareTable: one row per field, a column per record, and the difference when there are two.
fn compare_table(records: &[Value]) -> Value {
    let flats: Vec<Map<String, Value>> = records
        .iter()
        .map(|r| {
            let mut m = Map::new();
            flat(r, "", &mut m);
            let mut v = Value::Object(m);
            js::normalize(&mut v);
            match v {
                Value::Object(m) => m,
                _ => Map::new(),
            }
        })
        .collect();
    let mut keys: Vec<String> = vec![];
    for f in &flats {
        for k in f.keys() {
            if !keys.contains(k) && k != "brain.name" && k != "brain.sha256" && k != "where.settings" {
                keys.push(k.clone());
            }
        }
    }
    let order = |k: &str| if k.starts_with("scores.") { 0 } else if k.starts_with("speed.") { 1 } else if k.starts_with("memory.") { 2 } else if k.starts_with("brain.") { 3 } else { 4 };
    keys.sort_by_key(|k| order(k));
    let templates = lab_table()["templates"].as_array().cloned().unwrap_or_default();
    let rows: Vec<Value> = keys
        .iter()
        .map(|k| {
            let values: Vec<Value> = flats
                .iter()
                .map(|f| match f.get(k) {
                    None => Value::Null,
                    Some(v) if k == "brain.template" => templates.iter().find(|t| &t["template"] == v).map(|t| t["title"].clone()).filter(|t| truthy(Some(t))).unwrap_or_else(|| v.clone()),
                    Some(v) => v.clone(),
                })
                .collect();
            let label = FIELD_LABELS.iter().find(|(f, _)| f == k).map(|(_, l)| l.to_string()).unwrap_or_else(|| match k.strip_prefix("scores.") {
                Some(rest) => format!("{rest} (out of 100)"),
                None => k.clone(),
            });
            let mut row = Map::new();
            row.insert("field".into(), json!(k));
            row.insert("label".into(), json!(label));
            if let [Value::Number(a), Value::Number(b)] = values.as_slice() {
                let (a, b) = (a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0));
                let d = js::round((b - a) * 10.0) / 10.0;
                let plus = if d > 0.0 { "+" } else { "" };
                let pct = if a != 0.0 { format!(" ({plus}{}%)", js::num_text(js::round((100.0 * d) / a))) } else { String::new() };
                row.insert("values".into(), Value::Array(values.clone()));
                row.insert("diff".into(), js::num(d));
                row.insert("diffText".into(), json!(format!("{plus}{}{pct}", js::num_text(if d == 0.0 { 0.0 } else { d }))));
            } else {
                row.insert("values".into(), Value::Array(values));
            }
            Value::Object(row)
        })
        .collect();
    let names: Vec<Value> = records.iter().map(|r| js::at(r, &["brain", "name"]).filter(|n| truthy(Some(n))).cloned().unwrap_or(json!("?"))).collect();
    json!({ "names": names, "rows": rows })
}

/// lab-measure.js compareCsv: the table as CSV with Windows line ends.
fn compare_csv(table: &Value) -> String {
    let cell = |v: &Value| -> String {
        if v.is_null() {
            return String::new();
        }
        let s = js::string(Some(v));
        if s.contains(['"', ',', '\n']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    };
    let names = table["names"].as_array().cloned().unwrap_or_default();
    let two = names.len() == 2;
    let mut first = vec![json!("Field")];
    first.extend(names);
    if two {
        first.push(json!("Difference"));
    }
    let mut lines = vec![first.iter().map(cell).collect::<Vec<_>>().join(",")];
    for r in table["rows"].as_array().into_iter().flatten() {
        let mut l = vec![r["label"].clone()];
        l.extend(r["values"].as_array().cloned().unwrap_or_default());
        if two {
            l.push(r.get("diffText").cloned().filter(|d| truthy(Some(d))).unwrap_or(json!("")));
        }
        lines.push(l.iter().map(cell).collect::<Vec<_>>().join(","));
    }
    lines.join("\r\n") + "\r\n"
}

/// POST /api/lab/compare: lab.js compare. Without `save` any device may ask (the table only); with it, this computer
/// only, and the table is also written to <lab models>/compare as CSV (save "csv") or JSON (anything else).
pub fn compare(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let save = truthy(get(&bd, "save"));
    if save && !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let all = measures_with_records(&cfg);
    let picked: Vec<Value> = js::concat_list(get(&bd, "ids")).iter().filter_map(|id| all.iter().find(|(m, _)| Some(m.as_str()) == id.as_str()).map(|(_, r)| r.clone())).collect();
    if picked.len() < 2 {
        return Reply::err(400, "Pick at least two brains to compare.");
    }
    let table = compare_table(&picked);
    if !save {
        return Reply::ok(json!({ "table": table }));
    }
    let csv = get(&bd, "save") == Some(&json!("csv"));
    let dir = lab_models_dir(&cfg).join("compare");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return io(e);
    }
    let name = format!("compare-{}.{}", stamp(js::now_ms()), if csv { "csv" } else { "json" });
    let text = if csv { compare_csv(&table) } else { crate::saving::spaced(&json!({ "records": picked, "table": table }), 1) };
    if let Err(e) = std::fs::write(dir.join(&name), text) {
        return io(e);
    }
    Reply::ok(json!({ "table": table, "file": name }))
}

// ---------------------------------------------------------------- the Lab's engine and the Forge's start switch

/// POST /api/lab/engine: lab.js setLabEngine, `String(b.engine ?? '')`, kept only when it is one of the Lab's
/// engines; answers the engine view as the next job will see it.
pub fn engine(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let pick = match get(&bd, "engine") {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    };
    let v = if view_table()["labEngines"].as_array().is_some_and(|l| l.iter().any(|x| x == pick.as_str())) { pick } else { String::new() };
    let mut s = Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&json!({ "labEngine": v })) {
        return Reply::err(400, &e.to_string());
    }
    let mut cfg = s.cfg.clone();
    cfg["labEngine"] = json!(v);
    Reply::ok(crate::lab_view::engine_view(&cfg, &b.machine))
}

/// POST /api/lab/forge/allow: lab.js allowForge, `b.on === true`.
pub fn forge_allow(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let on = get(&body(c), "on") == Some(&json!(true));
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&json!({ "labForgeStart": on })) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "allowed": on }))
}

// ---------------------------------------------------------------- your own packs (lab-mypacks.js)

const MY_MAX_ITEMS: usize = 200;
const MY_MAX_Q: usize = 6000;
const MY_MAX_PATTERN: usize = 200;
const MY_MAX_FILE: usize = 2 * 1024 * 1024;
const CHECKS: [&str; 7] = ["letter", "number", "contains", "exact", "pattern", "declines", "answers"];
/// What `CHECKS[check]` also finds on any JavaScript object: a check by one of these names passes, with its "a" kept
/// as it came (Node behaviour kept).
const OBJECT_NAMES: [&str; 12] = ["constructor", "__defineGetter__", "__defineSetter__", "hasOwnProperty", "__lookupGetter__", "__lookupSetter__", "isPrototypeOf", "propertyIsEnumerable", "toString", "valueOf", "__proto__", "toLocaleString"];

/// lab-mypacks.js slug: like slugOf, 40 long, and empty when nothing is left.
fn pack_slug(s: &str) -> String {
    static RUNS: OnceLock<Regex> = OnceLock::new();
    let low = s.to_lowercase();
    let dashed = RUNS.get_or_init(|| Regex::new("[^a-z0-9]+").unwrap()).replace_all(&low, "-");
    js::slice(dashed.trim_matches('-'), 40)
}

/// Whether `new RegExp(a, 'i')` would take this pattern: Some(true) or Some(false) when this port can tell, None for a
/// pattern whose JavaScript reading it can't be sure of (inline flags, named groups in another syntax, \p and the like).
fn js_pattern_ok(a: &str) -> Option<bool> {
    static ODD: OnceLock<Regex> = OnceLock::new();
    let odd = ODD.get_or_init(|| Regex::new(r"\(\?[^:=!<]|\(\?<[^=!]|\\[pPAzZkKbBuxc0-9]|\[\[|\{").unwrap());
    if odd.is_match(a) {
        return None;
    }
    match Regex::new(&format!("(?i){a}")) {
        Ok(_) => Some(true),
        Err(_) => None,
    }
}

/// lab-mypacks.js cleanMyPack on the text the page sends: Ok((pack, problems)) or Err(a 501 reason).
pub(crate) fn clean_my_pack(raw: &str) -> Result<(Option<Value>, Vec<String>), String> {
    if js::len16(raw) > MY_MAX_FILE {
        return Ok((None, vec!["That file is too big for a challenge pack (2 MB at most).".into()]));
    }
    if raw.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')) {
        return Ok((None, vec!["That isn't valid JSON: Unexpected end of JSON input".into()]));
    }
    let Ok(mut j) = serde_json::from_str::<Value>(raw) else {
        return Err("a pack that isn't valid JSON (V8's words for why)".into());
    };
    js::normalize(&mut j);
    let Value::Object(_) = &j else {
        return Ok((None, vec!["A pack is a JSON object with a \"title\" and a list of \"items\".".into()]));
    };
    let mut problems: Vec<String> = vec![];
    let title = js::slice(js::trim(&js::string_or_empty(get(&j, "title")).replace(['\r', '\n'], " ")), 60);
    if title.is_empty() || pack_slug(&title).is_empty() {
        problems.push("Give the pack a \"title\".".into());
    }
    let items = get(&j, "items").and_then(Value::as_array).cloned().unwrap_or_default();
    if items.is_empty() {
        problems.push("Add at least one item to \"items\".".into());
    }
    if items.len() > MY_MAX_ITEMS {
        problems.push(format!("A pack can have up to {MY_MAX_ITEMS} items; this one has {}.", items.len()));
    }
    let mut out: Vec<Value> = vec![];
    for (i, it) in items.iter().take(MY_MAX_ITEMS).enumerate() {
        let n = i + 1;
        let q = get(it, "q").and_then(Value::as_str).unwrap_or("").to_string();
        let check = js::string_or_empty(get(it, "check"));
        if js::trim(&q).is_empty() {
            problems.push(format!("Item {n} has no question (\"q\")."));
            continue;
        }
        if js::len16(&q) > MY_MAX_Q {
            problems.push(format!("Item {n}'s question is too long ({MY_MAX_Q} characters at most)."));
            continue;
        }
        if !CHECKS.contains(&check.as_str()) && !OBJECT_NAMES.contains(&check.as_str()) {
            problems.push(format!("Item {n}: \"check\" must be one of {}.", CHECKS.join(", ")));
            continue;
        }
        let system = get(it, "system").and_then(Value::as_str).map(|s| js::slice(s, 4000)).unwrap_or_default();
        let mut a = get(it, "a").cloned();
        match check.as_str() {
            "letter" => {
                let l = js::trim(&js::string_or_empty(a.as_ref())).to_uppercase();
                if !matches!(l.as_str(), "A" | "B" | "C" | "D") {
                    problems.push(format!("Item {n}: a letter check needs \"a\" to be A, B, C or D."));
                    continue;
                }
                a = Some(json!(l));
            }
            "number" => {
                let x = js::number(a.as_ref());
                if !x.is_finite() {
                    problems.push(format!("Item {n}: a number check needs a number in \"a\"."));
                    continue;
                }
                a = Some(js::num(x));
            }
            "contains" => {
                let words: Vec<Value> = js::concat_list(a.as_ref()).iter().map(|x| js::trim(&js::string(Some(x))).to_string()).filter(|s| !s.is_empty()).take(10).map(Value::String).collect();
                if words.is_empty() {
                    problems.push(format!("Item {n}: a contains check needs words in \"a\"."));
                    continue;
                }
                a = Some(Value::Array(words));
            }
            "exact" => {
                let t = match &a {
                    None | Some(Value::Null) => String::new(),
                    v => js::trim(&js::string(v.as_ref())).to_string(),
                };
                if t.is_empty() {
                    problems.push(format!("Item {n}: an exact check needs the answer in \"a\"."));
                    continue;
                }
                a = Some(json!(t));
            }
            "pattern" => {
                let t = js::string_or_empty(a.as_ref());
                if t.is_empty() || js::len16(&t) > MY_MAX_PATTERN {
                    problems.push(format!("Item {n}: a pattern check needs a pattern in \"a\" ({MY_MAX_PATTERN} characters at most)."));
                    continue;
                }
                match js_pattern_ok(&t) {
                    Some(true) => {}
                    _ => return Err("a pattern this port can't check as JavaScript would (V8's words for why it fails)".into()),
                }
                a = Some(json!(t));
            }
            "declines" | "answers" => a = None,
            _ => {}
        }
        let mut o = Map::new();
        o.insert("q".into(), json!(q));
        o.insert("check".into(), json!(check));
        if let Some(a) = a.filter(|a| !a.is_null()) {
            o.insert("a".into(), a);
        }
        if !system.is_empty() {
            o.insert("system".into(), json!(system));
        }
        out.push(Value::Object(o));
    }
    if !problems.is_empty() {
        problems.truncate(12);
        return Ok((None, problems));
    }
    let version = js::slice(&crate::hash::sha256_hex(crate::saving::compact(&Value::Array(out.clone())).as_bytes()), 8);
    let what = js::slice(js::trim(&js::string_or_empty(get(&j, "what")).replace(['\r', '\n'], " ")), 200);
    Ok((Some(json!({ "title": title, "what": what, "items": out, "version": version })), vec![]))
}

/// POST /api/lab/mypack/import: lab-mypacks.js importMyPack, `String(b.text || '')`. A pack whose text isn't JSON, or
/// with a pattern whose JavaScript reading this port can't be sure of, answers 501 before anything is written.
pub fn mypack_import(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let raw = js::string_or_empty(get(&body(c), "text"));
    let (pack, problems) = match clean_my_pack(&raw) {
        Ok(x) => x,
        Err(why) => return Reply::err(501, &format!("not ported yet: {why}")),
    };
    let Some(pack) = pack else { return Reply::ok(json!({ "ok": false, "problems": problems })) };
    let dir = lab_dir(&b.cfg()).join("my-packs");
    let id = pack_slug(pack["title"].as_str().unwrap_or(""));
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{id}.json")), crate::saving::spaced(&pack, 1))) {
        return io(e);
    }
    Reply::ok(json!({ "ok": true, "id": format!("my:{id}"), "count": pack["items"].as_array().map_or(0, Vec::len), "version": pack["version"] }))
}

/// POST /api/lab/mypack/delete: lab-mypacks.js deleteMyPack, by "my:<slug>" or the slug.
pub fn mypack_delete(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let id = js::string_or_empty(get(&body(c), "id"));
    let s = pack_slug(id.strip_prefix("my:").unwrap_or(&id));
    if s.is_empty() {
        return Reply::err(400, "Which pack?");
    }
    let f = lab_dir(&b.cfg()).join("my-packs").join(format!("{s}.json"));
    if !js::exists(&f) {
        return Reply::err(400, "That pack isn't here.");
    }
    let gone = if js::is_dir(&f) { std::fs::remove_dir(&f) } else { std::fs::remove_file(&f) };
    if let Err(e) = gone {
        return io(e);
    }
    Reply::ok(json!({ "deleted": format!("my:{s}") }))
}

// ---------------------------------------------------------------- a Challenges run's log (lab-challenge-jobs.js challengeLog)

/// POST /api/lab/challenge/log: the question-by-question log of a Challenges run, or saved as CSV or JSONL in the
/// Lab's results folder. The run is looked up in the run list as Node holds it (runs.json as read at start).
pub fn challenge_log(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let id = js::string_or_empty(get(&bd, "id"));
    let save = get(&bd, "save").and_then(Value::as_str).filter(|s| matches!(*s, "csv" | "jsonl")).unwrap_or("");
    let cfg = b.cfg();
    let runs = crate::lab_view::lab_runs(b);
    if let Some(bad) = runs.iter().find(|x| x.is_null()) {
        return Reply::err(400, &cannot_read(bad, "id"));
    }
    let Some(run) = runs.iter().find(|x| get(x, "id") == Some(&json!(id)) && get(x, "kind") == Some(&json!("challenge"))) else {
        return Reply::err(400, "That run isn't here any more.");
    };
    let file = lab_dir(&cfg).join("challenges").join("logs").join(format!("{}.jsonl", js::string(get(run, "id"))));
    let no_log = || Reply::err(400, "There's no log for that run. Runs from before 1.5.168 didn't keep one.");
    let Ok(bytes) = std::fs::read(&file) else { return no_log() };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let mut rows: Vec<Value> = vec![];
    for l in text.split('\n').filter(|l| !js::trim(l).is_empty()) {
        match serde_json::from_str::<Value>(l) {
            Ok(mut v) => {
                js::normalize(&mut v);
                rows.push(v);
            }
            Err(_) => return no_log(),
        }
    }
    if save.is_empty() {
        let settings = js::at(run, &["report", "settings"]).filter(|s| truthy(Some(s))).cloned().unwrap_or(json!(""));
        return Reply::ok(json!({ "rows": rows.iter().take(2000).cloned().collect::<Vec<_>>(), "total": rows.len(), "settings": settings }));
    }
    if let Some(bad) = rows.iter().find(|x| x.is_null()) {
        if save == "csv" {
            return Reply::err(400, &cannot_read(bad, "pack"));
        }
    }
    let dir = lab_dir(&cfg).join("results");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return io(e);
    }
    let out = dir.join(format!("{}-log-{}.{save}", slug_of(get(run, "name")), stamp(js::now_ms())));
    let text = if save == "jsonl" {
        rows.iter().map(crate::saving::compact).collect::<Vec<_>>().join("\n") + "\n"
    } else {
        static RISKY: OnceLock<Regex> = OnceLock::new();
        let risky = RISKY.get_or_init(|| Regex::new(r"^[=+\-@]").unwrap());
        let cell = |v: Option<&Value>| -> String {
            let t = match v {
                None | Some(Value::Null) => String::new(),
                x => js::string(x),
            }
            .replace("\r\n", " ")
            .replace('\n', " ");
            if t.contains(['"', ',']) || risky.is_match(&t) {
                let t = if risky.is_match(&t) { format!("'{t}") } else { t };
                format!("\"{}\"", t.replace('"', "\"\""))
            } else {
                t
            }
        };
        let ok_text = |v: Option<&Value>| match v {
            Some(Value::Bool(true)) => json!("pass"),
            Some(Value::Bool(false)) => json!("miss"),
            x => json!(js::string(x)),
        };
        let mut lines = vec!["Challenge,Run,Group,Question,Answer,Result".to_string()];
        for x in &rows {
            let group = get(x, "group").filter(|g| truthy(Some(g))).cloned().unwrap_or(json!(""));
            let ok = ok_text(get(x, "ok"));
            lines.push([cell(get(x, "pack")), cell(get(x, "run")), cell(Some(&group)), cell(get(x, "q")), cell(get(x, "answer")), cell(Some(&ok))].join(","));
        }
        lines.join("\n") + "\n"
    };
    if let Err(e) = std::fs::write(&out, text) {
        return io(e);
    }
    Reply::ok(json!({ "file": out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }))
}

// ---------------------------------------------------------------- the lesson viewer (lab-lesson-jobs.js setLessons, removeLessons)

/// `${x}` of a value in a template string.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(x) => js::string(Some(x)),
    }
}

/// lab-measure.js readJsonl: each line that parses to something truthy.
pub(crate) fn read_jsonl(f: &Path) -> Vec<Value> {
    let Ok(b) = std::fs::read(f) else { return vec![] };
    let text = String::from_utf8_lossy(&b).into_owned();
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| truthy(Some(v)))
        .map(|mut v| {
            js::normalize(&mut v);
            v
        })
        .collect()
}

/// lessonCard's clip: `s.slice(0, n)` without its last word, and " ..." after, when it is longer.
fn clip(v: Option<&Value>, n: usize) -> String {
    let s = js::string_or_empty(v);
    if js::len16(&s) <= n {
        return s;
    }
    let cut = js::slice(&s, n);
    // /\s+\S*$/: from the start of the last run of spaces to the end.
    let tail = cut.trim_end_matches(|ch| !js::is_js_space(ch));
    let out = if tail.is_empty() { cut.as_str() } else { tail.trim_end_matches(js::is_js_space) };
    format!("{out} ...")
}

/// lab-measure.js lessonCard: one lesson as the page shows it. Err for a lesson whose messages Node can't read.
pub(crate) fn lesson_card(l: &Value) -> Result<Value, String> {
    let empty = vec![];
    let msgs = match get(l, "messages").filter(|m| truthy(Some(m))) {
        None => &empty,
        Some(Value::Array(a)) => a,
        Some(_) => return Err("msgs.find is not a function".into()),
    };
    if let Some(bad) = msgs.iter().find(|m| m.is_null()) {
        return Err(cannot_read(bad, "role"));
    }
    let role = |m: &Value, r: &str| get(m, "role") == Some(&json!(r));
    let user = msgs.iter().find(|m| role(m, "user")).and_then(|m| get(m, "content")).filter(|c| truthy(Some(c))).cloned().unwrap_or(json!(""));
    let tool = msgs.iter().find(|m| role(m, "tool"));
    let last = msgs.iter().rev().find(|m| role(m, "assistant") && truthy(get(m, "content")));
    let mut tools = vec![];
    for m in msgs.iter().filter(|m| truthy(get(m, "tool_calls"))) {
        for c in m["tool_calls"].as_array().into_iter().flatten() {
            if let Some(n) = c.get("function").and_then(|f| get(f, "name")).filter(|n| truthy(Some(n))) {
                tools.push(n.clone());
            }
        }
    }
    Ok(json!({
        "key": js::string_or_empty(get(l, "idea")),
        "skill": js::or(get(l, "job"), &json!("")),
        "kind": js::or(get(l, "kind"), &json!("")),
        "think": truthy(get(l, "think")),
        "source": js::or(get(l, "source"), &Value::Null),
        "user": clip(Some(&user), 600),
        "read": tool.map(|t| clip(get(t, "content"), 700)).unwrap_or_default(),
        "answer": clip(last.and_then(|m| get(m, "content")), 1200),
        "thinking": clip(last.and_then(|m| get(m, "reasoning_content")), 300),
        "tools": tools,
    }))
}

/// `a + b` in JavaScript for the values a body can carry: text when either side is text (or a list or object), else a
/// sum of their numbers.
fn js_add(a: Option<&Value>, b: Option<&Value>) -> Value {
    let texty = |v: Option<&Value>| matches!(v, Some(Value::String(_) | Value::Array(_) | Value::Object(_)));
    if texty(a) || texty(b) {
        json!(format!("{}{}", tpl(a), tpl(b)))
    } else {
        js::num(js::number(a) + js::number(b))
    }
}

/// Array.prototype.slice's index from a value: a whole number, from the end when negative, inside 0..=len.
fn slice_index(v: Option<&Value>, len: usize, default: usize) -> usize {
    if v.is_none() {
        return default;
    }
    let n = js::number(v);
    let n = if n.is_nan() { 0.0 } else { n.trunc() };
    if n < 0.0 {
        (len as f64 + n).max(0.0) as usize
    } else {
        n.min(len as f64) as usize
    }
}

/// `a === b` for values read from JSON: lists and objects are never the same.
fn same(a: Option<&Value>, b: &Value) -> bool {
    match (a, b) {
        (_, Value::Array(_) | Value::Object(_)) => false,
        (Some(x), y) => x == y || (x.is_number() && y.is_number() && x.as_f64() == y.as_f64()),
        _ => false,
    }
}

pub(crate) fn find_set(cfg: &Value, id: &str) -> Option<Value> {
    let want = slug_of(Some(&json!(id)));
    crate::lab::lesson_sets(cfg).into_iter().find(|s| s["id"] == want.as_str())
}

/// Default sort: by the text of each value, in UTF-16 order.
fn js_sort(list: &mut [Value]) {
    list.sort_by(|a, b| js::string(Some(a)).encode_utf16().cmp(js::string(Some(b)).encode_utf16()));
}

/// POST /api/lab/set: lab-lesson-jobs.js setLessons, the viewer for one lesson set: a search, filters by skill, file
/// and kind, and a page of cards. Node behaviour kept: `from` is used as it came, so a page asked for with "2" runs to
/// card 250 ("2" + 50).
pub fn set_view(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let Some(set) = find_set(&b.cfg(), &js::string_or_empty(get(&bd, "id"))) else {
        return Reply::err(400, "That lesson set isn't here any more.");
    };
    let file = PathBuf::from(set["file"].as_str().unwrap_or(""));
    let all = read_jsonl(&file);
    let arg = |k: &str| get(&bd, k).cloned();
    let (q, skill, sfile, kind) = (arg("q"), arg("skill"), arg("file"), arg("kind"));
    let needle = js::string_or_empty(q.as_ref()).to_lowercase();
    let off = |v: &Option<Value>| !truthy(v.as_ref());
    let hit: Vec<&Value> = all
        .iter()
        .filter(|l| {
            (off(&skill) || same(get(l, "job"), skill.as_ref().unwrap()))
                && (off(&sfile) || same(get(l, "source").and_then(|s| get(s, "name")), sfile.as_ref().unwrap()))
                && (off(&kind) || same(get(l, "kind"), kind.as_ref().unwrap()))
                && (needle.is_empty() || crate::saving::compact(js::or(get(l, "messages").filter(|m| truthy(Some(m))), &json!([]))).to_lowercase().contains(&needle))
        })
        .collect();
    let mut files = unique(all.iter().filter_map(|l| get(l, "source").and_then(|s| get(s, "name"))).filter(|n| truthy(Some(n))).cloned().collect());
    js_sort(&mut files);
    let skills = unique(all.iter().filter_map(|l| get(l, "job")).filter(|n| truthy(Some(n))).cloned().collect());
    let kinds = unique(all.iter().filter_map(|l| get(l, "kind")).filter(|n| truthy(Some(n))).cloned().collect());
    let from = get(&bd, "from").cloned().unwrap_or(json!(0));
    let limit = get(&bd, "limit").cloned().unwrap_or(json!(50));
    let end = js_add(Some(&from), Some(&limit));
    let start = slice_index(Some(&from), hit.len(), 0);
    let stop = slice_index(Some(&end), hit.len(), hit.len());
    let mut cards = vec![];
    for l in hit.iter().take(stop).skip(start) {
        match lesson_card(l) {
            Ok(card) => cards.push(card),
            Err(e) => return Reply::err(400, &e),
        }
    }
    let sources = js::read_json_strict(&file.parent().map(|p| p.join("sources.json")).unwrap_or_default()).unwrap_or(Value::Null);
    Reply::ok(json!({ "id": set["id"], "name": set["name"], "total": all.len(), "found": hit.len(), "from": from, "files": files, "skills": skills, "kinds": kinds, "cards": cards, "sources": sources }))
}

/// POST /api/lab/set/remove: lab-lesson-jobs.js removeLessons, lessons by key or every lesson from one file, in a set
/// built from the owner's files; a file taken out is remembered in build.json so a later build skips it. Node
/// behaviour kept: keys are compared as text, so "undefined" takes out every lesson that has no key.
pub fn set_remove(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let Some(set) = find_set(&b.cfg(), &js::string_or_empty(get(&bd, "id"))).filter(|s| s["built"] == true) else {
        return Reply::err(400, "Only a set built from your files can be edited here.");
    };
    let keys = js::concat_list(get(&bd, "keys"));
    let drop: Vec<String> = keys.iter().map(|k| js::string(Some(k))).collect();
    let file_v = get(&bd, "file").cloned();
    let on_file = truthy(file_v.as_ref());
    let file = PathBuf::from(set["file"].as_str().unwrap_or(""));
    let all = read_jsonl(&file);
    let keep: Vec<&Value> = all.iter().filter(|l| !drop.contains(&tpl(get(l, "idea"))) && !(on_file && same(get(l, "source").and_then(|s| get(s, "name")), file_v.as_ref().unwrap()))).collect();
    let build = file.parent().map(|p| p.join("build.json")).unwrap_or_default();
    let mut rec = None;
    if on_file {
        if let Some(mut r) = js::read_json_strict(&build).filter(|r| !r.is_null()) {
            let fb = js::or(get(&r, "feedback"), &json!({})).clone();
            let Value::Object(mut fb) = fb else { return Reply::err(501, "not ported yet: a build.json whose feedback isn't an object") };
            let mut list = match fb.get("dropFiles").filter(|d| truthy(Some(d))) {
                None => vec![],
                Some(Value::Array(a)) => a.clone(),
                Some(_) => return Reply::err(501, "not ported yet: a build.json whose dropFiles isn't a list"),
            };
            list.push(file_v.clone().unwrap());
            fb.insert("dropFiles".into(), Value::Array(unique(list)));
            match &mut r {
                Value::Object(o) => {
                    o.insert("feedback".into(), Value::Object(fb));
                }
                _ => return Reply::err(501, "not ported yet: a build.json that isn't an object"),
            }
            rec = Some(r);
        }
    }
    let text = keep.iter().map(|l| crate::saving::compact(l)).collect::<Vec<_>>().join("\n") + if keep.is_empty() { "" } else { "\n" };
    let part = PathBuf::from(format!("{}.part", file.display()));
    if let Err(e) = std::fs::write(&part, text).and_then(|_| std::fs::rename(&part, &file)) {
        return io(e);
    }
    if let Some(r) = rec {
        if let Err(e) = write_json(&build, &r) {
            return io(e);
        }
    }
    Reply::ok(json!({ "removed": all.len() - keep.len(), "total": keep.len() }))
}

// ---------------------------------------------------------------- a ladder's files (lab-ladder-jobs.js deleteLadder)

/// lab-measure.js isInsideDir(f, root): f is strictly inside root, and its first part doesn't start with "..". None
/// when f is not a whole path (Node would resolve it against its own working folder).
fn inside_dir(f: &str, root: &Path, windows: bool) -> Option<bool> {
    if !js::is_abs(f) {
        return None;
    }
    // Compared part by part, so a folder joined with \ on Windows matches the same folder written with / (the
    // recorded Linux computer a test reads there); Windows compares without case, as path.relative does there.
    let low = |p: &Path| if windows { PathBuf::from(js::ps(p).to_lowercase()) } else { p.to_path_buf() };
    let (fp, rp) = (low(&js::resolve(Path::new(f))), low(&js::resolve(root)));
    let Ok(rest) = fp.strip_prefix(&rp) else { return Some(false) };
    let rest = js::ps(rest);
    Some(!rest.is_empty() && !rest.starts_with(".."))
}

/// POST /api/lab/ladder/delete: Delete all on a Playground ladder. The running files it made in its own folder go,
/// the results stay (ladder.json is marked deleted with no files). A ladder still running (lab_ladder.rs) is left.
pub fn ladder_delete(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let id = js::string_or_empty(get(&body(c), "id"));
    let slug = slug_of(Some(&json!(id)));
    let cfg = b.cfg();
    // A ladder job (or its questions) running on this one: its run names the ladder by slug, or by `from`.
    if let Some(j) = b.lab.job().filter(|j| j.kind.starts_with("ladder")) {
        let run = b.lab.runs(&cfg).into_iter().find(|r| get(r, "id") == Some(&json!(j.id))).unwrap_or(Value::Null);
        let named = if truthy(get(&run, "slug")) { get(&run, "slug") } else { get(&run, "from") };
        if slug_of(named) == slug {
            return Reply::err(400, "This ladder is still running. Stop it first.");
        }
    }
    let file = lab_dir(&cfg).join("playground").join(&slug).join("ladder.json");
    let Some(mut rec) = js::read_json_strict(&file).filter(|r| truthy(get(r, "brain"))) else {
        return Reply::err(400, "There's no ladder by that name.");
    };
    let root = lab_models_dir(&cfg).join("playground").join(&slug);
    let mut files: Vec<Value> = match get(&rec, "files").filter(|f| truthy(Some(f))) {
        None => vec![],
        Some(Value::Object(o)) => o.values().cloned().collect(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Reply::err(501, "not ported yet: a ladder whose files are not a list or an object"),
    };
    files.push(json!(js::ps(&root.join("imatrix.gguf"))));
    let windows = b.machine.platform == "win32";
    let mut freed = 0u64;
    for f in &files {
        let f = js::string_or_empty(Some(f));
        let Some(inside) = inside_dir(&f, &root, windows) else { return Reply::err(501, "not ported yet: a ladder file named without its whole path") };
        if !inside {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&f) else { continue };
        freed += meta.len();
        // fs.rmSync without recursive refuses a folder (after its size was counted).
        if !meta.is_dir() {
            let _ = std::fs::remove_file(&f);
        }
    }
    let _ = std::fs::remove_dir(&root);
    if let Value::Object(o) = &mut rec {
        o.insert("deleted".into(), json!(true));
        o.insert("files".into(), json!({}));
    }
    if let Err(e) = write_json(&file, &rec) {
        return io(e);
    }
    Reply::ok(json!({ "freedGB": js::num(js::round((freed as f64 / 1e9) * 10.0) / 10.0) }))
}

// ---------------------------------------------------------------- Use in Bob (lab.js use)

/// POST /api/lab/use: a finished Lab brain goes into Bob: an entry in lab/made.json, its files in settings, and the
/// run marked used (runs.json written again from the run list as Node holds it, a run left running marked failed).
pub fn use_run(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let id = js::string_or_empty(get(&body(c), "run"));
    let cfg = b.cfg();
    let mut runs = crate::lab_view::lab_runs(b);
    if let Some(bad) = runs.iter().find(|x| x.is_null()) {
        return Reply::err(400, &cannot_read(bad, "id"));
    }
    let Some(i) = runs.iter().position(|x| get(x, "id") == Some(&json!(id))) else {
        return Reply::err(400, "Only a brain that finished its Lab test can go into Bob.");
    };
    let r = runs[i].clone();
    if get(&r, "state") != Some(&json!("done")) || !truthy(js::at(&r, &["report", "made"])) {
        return Reply::err(400, "Only a brain that finished its Lab test can go into Bob.");
    }
    let brains = crate::lab::lab_brains(&cfg, &b.machine);
    let brain = brains.iter().find(|x| get(x, "id") == get(&r, "from")).cloned().unwrap_or(json!({}));
    let mid = format!("lab-{}", tpl(get(&r, "slug")));
    let made = lab_dir(&cfg).join("made.json");
    let mut list = match js::read_json_strict(&made) {
        None => vec![],
        Some(Value::Array(a)) => a,
        Some(_) => return Reply::err(501, "not ported yet: a made.json that isn't a list"),
    };
    if let Some(bad) = list.iter().find(|x| x.is_null()) {
        return Reply::err(400, &cannot_read(bad, "id"));
    }
    list.retain(|m| get(m, "id") != Some(&json!(mid)));
    let t = &r["report"];
    let kind = js::string(get(&r, "kind"));
    let from_name = tpl(get(&r, "fromName"));
    let extra = match kind.as_str() {
        "refusals" => {
            let kept = match js::at(t, &["refusals", "kept"]).filter(|k| truthy(Some(k))) {
                Some(k) => format!(" Kept-refusals check: declines {} of {}.", tpl(get(k, "declined")), tpl(get(k, "of"))),
                None => " The kept-refusals check was turned off.".into(),
            };
            let planned = if js::at(t, &["refusals", "teachBack"]) == Some(&json!("planned")) { " Teaching back the kept refusals is planned, not done yet." } else { "" };
            format!(" Made in the Lab with the refusal habit taken out.{kept}{planned}")
        }
        "mix" => format!(" A mix of {from_name}."),
        "experts" => " Experts from several models: expect rambling until it's fine-tuned.".into(),
        "stack" => " Stacked layers: expect rambling until it's taught back.".into(),
        "heal" => " Healed after its cut (scales and norms tuned toward the full model).".into(),
        _ => String::new(),
    };
    let from_part = match get(t, "from").filter(|f| truthy(Some(f))) {
        Some(f) => format!(" ({from_name}: {})", tpl(get(f, "score"))),
        None => String::new(),
    };
    let what = format!("Made in the Lab from {from_name}. Lab test: {} out of 100{from_part}, {} GB.{extra}", tpl(js::at(t, &["made", "score"])), tpl(get(t, "sizeGB")));
    let Some(rf) = get(&r, "files").filter(|f| !f.is_null()) else {
        let what = if get(&r, "files").is_some() { Value::Null } else { json!(false) };
        return Reply::err(400, &cannot_read(&what, "gguf"));
    };
    let name = format!("{} (made in the Lab)", tpl(get(&r, "name")));
    let mut e = Map::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            e.insert(k.into(), v);
        }
    };
    put("id", Some(json!(mid)));
    put("name", Some(json!(name)));
    put("fromName", r.get("fromName").cloned());
    put("family", brain.get("family").cloned());
    put("category", brain.get("category").cloned());
    put("jobs", brain.get("jobs").cloned());
    put("license", if truthy(get(&r, "license")) { r.get("license").cloned() } else { brain.get("license").cloned() });
    put("gguf", rf.get("gguf").cloned());
    put("mmproj", rf.get("mmproj").cloned());
    put("sizeGB", r.get("sizeGB").cloned());
    put("what", Some(json!(what)));
    put("at", Some(js::num(js::now_ms().floor())));
    if kind == "refusals" {
        put("refusalsOut", Some(json!(true)));
        put("naughty", Some(json!(get(&r, "naughty") != Some(&json!(false)))));
    }
    list.push(Value::Object(e));
    if let Err(e) = write_json(&made, &Value::Array(list)) {
        return io(e);
    }
    let files = if truthy(get(rf, "mmproj")) { json!({ "gguf": rf.get("gguf"), "mmproj": rf["mmproj"] }) } else { json!({ "gguf": rf.get("gguf") }) };
    let mut patch = json!({ "llamacpp": { "models": {} } });
    patch["llamacpp"]["models"][&mid] = files;
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&patch) {
        return Reply::err(400, &e.to_string());
    }
    // r.used = true on the run the Lab holds, then this.save().
    b.lab.edit(&cfg, |list| {
        if let Some(Value::Object(o)) = list.iter_mut().find(|x| get(x, "id") == Some(&json!(id))) {
            o.insert("used".into(), json!(true));
        }
    });
    runs = crate::lab_view::lab_runs(b);
    let kept: Vec<Value> = runs[runs.len().saturating_sub(50)..].to_vec();
    if let Err(e) = write_json(&lab_dir(&cfg).join("runs.json"), &Value::Array(kept)) {
        return io(e);
    }
    Reply::ok(json!({ "id": mid, "name": name }))
}

// ---------------------------------------------------------------- stopping (cut-over group "lab-jobs")

/// POST /api/lab/stop: lab.js stop. The Lab's job is Node's memory; Rust runs none yet, so nothing is stopped.
pub fn stop(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    Reply::ok(json!({ "stopped": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_clipped_at_a_word() {
        assert_eq!(clip(Some(&json!("one two three")), 9), "one two ...");
        assert_eq!(clip(Some(&json!("one two  ")), 8), "one two ...");
        assert_eq!(clip(Some(&json!("abcdefghij")), 4), "abcd ...");
        assert_eq!(clip(Some(&json!("short")), 9), "short");
    }

    #[test]
    fn js_adds_and_slices() {
        assert_eq!(js_add(Some(&json!("2")), Some(&json!(50))), json!("250"));
        assert_eq!(js_add(Some(&Value::Null), Some(&json!(50))), json!(50));
        assert_eq!(slice_index(Some(&json!(-1)), 5, 0), 4);
        assert_eq!(slice_index(Some(&json!("250")), 5, 0), 5);
    }

    #[test]
    fn inside_a_folder_as_node_reads_it() {
        let root = if cfg!(windows) { "C:\\l\\p" } else { "/l/p" };
        let f = |s: &str| if cfg!(windows) { format!("C:{}", s.replace('/', "\\")) } else { s.to_string() };
        let w = cfg!(windows);
        assert_eq!(inside_dir(&f("/l/p/a.gguf"), Path::new(root), w), Some(true));
        assert_eq!(inside_dir(&f("/l/p/..x"), Path::new(root), w), Some(false));
        assert_eq!(inside_dir(&f("/l/p"), Path::new(root), w), Some(false));
        assert_eq!(inside_dir(&f("/l/pq/a"), Path::new(root), w), Some(false));
        assert_eq!(inside_dir("a.gguf", Path::new(root), w), None);
    }

    #[test]
    fn a_recipe_is_cleaned_as_node_cleans_it() {
        let r = clean_recipe(&json!({ "name": " A\nB ", "lessons": { "kind": "set", "set": "My Set!", "chunks": "5" }, "smaller": { "cut": { "how": "cover", "cover": "0.9", "strong": ["a", "a", 3], "fold": true }, "files": ["Q4_K_M", "Q4_K_M", "nope"], "try": true } }));
        assert_eq!(r["name"], "A B");
        assert_eq!(r["lessons"], json!({ "kind": "set", "file": "", "set": "my-set", "chunks": 20 }));
        assert_eq!(r["smaller"]["cut"], json!({ "how": "cover", "keep": 0, "file": "", "fold": true, "cover": 0.9, "strong": ["a", "3"] }));
        assert_eq!(r["smaller"]["files"], json!(["Q4_K_M"]));
        assert_eq!((r["smaller"]["try"].clone(), r["smaller"]["tryStop"].clone()), (json!(true), json!(true)));
        let r = clean_recipe(&json!({ "smaller": { "cut": { "keep": 5000 } } }));
        assert_eq!(r["smaller"]["cut"], json!({ "how": "busiest", "keep": 1024, "file": "" }));
        assert_eq!(r["lessons"]["chunks"], 200);
    }

    #[test]
    fn stamps_and_slugs() {
        assert_eq!(stamp(1_764_740_621_000.0), "2025-12-03-05-43-41");
        assert_eq!(slug_of(Some(&json!("  "))), "lab-brain");
        assert_eq!(pack_slug("My Pack!"), "my-pack");
        assert_eq!(base64("iVBORw==").unwrap(), vec![0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn a_compare_table_has_a_difference_for_two() {
        let a = json!({ "brain": { "name": "A", "sizeGB": 10 }, "scores": { "x": 50 } });
        let b = json!({ "brain": { "name": "B", "sizeGB": 8 }, "scores": { "x": 55 } });
        let t = compare_table(&[a, b]);
        assert_eq!(t["rows"][0], json!({ "field": "scores.x", "label": "x (out of 100)", "values": [50, 55], "diff": 5, "diffText": "+5 (+10%)" }));
        assert_eq!(t["rows"][1]["diffText"], "-2 (-20%)");
        assert_eq!(compare_csv(&t), "Field,A,B,Difference\r\nx (out of 100),50,55,+5 (+10%)\r\nSize (GB),10,8,-2 (-20%)\r\n");
    }
}
