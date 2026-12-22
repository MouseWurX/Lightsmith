// The Lab's big page and the Playground pages that read brain files: GET /api/lab (lab.js view), /api/lab/senses
// (lab-senses-route.js), /api/lab/context, /turbo, /teach, /watch, /best and /plus (lab-pages.js and the pages it hands
// on to). Each reads the brains the Lab can work on with the Lab's own GGUF reader (lab_gguf.rs).
//
// Groups: "lab-pages" (/context, /turbo, /watch) read only files, as Node does on each call, so they can switch on now.
// "lab-live" (/api/lab, /senses, /teach, /best, /plus) also show what Node keeps in memory: the Lab's run list (read
// from runs.json at start, then kept and written by Node), the job running now, the job queue and Bring in a
// full-size brain. Rust shows the run list and the queue as the Lab holds them (read from their files on first use, a
// run or a queue entry left running marked as Node marks it at start), the job Rust runs, and no full-size download.
// These switch on with the cut-over.
//
// The fixed lists come from Bob's source through crates/brain/tools/rest-tables.mjs (data/rest-tables.json, labView).

use crate::config::Machine;
use crate::js::{self, get, truthy};
use crate::lab::{lab_brains, lab_dir, lab_models_dir, lab_on, lesson_sets, read_scores, score_row};
use crate::lab_gguf::{self, cut_sizes, fit_words, round1};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

pub(crate) fn lv() -> &'static Value {
    &crate::voice::tables()["labView"]
}

/// lab-jobs.js / lab-measure.js readJson: JSON.parse of the file (a byte-order mark makes it fail), or the default.
fn read_json(p: &Path, d: Value) -> Value {
    js::read_json_strict(p).unwrap_or(d)
}

/// Names in a folder, sorted (libuv sorts them), with whether each is a folder.
fn dir_entries(d: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(d)
        .map(|r| r.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// `x ?? null`.
fn or_null(v: Option<&Value>) -> Value {
    v.filter(|x| !x.is_null()).cloned().unwrap_or(Value::Null)
}

/// `x || d`.
fn or(v: Option<&Value>, d: Value) -> Value {
    v.filter(|x| truthy(Some(x))).cloned().unwrap_or(d)
}

/// Number(cfg.gpuVramGB) || Number(cfg.cardGB) || 0: the card's size, as set or as found at start.
fn card_gb(cfg: &Value) -> f64 {
    crate::painter::card_gb(cfg)
}

fn total_mem(m: &Machine) -> f64 {
    m.total_mem.unwrap_or(0) as f64
}

// ---------------------------------------------------------------- the Lab's tools (lab.js tools, engineView)

/// lab-measure.js exeName (by process.platform).
pub(crate) fn exe(m: &Machine, n: &str) -> String {
    if m.platform == "win32" {
        format!("{n}.exe")
    } else {
        n.to_string()
    }
}

/// One of the Lab's programs: where it is (or would be) and whether it's there.
pub(crate) struct Tool {
    pub path: PathBuf,
    pub found: bool,
}

/// lab.js tools(): each program in the Lab's engine folder first, then the others; Brain Engine's own server.
pub(crate) fn tool(cfg: &Value, m: &Machine, name: &str) -> Tool {
    let dirs = crate::place::lab_engine_dirs(cfg);
    let n = exe(m, name);
    for d in &dirs {
        let p = d.join(&n);
        if js::exists(&p) {
            return Tool { path: p, found: true };
        }
    }
    Tool { path: dirs[0].join(&n), found: false }
}

pub(crate) fn brain_engine(cfg: &Value, m: &Machine) -> Tool {
    let p = PathBuf::from(js::string_or_empty(get(cfg, "agentDir"))).join("brain-engine").join(exe(m, "llama-server"));
    let found = js::exists(&p);
    Tool { path: p, found }
}

/// engines.js engineNameOf: Brain Engine when the folder is Brain Engine's, else llama.cpp.
pub(crate) fn engine_name_of(cfg: &Value, dir: &Path) -> &'static str {
    let be = js::resolve(&PathBuf::from(js::string_or_empty(get(cfg, "agentDir"))).join("brain-engine"));
    if js::resolve(dir).starts_with(&be) {
        "Brain Engine"
    } else {
        "llama.cpp"
    }
}

/// lab.js engineView: the Lab's engine pick, and the engine and build its own server will run.
pub(crate) fn engine_view(cfg: &Value, m: &Machine) -> Value {
    let server = tool(cfg, m, "llama-server");
    let dir = server.path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut version = json!("");
    for f in ["bob-brainengine.json", "bob-llamacpp.json"] {
        if let Some(v) = js::read_json(&dir.join(f)) {
            version = or(get(&v, "version"), json!(""));
            if truthy(Some(&version)) {
                break;
            }
        }
    }
    let pick = get(cfg, "labEngine").filter(|p| lv()["labEngines"].as_array().is_some_and(|l| l.contains(p))).cloned().unwrap_or(json!(""));
    json!({ "pick": pick, "name": engine_name_of(cfg, &dir), "version": version, "found": server.found, "brainEngineHere": brain_engine(cfg, m).found })
}

// ---------------------------------------------------------------- the run list (lab.js runs, runView)

/// The Lab's runs as Node holds them right after a start: runs.json, a run left running marked failed.
pub fn lab_runs_file(cfg: &Value) -> Vec<Value> {
    let list = read_json(&lab_dir(cfg).join("runs.json"), json!([]));
    let mut runs = list.as_array().cloned().unwrap_or_default();
    for r in runs.iter_mut() {
        if r.get("state") == Some(&json!("running")) {
            r["state"] = json!("failed");
            r["error"] = json!("Bob closed while this was running.");
        }
    }
    runs
}

/// The Lab's runs as this brain holds them: read from runs.json once, then kept (and saved) as jobs run.
pub fn lab_runs(b: &Brain) -> Vec<Value> {
    b.lab.runs(&b.cfg())
}

/// runView: what the page shows of a run (fields that aren't there are left out, as JSON drops undefined).
pub fn run_view(r: &Value) -> Value {
    let mut o = Map::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            o.insert(k.into(), v);
        }
    };
    let f = |k: &str| r.get(k).cloned();
    put("id", f("id"));
    put("kind", Some(or(r.get("kind"), json!("make"))));
    put("name", f("name"));
    put("from", f("fromName"));
    put("naughty", f("naughty"));
    put("refusalsOut", f("refusalsOut"));
    put("state", f("state"));
    put("step", f("step"));
    put("stepLabel", f("stepLabel"));
    put("progress", f("progress"));
    put("steps", r.get("steps").filter(|s| !s.is_null()).map(|s| Value::Array(s.as_array().into_iter().flatten().map(|x| pick(x, &["id", "label", "state"])).collect())));
    put("error", f("error"));
    put("notes", Some(or(r.get("notes"), json!([]))));
    put("report", f("report"));
    put("at", f("at"));
    put("used", Some(json!(truthy(r.get("used")))));
    put("sizeGB", f("sizeGB"));
    Value::Object(o)
}

/// `({ a, b, c })` of an object: the fields that are there.
fn pick(x: &Value, keys: &[&str]) -> Value {
    let mut o = Map::new();
    for k in keys {
        if let Some(v) = x.get(*k) {
            o.insert((*k).into(), v.clone());
        }
    }
    Value::Object(o)
}

/// `lab.runs.filter((r) => r.kind === kind).slice(-5).reverse().map(runView)`.
fn last_runs(b: &Brain, kind: &str) -> Vec<Value> {
    let runs: Vec<Value> = lab_runs(b).into_iter().filter(|r| r.get("kind") == Some(&json!(kind))).collect();
    runs[runs.len().saturating_sub(5)..].iter().rev().map(run_view).collect()
}

// ---------------------------------------------------------------- a brain's facts (lab-measure.js inspect)

pub(crate) fn inspect(b: &Value) -> Result<Option<Map<String, Value>>, String> {
    let g = js::string_or_empty(get(b, "gguf"));
    let mm = get(b, "mmproj").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)));
    lab_gguf::inspect(&g, mm.as_deref())
}

/// `inspect(b)` in a try: the facts, or None when the file isn't there or can't be read.
fn facts_of(b: &Value) -> Option<Map<String, Value>> {
    inspect(b).ok().flatten()
}

fn fact(f: &Option<Map<String, Value>>, k: &str) -> Value {
    f.as_ref().and_then(|f| f.get(k)).cloned().unwrap_or(Value::Null)
}

/// `f?.k || 0`.
fn fact0(f: &Option<Map<String, Value>>, k: &str) -> Value {
    or(f.as_ref().and_then(|f| f.get(k)), json!(0))
}

// ---------------------------------------------------------------- GET /api/lab (lab.js view)

/// labRoom: whether the computer has the memory the Lab needs.
pub(crate) fn room(m: &Machine) -> Value {
    let gb = total_mem(m) / GIB;
    let min = js::number(lv().get("minRamGB"));
    if gb < min {
        json!({ "ok": false, "why": format!("This replicant matrix has {} GB of memory, and the Lab needs at least {} GB. Start Lab jobs from another Bob on your Bob-Net instead.", js::num_text(js::round(gb)), js::num_text(min)) })
    } else {
        json!({ "ok": true, "why": "" })
    }
}

/// hardwareLine: the card and the memory, for the foot of a saved result.
pub(crate) fn hardware_line(cfg: &Value, m: &Machine) -> String {
    let card = card_gb(cfg);
    let c = if card != 0.0 { format!("{} GB graphics card, ", js::num_text(card)) } else { String::new() };
    format!("{c}{} GB RAM", js::num_text(js::round(total_mem(m) / GIB)))
}

/// One brain as the Lab page shows it: its facts, the expert cuts it offers and what fits where.
fn brain_card(b: &Value, card: f64) -> Value {
    match inspect(b) {
        Err(e) => {
            let mut o = b.as_object().cloned().unwrap_or_default();
            o.shift_remove("gguf");
            o.shift_remove("mmproj");
            o.insert("error".into(), json!(e));
            Value::Object(o)
        }
        Ok(f) => {
            let facts = f.as_ref().map(|f| {
                json!({
                    "arch": f["arch"], "experts": f["experts"], "used": f["used"], "groups": f["groups"], "layers": f["layers"],
                    "engineLayers": or(f.get("engineLayers"), f["layers"].clone()), "fileType": f["fileType"], "fullSize": f["fullSize"],
                    "sizeGB": f["sizeGB"], "sight": f["sight"], "hearing": f["hearing"], "readerGB": f["readerGB"],
                })
            });
            let cuts: Vec<Value> = f
                .as_ref()
                .map(|f| {
                    cut_sizes(f)
                        .into_iter()
                        .map(|mut c| {
                            let gb = js::number(c.get("gb"));
                            c["fit"] = json!(fit_words(gb, card));
                            c
                        })
                        .collect()
                })
                .unwrap_or_default();
            let fit = f.as_ref().map(|f| fit_words(js::number(f.get("sizeGB")), card)).unwrap_or_default();
            let mut o = Map::new();
            for k in ["id", "name", "family", "community", "naughty", "madeInLab", "license"] {
                o.insert(k.into(), b.get(k).cloned().unwrap_or(Value::Null));
            }
            o.insert("facts".into(), facts.unwrap_or(Value::Null));
            o.insert("cuts".into(), json!(cuts));
            o.insert("fit".into(), json!(fit));
            Value::Object(o)
        }
    }
}

/// lab-mypacks.js readMyPacks: the person's own packs, without their questions.
fn my_packs(cfg: &Value) -> Vec<Value> {
    let dir = lab_dir(cfg).join("my-packs");
    let mut out = vec![];
    for (f, _) in dir_entries(&dir) {
        if !f.ends_with(".json") {
            continue;
        }
        let Some(p) = js::read_json_strict(&dir.join(&f)) else { continue };
        if p.is_null() {
            continue;
        }
        // p.items.length: an array's or a text's length; anything else has none (count left out, minutes NaN).
        let len = match p.get("items") {
            None | Some(Value::Null) => continue,
            Some(Value::Array(a)) => Some(a.len() as f64),
            Some(Value::String(s)) => Some(js::len16(s) as f64),
            Some(_) => None,
        };
        let mut o = Map::new();
        o.insert("id".into(), json!(format!("my:{}", f.strip_suffix(".json").unwrap_or(&f))));
        if let Some(t) = p.get("title") {
            o.insert("title".into(), t.clone());
        }
        o.insert("what".into(), or(p.get("what"), json!("")));
        if let Some(n) = len {
            o.insert("count".into(), js::num(n));
        }
        if let Some(v) = p.get("version") {
            o.insert("version".into(), v.clone());
        }
        o.insert("minutes".into(), len.map(|n| js::num(js::round(n / 12.0).max(1.0))).unwrap_or(Value::Null));
        o.insert("mine".into(), json!(true));
        o.insert("ranked".into(), json!(false));
        out.push(Value::Object(o));
    }
    out
}

/// scoreboard: one row per brain with Challenges scores, by name.
pub(crate) fn scoreboard(cfg: &Value) -> Vec<Value> {
    let mut rows: Vec<Value> = read_scores(cfg).iter().map(score_row).collect();
    rows.sort_by(|a, b| crate::settings::locale_cmp(&js::string(a.get("name")), &js::string(b.get("name"))));
    rows
}

/// lab-playground.js ladderTable: each size made, its score drop and how much worse it reads than the biggest.
pub(crate) fn ladder_table(rungs: &[Value]) -> Vec<Value> {
    let base = rungs.iter().find(|r| truthy(r.get("ppl"))).and_then(|r| r.get("ppl")).cloned().filter(|v| truthy(Some(v)));
    let top = rungs.iter().find(|r| !r.get("score").is_none_or(Value::is_null)).map(|r| or_null(r.get("score"))).unwrap_or(Value::Null);
    let ladder = lv()["ladder"].as_array().cloned().unwrap_or_default();
    let verdicts = lv()["verdicts"].as_array().cloned().unwrap_or_default();
    rungs
        .iter()
        .map(|r| {
            let rel = match &base {
                Some(b) if truthy(r.get("ppl")) => Some(js::round(js::number(r.get("ppl")) / js::number(Some(b)) * 100.0) / 100.0),
                _ => None,
            };
            let verdict = rel.map(|rel| {
                verdicts
                    .iter()
                    .find(|v| v[0].is_null() || rel - 1.0 <= js::number(Some(&v[0])))
                    .map(|v| js::string(Some(&v[1])))
                    .unwrap_or_default()
            });
            let score = r.get("score").filter(|s| !s.is_null());
            let drop = if !top.is_null() && score.is_some() { js::num(js::number(score) - js::number(Some(&top))) } else { Value::Null };
            let label = ladder.iter().find(|x| x.get("type") == r.get("type")).and_then(|x| x.get("label")).filter(|l| truthy(Some(l))).cloned().or_else(|| r.get("type").cloned());
            let mut o = Map::new();
            if let Some(t) = r.get("type") {
                o.insert("type".into(), t.clone());
            }
            if let Some(l) = label {
                o.insert("label".into(), l);
            }
            o.insert("sizeGB".into(), or_null(r.get("sizeGB")));
            o.insert("score".into(), or_null(r.get("score")));
            o.insert("tps".into(), or_null(r.get("tps")));
            o.insert("ppl".into(), or_null(r.get("ppl")));
            // KLD and same top word, only on ladders that measured them against the full-size model's odds.
            for k in ["kld", "sameTop"] {
                if let Some(v) = r.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
            o.insert("rel".into(), rel.map(js::num).unwrap_or(Value::Null));
            o.insert("verdict".into(), json!(verdict.unwrap_or_default()));
            o.insert("scoreDrop".into(), drop);
            Value::Object(o)
        })
        .collect()
}

/// `${x}` of a value that may be missing.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(x) => js::string(Some(x)),
    }
}

/// ladderSaw: the line under the table.
pub(crate) fn ladder_saw(rows: &[Value]) -> String {
    let rel = |r: &Value| r.get("rel").and_then(Value::as_f64);
    let ok: Vec<&Value> = rows.iter().filter(|r| rel(r).is_some_and(|x| x - 1.0 <= 0.08)).collect();
    let slip = rows.iter().find(|r| rel(r).is_some_and(|x| x - 1.0 > 0.08));
    let Some(small) = ok.last() else { return String::new() };
    let big = rows.first();
    let bs = big.and_then(|b| b.get("sizeGB")).filter(|v| truthy(Some(v)));
    let saved = match (bs, small.get("sizeGB").filter(|v| truthy(Some(v)))) {
        (Some(b), Some(s)) => js::round((1.0 - js::number(Some(s)) / js::number(Some(b))) * 100.0),
        _ => 0.0,
    };
    let more = if saved > 0.0 { format!(", and it's {}% smaller", js::num_text(saved)) } else { String::new() };
    let end = match slip {
        Some(s) => format!(" From {} down it starts to slip: ask them all the same question below and read where.", tpl(s.get("label"))),
        None => " Even the smallest size held up on this brain.".into(),
    };
    format!("{} is the smallest size here that's still close to {}{more}.{end}", tpl(small.get("label")), tpl(big.and_then(|b| b.get("label"))))
}

/// lab.ladders(): the Playground's size ladders, from <lab>/playground/<slug>/ladder.json.
fn ladders(cfg: &Value) -> Vec<Value> {
    let dir = lab_dir(cfg).join("playground");
    let mut out = vec![];
    for (n, is_dir) in dir_entries(&dir) {
        if !is_dir {
            continue;
        }
        let Some(Value::Object(j)) = js::read_json_strict(&dir.join(&n).join("ladder.json")) else { continue };
        let mut l = Map::new();
        l.insert("id".into(), json!(n));
        l.extend(j);
        let l = Value::Object(l);
        if !truthy(l.get("brain")) {
            continue;
        }
        let rungs = l.get("rungs").filter(|v| truthy(Some(v))).and_then(Value::as_array).cloned().unwrap_or_default();
        let mut rows = ladder_table(&rungs);
        // The quality bar, on ladders Lightsmith measured against the full-size file (Bob's ladders read as before).
        let base = l.get("basePpl").and_then(Value::as_f64);
        if base.is_some() {
            crate::lab_quality::bar_rows(&mut rows, base);
        }
        let mut o = Map::new();
        o.insert("id".into(), l["id"].clone());
        o.insert("brain".into(), l["brain"].clone());
        for k in ["when", "state"] {
            if let Some(v) = l.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
        o.insert("deleted".into(), json!(truthy(l.get("deleted"))));
        if let Some(v) = l.get("diskGB") {
            o.insert("diskGB".into(), v.clone());
        }
        o.insert("saw".into(), json!(ladder_saw(&rows)));
        o.insert("rows".into(), json!(rows));
        o.insert("asked".into(), or(l.get("asked"), Value::Null));
        o.insert("notes".into(), or(l.get("notes"), json!([])));
        if base.is_some() {
            o.insert("bar".into(), json!({ "pass": crate::lab_quality::BAR.pass, "check": crate::lab_quality::BAR.check }));
        }
        for k in ["kldVs", "basePpl"] {
            if let Some(v) = l.get(k).filter(|v| !v.is_null()) {
                o.insert(k.into(), v.clone());
            }
        }
        // Node's key order: id, brain, when, state, deleted, diskGB, rows, saw, asked, notes; then what Lightsmith adds.
        let order = ["id", "brain", "when", "state", "deleted", "diskGB", "rows", "saw", "asked", "notes", "kldVs", "basePpl", "bar"];
        let mut ordered = Map::new();
        for k in order {
            if let Some(v) = o.shift_remove(k) {
                ordered.insert(k.into(), v);
            }
        }
        out.push(Value::Object(ordered));
    }
    out
}

/// lab-watch.js listRecordings: a brain's fNRI scans, newest first.
fn recordings(cfg: &Value, b: &Value) -> Vec<Value> {
    let key = js::string_or_empty(get(b, "id"));
    let key = if key.is_empty() { js::string_or_empty(get(b, "name")) } else { key };
    let dir = lab_dir(cfg).join("watch").join(crate::place::slug_of(&key));
    let format = lv()["watchFormat"].clone();
    let mut out = vec![];
    for (f, _) in dir_entries(&dir) {
        if !f.ends_with(".json") || f.starts_with("targets-") {
            continue;
        }
        let Some(j) = js::read_json_strict(&dir.join(&f)) else { continue };
        if j.get("format") != Some(&format) {
            continue;
        }
        let skills: Vec<Value> = or(j.get("skills"), json!([])).as_array().into_iter().flatten().map(|s| s.get("label").cloned().unwrap_or(Value::Null)).collect();
        let at = js::number(j.get("at"));
        out.push(json!({
            "id": f.strip_suffix(".json").unwrap_or(&f), "name": or(j.get("name"), json!("")), "when": or(j.get("when"), json!("")),
            "at": js::num(if at.is_nan() { 0.0 } else { at }), "skills": skills,
        }));
    }
    // (a, b) => b.at - a.at, stable.
    out.sort_by(|a, b| js::number(b.get("at")).partial_cmp(&js::number(a.get("at"))).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// lab.listScans (server.js): every brain's fNRI scans, newest first.
fn scans(cfg: &Value, brains: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for b in brains {
        for x in recordings(cfg, b) {
            let n = x["skills"].as_array().map_or(0, Vec::len);
            out.push(json!({ "brain": b["name"], "brainId": b["id"], "id": x["id"], "name": x["name"], "when": x["when"], "at": x["at"], "skills": n }));
        }
    }
    out.sort_by(|a, b| js::number(b.get("at")).partial_cmp(&js::number(a.get("at"))).unwrap_or(std::cmp::Ordering::Equal));
    out
}


/// GET /api/lab: the whole Lab page.
pub fn get_lab(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let m = &b.machine;
    let card = card_gb(&cfg);
    let all = lab_brains(&cfg, m);
    let brains: Vec<Value> = all.iter().map(|x| brain_card(x, card)).collect();
    let runs = lab_runs(b);
    let runs_view: Vec<Value> = runs[runs.len().saturating_sub(20)..].iter().rev().map(run_view).collect();
    let made: Vec<Value> = crate::catalog::made_brains(&cfg)
        .iter()
        .map(|x| defined(&[("id", x.get("id").cloned()), ("name", x.get("name").cloned()), ("sizeGB", x.get("sizeGB").cloned()), ("from", x.get("fromName").cloned())]))
        .collect();
    let sets: Vec<Value> = lesson_sets(&cfg)
        .into_iter()
        .map(|mut s| {
            s.as_object_mut().map(|o| o.shift_remove("file"));
            s
        })
        .collect();
    let be = brain_engine(&cfg, m).found;
    let t = lv();
    let recheck = read_json(&PathBuf::from(js::string_or_empty(get(&cfg, "dataDir"))).join("lab").join("recheck.json"), json!({}));
    let mut out = json!({
        "on": lab_on(&cfg), "mode": if cfg.get("labPro") == Some(&json!(true)) { "pro" } else { "simple" },
        "lessons": cfg.get("labLessons") == Some(&json!(true)), "engine": engine_view(&cfg, m), "room": room(m), "cardGB": js::num(card),
        "sharedMemory": m.os() == "mac", "brains": brains, "runs": runs_view,
        "recipes": read_json(&lab_dir(&cfg).join("recipes.json"), json!([])), "made": made, "busy": b.lab.busy(),
        "gaming": cfg.get("session") == Some(&json!("light")), "types": t["runningTypes"], "lessonSkills": t["lessonSkills"],
        "lessonSets": sets, "secondsPerLesson": t["secondsPerLesson"], "lessonKinds": t["lessonKinds"], "sampleCount": t["sampleCount"],
    });
    let rest = json!({
        "buildMax": t["buildMax"], "officeOk": crate::setup::find_office(&cfg, m).is_some(), "brainEngine": be, "packs": t["packs"],
        "myPacks": my_packs(&cfg), "heldOut": crate::lab_quality::held_out_view(&lab_dir(&cfg)), "pro": t["pro"], "scores": scoreboard(&cfg), "classes": t["classes"], "ladders": ladders(&cfg),
        "playMaxGB": t["playMaxGB"], "ladderSteps": t["ladder"].as_array().into_iter().flatten().map(|x| pick(x, &["type", "label"])).collect::<Vec<_>>(),
        "hardware": hardware_line(&cfg, m), "version": crate::catalog::version_label(), "mixWays": crate::lab_merge::mix_ways(),
        "layerChoices": t["layerChoices"], "kept": t["kept"], "homeMaxGB": t["playMaxGB"],
        "cvector": tool(&cfg, m, "llama-cvector-generator").found, "benchHere": crate::lab_pages::find_tool(&cfg, m, "bench").0,
        "full": null, "fullDir": js::ps(&lab_models_dir(&cfg).join("full-size")), "peekLive": be,
        "plainPrompts": t["plainPrompts"], "reluctantPrompts": t["reluctantPrompts"], "queue": b.lab.with_queue(&cfg, |q| q.view()),
        "recheck": { "on": cfg.get("labRecheck") == Some(&json!(true)), "last": or(recheck.get("last"), Value::Null) },
        "scans": scans(&cfg, &all),
    });
    if let (Some(o), Value::Object(r)) = (out.as_object_mut(), rest) {
        o.extend(r);
    }
    Reply::ok(out)
}

// ---------------------------------------------------------------- the Playground pages

/// GET /api/lab/watch (lab-watch.js watchView with no brain picked).
pub fn get_watch(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let t = lv();
    let brains: Vec<Value> = lab_brains(&cfg, &b.machine)
        .iter()
        .filter_map(|x| {
            let f = facts_of(x);
            if !truthy(f.as_ref().and_then(|f| f.get("layers"))) {
                return None;
            }
            Some(json!({ "id": x["id"], "name": x["name"], "experts": fact0(&f, "experts"), "layers": fact(&f, "layers"), "engineLayers": or(f.as_ref().and_then(|f| f.get("engineLayers")), fact(&f, "layers")) }))
        })
        .collect();
    Reply::ok(json!({
        "brains": brains, "skills": t["watchSkills"], "maxSkills": t["maxSkills"], "perChoices": t["perChoices"], "per": t["perDefault"],
        "ownMax": t["ownMax"], "words": t["watchWords"], "wordsThink": t["watchWordsThink"], "brain": "", "recordings": [], "live": null,
    }))
}

/// The past results a page keeps, one file per brain: every file's records, newest first, at most 12.
fn page_runs(dir: &Path) -> Vec<Value> {
    let mut all: Vec<Value> = vec![];
    for (f, _) in dir_entries(dir) {
        if !f.ends_with(".json") {
            continue;
        }
        match read_json(&dir.join(&f), json!([])) {
            Value::Array(a) => all.extend(a),
            other => all.push(other),
        }
    }
    let at = |v: &Value| {
        let n = if truthy(v.get("at")) { js::number(v.get("at")) } else { 0.0 };
        if n.is_nan() {
            0.0
        } else {
            n
        }
    };
    all.sort_by(|a, b| at(b).partial_cmp(&at(a)).unwrap_or(std::cmp::Ordering::Equal));
    all.truncate(12);
    all
}

/// Each brain file's size, its header (gguf.js) and the Lab's facts, as the context and speed pages read them.
struct Sized {
    b: Value,
    info: Option<crate::engine::gguf::Info>,
    facts: Option<Map<String, Value>>,
    bytes: u64,
}

fn sized(cfg: &Value, m: &Machine) -> Vec<Sized> {
    lab_brains(cfg, m)
        .into_iter()
        .map(|b| {
            let g = PathBuf::from(js::string_or_empty(get(&b, "gguf")));
            let info = crate::engine::gguf::info(&g);
            let facts = facts_of(&b);
            let bytes = std::fs::metadata(&g).map(|x| x.len()).unwrap_or(0);
            Sized { b, info, facts, bytes }
        })
        .collect()
}

/// `f?.sizeGB || Math.round((bytes / GiB) * 10) / 10`.
fn size_gb(s: &Sized) -> Value {
    or(s.facts.as_ref().and_then(|f| f.get("sizeGB")), js::num(round1(s.bytes as f64 / GIB)))
}

/// GET /api/lab/context (lab-context.js contextView).
pub fn get_context(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(context_view(b))
}

/// lab-context.js contextView.
pub(crate) fn context_view(b: &Brain) -> Value {
    let cfg = b.cfg();
    let t = lv();
    let brains: Vec<Value> = sized(&cfg, &b.machine)
        .iter()
        .filter(|s| s.bytes > 0)
        .map(|s| {
            let shape = s.info.as_ref().and_then(|i| i.shape.clone());
            let plan = s.info.as_ref().and_then(crate::engine::extras::stretch_plan);
            json!({
                "id": s.b["id"], "name": s.b["name"], "max": s.info.as_ref().and_then(|i| i.ctx_train).filter(|c| *c > 0),
                "perToken": shape.as_ref().map_or(0, |x| x.per_token), "memLayers": shape.as_ref().map_or(0, |x| x.mem_layers),
                "layers": shape.as_ref().map_or(0, |x| x.layers), "fileBytes": s.bytes, "sizeGB": size_gb(s),
                "bobStretch": plan.is_some(), "stretchMost": plan.map(|(_, most)| most),
            })
        })
        .collect();
    json!({
        "brains": brains, "cardBytes": js::num(card_gb(&cfg) * GIB), "ramBytes": js::num(total_mem(&b.machine)), "squeeze": t["squeeze"],
        "lengths": t["lengths"], "stretch": t["stretch"], "runs": page_runs(&lab_dir(&cfg).join("context")), "forgetWindow": t["forgetWindow"],
    })
}

/// lab-turbo.js draftsFor: the brains that can guess for `main`, best first.
fn drafts_for(main: &Value, brains: &[Value], card_bytes: f64) -> Vec<Value> {
    let fam = |b: &Value| js::string_or_empty(get(b, "family")).to_lowercase();
    let n = |b: &Value, k: &str| js::number(b.get(k));
    let ctx = js::number(lv().get("turboCtx"));
    let work = js::number(lv().get("work"));
    let kv = |b: &Value| {
        let p = n(b, "perToken");
        (if p.is_nan() || p == 0.0 { 0.0 } else { p }) * ctx * (34.0 / 32.0)
    };
    let mut out: Vec<Value> = brains
        .iter()
        .filter(|d| d.get("id") != main.get("id") && !fam(d).is_empty() && fam(d) == fam(main) && n(d, "fileBytes") > 0.0 && n(d, "fileBytes") * 3.0 <= n(main, "fileBytes"))
        .map(|d| {
            let need = n(main, "fileBytes") + n(d, "fileBytes") + kv(main) + kv(d) + work;
            json!({ "id": d["id"], "name": d["name"], "sizeGB": d["sizeGB"], "fits": card_bytes != 0.0 && need <= card_bytes, "needGB": js::num(round1(need / GIB)) })
        })
        .collect();
    out.sort_by(|a, b| {
        let f = |x: &Value| f64::from(u8::from(x["fits"] == true));
        (f(b) - f(a)).partial_cmp(&0.0).unwrap().then((js::number(a.get("sizeGB")) - js::number(b.get("sizeGB"))).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal))
    });
    out
}

/// GET /api/lab/turbo (lab-turbo.js turboView).
pub fn get_turbo(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(turbo_view(b))
}

/// lab-turbo.js turboView.
pub(crate) fn turbo_view(b: &Brain) -> Value {
    let cfg = b.cfg();
    let t = lv();
    let list: Vec<Value> = sized(&cfg, &b.machine)
        .iter()
        .filter(|s| s.bytes > 0)
        .map(|s| {
            json!({
                "id": s.b["id"], "name": s.b["name"], "family": or(s.b.get("family"), json!("")), "mtp": s.info.as_ref().is_some_and(|i| i.mtp > 0),
                "perToken": s.info.as_ref().and_then(|i| i.shape.as_ref()).map_or(0, |x| x.per_token), "fileBytes": s.bytes, "sizeGB": size_gb(s),
            })
        })
        .collect();
    let card_bytes = card_gb(&cfg) * GIB;
    let brains: Vec<Value> = list
        .iter()
        .map(|x| {
            let mut o = x.clone();
            o["drafts"] = json!(drafts_for(x, &list, card_bytes));
            o["saved"] = or(js::at(&cfg, &["llamacpp", "turbo", &js::string(x.get("id"))]), Value::Null);
            o
        })
        .collect();
    json!({
        "brains": brains, "cardBytes": js::num(card_bytes), "ramBytes": js::num(total_mem(&b.machine)), "guess": t["guess"], "prompts": t["turboPrompts"],
        "runs": page_runs(&lab_dir(&cfg).join("turbo")), "engine": if brain_engine(&cfg, &b.machine).found { "Brain Engine" } else { "llama.cpp" },
    })
}

/// lab-mistakes.js readMyTests: how many of the person's own test asks there are (no repeats, none too long).
fn my_tests(cfg: &Value) -> usize {
    let Ok(raw) = std::fs::read(PathBuf::from(js::string_or_empty(get(cfg, "dataDir"))).join("my-tests.jsonl")) else { return 0 };
    let text = String::from_utf8_lossy(&raw);
    let mut seen: Vec<String> = vec![];
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if js::trim(line).is_empty() {
            continue;
        }
        let Ok(o) = serde_json::from_str::<Value>(line) else { continue };
        let t = js::trim(&js::string_or_empty(get(&o, "text"))).to_string();
        let low = t.to_lowercase();
        if t.is_empty() || js::len16(&t) > 800 || seen.contains(&low) {
            continue;
        }
        seen.push(low);
    }
    seen.len()
}

/// lab-teach.js trainerState: the teaching kit's state (installed, its size, licences, whether this computer can).
fn trainer_state(cfg: &Value, m: &Machine) -> Value {
    let dir = PathBuf::from(js::string_or_empty(get(cfg, "agentDir"))).join("trainer");
    let rec = read_json(&dir.join("trainer.json"), Value::Null);
    let os = m.os();
    let py = match get(&rec, "python").filter(|p| truthy(Some(p))) {
        Some(p) => dir.join(js::string(Some(p))),
        None if os == "win" => dir.join("python-signed").join("python.exe"),
        None => dir.join("venv").join("bin").join("python"),
    };
    let ok = truthy(get(&rec, "ok")) && js::exists(&py) && js::exists(&dir.join("llama.cpp").join("convert_hf_to_gguf.py"));
    let tr = &lv()["trainer"];
    json!({
        "ok": ok, "version": or(get(&rec, "version"), json!("")), "sizeGB": if os == "mac" { tr["sizeGB"]["mac"].clone() } else { tr["sizeGB"]["cuda"].clone() },
        "licences": tr["licences"], "supported": !(os == "linux" && m.arch == "arm64"),
    })
}

/// GET /api/lab/teach (lab-teach.js teachView).
pub fn get_teach(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let m = &b.machine;
    let t = lv();
    let tr = trainer_state(&cfg, m);
    let names: Vec<Value> = lab_brains(&cfg, m).iter().map(|x| json!({ "id": x["id"], "name": x["name"] })).collect();
    let fit: Vec<Value> = t["fitRows"].as_array().into_iter().flatten().map(|r| json!({ "gb": r[0], "dense": r[1], "moe": r[2] })).collect();
    Reply::ok(json!({
        "mistakes": my_tests(&cfg), "teachers": names,
        "trainer": { "ok": tr["ok"], "sizeGB": tr["sizeGB"], "version": tr["version"], "licences": tr["licences"], "supported": tr["supported"], "uv": t["trainer"]["uv"], "python": t["trainer"]["python"], "llamacpp": t["trainer"]["llamacpp"] },
        "fit": fit, "squeezeTypes": t["squeezeTypes"], "perplexity": tool(&cfg, m, "llama-perplexity").found, "brains": names, "sets": sets_short(&cfg),
        "runs": last_runs(b, "teach"), "os": m.os(), "ram": js::num(js::round(total_mem(m) / GIB)),
    }))
}

fn sets_short(cfg: &Value) -> Vec<Value> {
    lesson_sets(cfg).iter().map(|s| json!({ "id": s["id"], "name": s["name"], "count": s["count"] })).collect()
}

/// GET /api/lab/best (lab-best.js bestView).
pub fn get_best(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let m = &b.machine;
    let t = lv();
    let tr = trainer_state(&cfg, m);
    let brains: Vec<Value> = lab_brains(&cfg, m)
        .iter()
        .map(|x| {
            let f = facts_of(x);
            json!({ "id": x["id"], "name": x["name"], "family": or(x.get("family"), json!("")), "paramsB": fact0(&f, "paramsB"), "sizeGB": fact0(&f, "sizeGB"), "experts": fact0(&f, "experts"), "layers": fact0(&f, "layers") })
        })
        .collect();
    Reply::ok(json!({
        "trainer": { "ok": tr["ok"], "supported": tr["supported"], "sizeGB": tr["sizeGB"], "uv": t["trainer"]["uv"] }, "brains": brains, "sets": sets_short(&cfg),
        "answers": t["answers"], "answersDefault": t["answersDefault"], "limits": t["limits"], "limitDefault": t["limitDefault"], "good": t["good"], "gap": t["gap"],
        "runs": last_runs(b, "best"),
    }))
}

// ---------------------------------------------------------------- GET /api/lab/plus (lab-plus.js plusView)

/// lab-plus-core.js tasteRanking: a rating per brain from the person's picks (Elo, k 24), best first.
fn taste_ranking(pairs: &[Value]) -> Vec<Value> {
    let k = 24.0;
    let mut names: Vec<String> = vec![];
    let mut rate: Vec<f64> = vec![];
    let mut st: Vec<(String, [u64; 3])> = vec![];
    let name = |p: &Value, s: &str| js::at(p, &[s, "name"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)));
    let mut picked: Vec<&Value> = pairs
        .iter()
        .filter(|p| {
            truthy(Some(p)) && ["a", "b", "tie"].iter().any(|x| p.get("pick") == Some(&json!(x))) && name(p, "a").is_some() && name(p, "b").is_some() && js::at(p, &["a", "name"]) != js::at(p, &["b", "name"])
        })
        .collect();
    let when = |p: &Value| if truthy(p.get("pickedAt")) { js::number(p.get("pickedAt")) } else { 0.0 };
    picked.sort_by(|x, y| when(x).partial_cmp(&when(y)).unwrap_or(std::cmp::Ordering::Equal));
    let idx = |names: &mut Vec<String>, rate: &mut Vec<f64>, n: &str| match names.iter().position(|x| x == n) {
        Some(i) => i,
        None => {
            names.push(n.into());
            rate.push(1000.0);
            names.len() - 1
        }
    };
    let stat = |st: &mut Vec<(String, [u64; 3])>, n: &str| match st.iter().position(|x| x.0 == n) {
        Some(i) => i,
        None => {
            st.push((n.into(), [0, 0, 0]));
            st.len() - 1
        }
    };
    for p in picked {
        let (a, b) = (name(p, "a").unwrap(), name(p, "b").unwrap());
        let sa = match p["pick"].as_str() {
            Some("a") => 1.0,
            Some("b") => 0.0,
            _ => 0.5,
        };
        let ga = names.iter().position(|x| *x == a).map_or(1000.0, |i| rate[i]);
        let gb = names.iter().position(|x| *x == b).map_or(1000.0, |i| rate[i]);
        let ea = 1.0 / (1.0 + 10f64.powf((gb - ga) / 400.0));
        let ia = idx(&mut names, &mut rate, &a);
        rate[ia] = ga + k * (sa - ea);
        let ib = idx(&mut names, &mut rate, &b);
        rate[ib] = gb + k * ((1.0 - sa) - (1.0 - ea));
        let (sa_i, sb_i) = (stat(&mut st, &a), stat(&mut st, &b));
        if sa == 1.0 {
            st[sa_i].1[0] += 1;
            st[sb_i].1[1] += 1;
        } else if sa == 0.0 {
            st[sb_i].1[0] += 1;
            st[sa_i].1[1] += 1;
        } else {
            st[sa_i].1[2] += 1;
            st[sb_i].1[2] += 1;
        }
    }
    let mut out: Vec<(f64, String, [u64; 3])> = names
        .iter()
        .zip(&rate)
        .map(|(n, r)| (js::round(*r), n.clone(), st.iter().find(|x| x.0 == *n).map_or([0, 0, 0], |x| x.1)))
        .collect();
    out.sort_by(|x, y| (y.0 - x.0).partial_cmp(&0.0).unwrap().then_with(|| crate::settings::locale_cmp(&x.1, &y.1)));
    out.into_iter().map(|(r, n, s)| json!({ "name": n, "rating": js::num(r), "wins": s[0], "losses": s[1], "ties": s[2], "games": s[0] + s[1] + s[2] })).collect()
}

/// tasteView: the blind taste test's waiting pairs, recent picks and the ranking.
fn taste_view(cfg: &Value) -> Result<Value, String> {
    let dir = lab_dir(cfg).join("taste");
    let pairs = read_json(&dir.join("pairs.json"), json!([]));
    let Some(pairs) = pairs.as_array() else { return Err("pairs.filter is not a function".into()) };
    // side(p, s).<prop>: a side that isn't there throws in Node, and the whole page answers 400.
    let side = |p: &Value, s: &str, prop: &str| -> Result<Option<Value>, String> {
        let k = if s == "left" { js::string(p.get("left")) } else if p.get("left") == Some(&json!("a")) { "b".into() } else { "a".into() };
        match p.get(&k) {
            None => Err(format!("Cannot read properties of undefined (reading '{prop}')")),
            Some(Value::Null) => Err(format!("Cannot read properties of null (reading '{prop}')")),
            Some(v) => Ok(v.get(prop).cloned()),
        }
    };
    let mut done: Vec<&Value> = pairs.iter().filter(|p| truthy(p.get("pick"))).collect();
    let when = |p: &Value| if truthy(p.get("pickedAt")) { js::number(p.get("pickedAt")) } else { 0.0 };
    done.sort_by(|x, y| when(y).partial_cmp(&when(x)).unwrap_or(std::cmp::Ordering::Equal));
    let mut waiting = vec![];
    for p in pairs.iter().filter(|p| !truthy(p.get("pick"))) {
        let (l, r) = (side(p, "left", "text")?, side(p, "right", "text")?);
        waiting.push(defined(&[("id", p.get("id").cloned()), ("q", p.get("q").cloned()), ("left", l), ("right", r)]));
    }
    let mut recent = vec![];
    for p in done.iter().take(8) {
        let (l, r) = (side(p, "left", "name")?, side(p, "right", "name")?);
        let picked = if p["pick"] == "tie" {
            Some(json!("tie"))
        } else {
            match p.get(js::string(p.get("pick"))) {
                None => return Err("Cannot read properties of undefined (reading 'name')".into()),
                Some(Value::Null) => return Err("Cannot read properties of null (reading 'name')".into()),
                Some(x) => x.get("name").cloned(),
            }
        };
        recent.push(defined(&[("q", p.get("q").cloned()), ("left", l), ("right", r), ("picked", picked)]));
    }
    let judges = match read_json(&dir.join("judge.json"), json!([])) {
        Value::Array(a) => json!(a.into_iter().take(6).collect::<Vec<_>>()),
        other => other,
    };
    let mut speed: Vec<Value> = scoreboard(cfg)
        .into_iter()
        .filter(|r| r.get("jobSec").is_some_and(|v| !v.is_null()))
        .map(|r| json!({ "name": r["name"], "seconds": r["jobSec"], "score": or_null(js::at(&r, &["scores", "jobspeed"])) }))
        .collect();
    speed.sort_by(|a, b| js::number(a.get("seconds")).partial_cmp(&js::number(b.get("seconds"))).unwrap_or(std::cmp::Ordering::Equal));
    Ok(json!({
        "questions": taste_table()["questions"], "min": taste_table()["min"], "max": taste_table()["max"], "judgeMin": taste_table()["judgeMin"],
        "waiting": waiting, "recent": recent, "ranking": taste_ranking(pairs),
        "picked": pairs.iter().filter(|p| p.get("pick") == Some(&json!("a")) || p.get("pick") == Some(&json!("b"))).count(),
        "judges": judges, "jobSpeed": speed,
    }))
}

fn taste_table() -> &'static Value {
    &lv()["taste"]
}

/// An object of the fields that are there (JSON leaves out undefined ones).
fn defined(fields: &[(&str, Option<Value>)]) -> Value {
    Value::Object(fields.iter().filter_map(|(k, v)| v.clone().map(|v| (k.to_string(), v))).collect())
}

/// GET /api/lab/plus (lab-plus.js plusView).
pub fn get_plus(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let runs = lab_runs(b);
    let extras: Map<String, Value> = ["hoverWords", "tellPhone", "saveQuestions"].iter().map(|k| (k.to_string(), json!(js::at(&cfg, &["labExtras", k]) == Some(&json!(true))))).collect();
    let taste = match taste_view(&cfg) {
        Ok(v) => v,
        Err(e) => return Reply::err(400, &e),
    };
    let dir = lab_dir(&cfg);
    let mut before_after = Map::new();
    for r in runs.iter().filter(|r| r.get("kind") == Some(&json!("teach")) && r.get("state") == Some(&json!("done"))) {
        let id = tpl(r.get("id"));
        let done = truthy(Some(&read_json(&dir.join("before-after").join(format!("{}.json", crate::place::slug_of(&id))), Value::Null)));
        before_after.insert(id, json!({ "can": truthy(r.get("before")), "done": done }));
    }
    let mut safety = Map::new();
    for r in runs.iter().filter(|r| {
        let kind = js::string(Some(&or(r.get("kind"), json!("make"))));
        r.get("state") == Some(&json!("done")) && truthy(js::at(r, &["files", "gguf"])) && ["refusals", "make", "mix", "stack", "experts", "teach"].contains(&kind.as_str())
    }) {
        let id = tpl(r.get("id"));
        let v = read_json(&dir.join("safety").join(format!("{}.json", crate::place::slug_of(&id))), Value::Null);
        safety.insert(id, v);
    }
    Reply::ok(json!({ "extras": extras, "taste": taste, "beforeAfter": before_after, "safety": safety, "shared": read_json(&dir.join("shared-recipes.json"), json!({})) }))
}

// ---------------------------------------------------------------- GET /api/lab/senses (lab-senses-route.js view)

/// decodeURIComponent, or None where Node would throw (a broken %-escape).
fn decode_uri(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// lab-senses.js catalogReaders: the catalogue's picture and sound readers, one per download address.
/// lab-senses.js catalogReaders, whole (the download address and sha256 too; the page's view leaves them out).
pub(crate) fn catalog_readers(cfg: &Value) -> Result<Vec<Value>, String> {
    let cat = crate::catalog::current(cfg);
    let mut seen: Vec<String> = vec![];
    let mut out = vec![];
    for e in js::concat_list(get(&cat, "models")) {
        let files = js::concat_list(get(&e, "files"));
        let Some(f) = files.iter().find(|x| x.get("role") == Some(&json!("mmproj"))) else { continue };
        let Some(url) = get(f, "url").filter(|u| truthy(Some(u))).map(|u| js::string(Some(u))) else { continue };
        if seen.contains(&url) {
            continue;
        }
        seen.push(url.clone());
        // /^https:\/\/huggingface\.co\/([^/]+\/[^/]+)\/resolve\/([^/]+)\/(.+)$/
        let parts = url.strip_prefix("https://huggingface.co/").and_then(|rest| {
            let mut it = rest.splitn(3, '/');
            let (a, b, tail) = (it.next()?, it.next()?, it.next()?);
            let tail = tail.strip_prefix("resolve/")?;
            let (rev, file) = tail.split_once('/')?;
            (!a.is_empty() && !b.is_empty() && !rev.is_empty() && !file.is_empty() && !file.contains('\n')).then(|| (format!("{a}/{b}"), rev.to_string(), file.to_string()))
        });
        let (repo, revision, file) = match parts {
            Some((r, v, f)) => (r, v, decode_uri(&f).ok_or("URI malformed")?),
            None => (String::new(), String::new(), String::new()),
        };
        let bytes = get(f, "bytes").filter(|v| truthy(Some(v)));
        out.push(json!({
            "id": format!("cat-{}", &crate::hash::sha1_hex(url.as_bytes())[..10]), "name": format!("{}'s reader", tpl(e.get("name"))),
            "family": or(e.get("family"), json!("")), "from": e.get("id"), "url": url, "repo": repo, "revision": revision, "file": file,
            "saveAs": or(f.get("saveAs"), json!("")), "sha256": or(f.get("sha256"), json!("")), "sizeGB": bytes.map(|b| js::num(round1(js::number(Some(b)) / GIB))).unwrap_or(Value::Null),
            "license": or(e.get("license"), json!("")),
        }));
    }
    Ok(out)
}

/// GET /api/lab/senses: the brains with their readers, the catalogue's readers, the pairs attached and measured.
pub fn get_senses(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let m = &b.machine;
    let t = lv();
    let no_eyes = js::concat_list(js::at(&cfg, &["llamacpp", "noEyes"]).filter(|v| truthy(Some(v))));
    let brains: Vec<Value> = lab_brains(&cfg, m)
        .iter()
        .map(|x| {
            let g = lab_gguf::read_gguf(Path::new(&js::string_or_empty(get(x, "gguf")))).ok();
            let (arch, width) = match &g {
                Some(g) => {
                    let a = g.meta.get("general.architecture").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(""));
                    let n = js::number(g.meta.get(&format!("{}.embedding_length", js::string(Some(&a)))));
                    (a, if n.is_nan() { 0.0 } else { n })
                }
                None => (json!(""), 0.0),
            };
            let r = get(x, "mmproj").filter(|v| truthy(Some(v))).and_then(|p| lab_gguf::read_gguf(Path::new(&js::string(Some(p)))).ok()).map(|g| lab_gguf::reader_facts(&g));
            json!({
                "id": x["id"], "name": x["name"], "family": or(x.get("family"), json!("")), "width": js::num(width), "arch": or(Some(&arch), json!("")),
                "sight": r.as_ref().is_some_and(|r| r["sight"] == true), "hearing": r.as_ref().is_some_and(|r| r["hearing"] == true),
                "noEyes": no_eyes.iter().any(|n| Some(n) == x.get("id")), "madeInLab": truthy(x.get("madeInLab")),
            })
        })
        .collect();
    let catalog: Vec<Value> = match catalog_readers(&cfg) {
        Ok(v) => v
            .into_iter()
            .map(|mut r| {
                if let Some(o) = r.as_object_mut() {
                    o.shift_remove("url");
                    o.shift_remove("sha256");
                }
                r
            })
            .collect(),
        Err(e) => return Reply::err(400, &e),
    };
    let senses_dir = lab_dir(&cfg).join("senses");
    let attached: Vec<Value> = js::concat_list(Some(&read_json(&senses_dir.join("attached.json"), json!([]))))
        .into_iter()
        .filter(|a| {
            let r = js::string_or_empty(get(a, "reader"));
            !r.is_empty() && js::exists(Path::new(&r))
        })
        .map(|a| {
            let mut keys = vec!["id", "name", "brain", "senses", "from", "at"];
            if c.local {
                keys.push("reader");
            }
            pick(&a, &keys)
        })
        .collect();
    let measures = match read_json(&senses_dir.join("measures.json"), json!([])) {
        Value::Array(a) => json!(a[a.len().saturating_sub(30)..].to_vec()),
        other => other,
    };
    let caps = crate::setup::capabilities(&cfg, m);
    let forge = crate::lab_pages::forge_dir(&cfg, m);
    let forge_ready = !forge.is_empty() && js::exists(&Path::new(&forge).join("forge").join("senses.mjs"));
    Reply::ok(json!({
        "on": lab_on(&cfg), "senses": t["senses"], "ways": t["ways"], "builtinLessons": t["builtinLessons"], "brains": brains, "catalog": catalog,
        "attached": attached, "measures": measures, "pipeline": { "hearing": truthy(caps.get("hearing")), "voice": truthy(caps.get("voice")) },
        "forgeReady": forge_ready, "forgeFound": !forge.is_empty(), "busy": b.lab.busy(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ladder_rows_and_the_line_under_them() {
        let rungs = vec![
            json!({ "type": "Q8_0", "sizeGB": 8, "ppl": 8.0, "score": 80 }),
            json!({ "type": "Q4_K_M", "sizeGB": 4.5, "ppl": 8.4, "score": 77 }),
            json!({ "type": "Q2_K", "sizeGB": 2.5, "ppl": 11.0, "score": 50 }),
            json!({ "type": "X" }),
        ];
        let rows = ladder_table(&rungs);
        assert_eq!(rows[1]["rel"], json!(1.05));
        assert_eq!(rows[1]["verdict"], "a little worse");
        assert_eq!(rows[2]["verdict"], "falls apart");
        assert_eq!(rows[2]["scoreDrop"], json!(-30));
        assert_eq!(rows[3]["label"], "X");
        assert_eq!(rows[3]["rel"], Value::Null);
        assert_eq!(ladder_saw(&rows), "Q4 is the smallest size here that's still close to Q8, and it's 44% smaller. From Q2 down it starts to slip: ask them all the same question below and read where.");
        assert_eq!(ladder_saw(&[]), "");
    }

    #[test]
    fn taste_ranking_follows_the_picks() {
        let pairs = vec![
            json!({ "a": { "name": "One" }, "b": { "name": "Two" }, "pick": "a", "pickedAt": 2 }),
            json!({ "a": { "name": "Two" }, "b": { "name": "Three" }, "pick": "tie", "pickedAt": 1 }),
            json!({ "a": { "name": "One" }, "b": { "name": "One" }, "pick": "a" }),
            json!({ "a": { "name": "One" }, "b": { "name": "Two" } }),
        ];
        let r = taste_ranking(&pairs);
        assert_eq!(r.iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["One", "Three", "Two"]);
        assert_eq!(r[0]["rating"], json!(1012));
        assert_eq!(r[2]["games"], json!(2));
    }

    #[test]
    fn uri_decoding_fails_where_node_throws() {
        assert_eq!(decode_uri("a%20b%C3%A9").as_deref(), Some("a bé"));
        assert_eq!(decode_uri("bad%zz"), None);
        assert_eq!(decode_uri("cut%2"), None);
    }
}
