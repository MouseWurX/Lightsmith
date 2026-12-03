// The Computer Science Lab's read routes (lab-routes.js and the files it reads): the recipe list and what a usage
// map can be made from, the measurement records, the Challenges scores for the Brains page, the Lab steps' runs,
// Learn > Lessons, and the Learn and Guard rails pages.
//
// Groups: "lab" reads only files Node reads on each call too (can switch on now). "lab-live" (GET /api/lab/learn,
// /api/lab/guard, /api/lab/lessons) also reports whether Node's engine has a brain loaded and is free (learnBrain);
// Rust gives Node's answer with no brain loaded until the cut-over.
//
// The fixed lists (recipes, the Lab test's parts, the Challenges packs and classes, the Learn cards, Guard rails'
// demo and choices, the lessons) come from Bob's source through brain/tools/rest-tables.mjs.

use crate::config::{self, Machine};
use crate::js::{self, get, truthy};
use crate::{catalog, models, voice, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn t() -> &'static Value {
    &voice::tables()["lab"]
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// lab-measure.js labOn: the Lab is on unless switched off.
pub fn lab_on(cfg: &Value) -> bool {
    cfg.get("computerLab") != Some(&json!(false))
}
pub fn lab_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(s(cfg, "dataDir")).join("lab")
}
/// labModelsDir: <Bob's models folder>/lab.
pub fn lab_models_dir(cfg: &Value) -> PathBuf {
    let base = match cfg.get("bobModelsDir").filter(|v| truthy(Some(v))) {
        Some(d) => PathBuf::from(js::string(Some(d))),
        None => PathBuf::from(s(cfg, "agentDir")).join("models").join("bob"),
    };
    base.join("lab")
}

/// lab-measure.js readJson: JSON.parse of the file (a byte-order mark makes it fail), or None.
fn read_json(p: &Path) -> Option<Value> {
    js::read_json_strict(p)
}

/// fs.readdirSync's names (sorted as libuv gives them), with whether each is a folder.
fn dir_entries(d: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(d)
        .map(|r| r.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect())
        .unwrap_or_default();
    v.sort();
    v
}

// ---------------------------------------------------------------- lesson sets and usage options (lab-plan.js, lab-usage.js)

/// lab-plan.js lessonSets: each folder under <lab>/lessons with a lessons.jsonl.
pub fn lesson_sets(cfg: &Value) -> Vec<Value> {
    let root = lab_dir(cfg).join("lessons");
    let mut out = vec![];
    for (d, is_dir) in dir_entries(&root) {
        if !is_dir {
            continue;
        }
        let file = root.join(&d).join("lessons.jsonl");
        if !js::exists(&file) {
            continue;
        }
        let built = read_json(&root.join(&d).join("build.json")).filter(|v| !v.is_null());
        let added = if built.is_some() { None } else { read_json(&root.join(&d).join("added.json")).filter(|v| !v.is_null()) };
        let meta = built.clone().or_else(|| added.clone()).or_else(|| read_json(&root.join(&d).join("write.json"))).unwrap_or(json!({}));
        let count = std::fs::read(&file).map(|b| String::from_utf8_lossy(&b).split('\n').filter(|x| !js::trim(x).is_empty()).count()).unwrap_or(0);
        let skills = match &built {
            Some(b) => {
                let mut seen: Vec<Value> = vec![];
                for i in js::concat_list(get(b, "items")) {
                    if let Some(sk) = get(&i, "skill").filter(|x| truthy(Some(x))) {
                        if !seen.contains(sk) {
                            seen.push(sk.clone());
                        }
                    }
                }
                Value::Array(seen)
            }
            None => js::or(get(&meta, "skills"), &json!([])).clone(),
        };
        let mut o = Map::new();
        o.insert("id".into(), json!(d));
        o.insert("name".into(), if truthy(get(&meta, "name")) { meta["name"].clone() } else { json!(d) });
        o.insert("file".into(), json!(js::ps(&file)));
        o.insert("count".into(), json!(count));
        o.insert("want".into(), js::or(get(&meta, "count"), &json!(0)).clone());
        o.insert("skills".into(), skills);
        o.insert("teacher".into(), js::or(get(&meta, "teacherName"), &json!("")).clone());
        o.insert("done".into(), json!(get(&meta, "done") == Some(&json!(true)) || added.as_ref().is_some_and(|a| truthy(Some(a)))));
        o.insert("built".into(), json!(built.is_some()));
        o.insert("kinds".into(), built.as_ref().map(|b| js::or(get(b, "kinds"), &json!([])).clone()).unwrap_or(json!([])));
        if let Some(a) = &added {
            o.insert("added".into(), json!(true));
            for k in ["source", "license", "link"] {
                o.insert(k.into(), js::or(get(a, k), &json!("")).clone());
            }
        }
        out.push(Value::Object(o));
    }
    out
}

/// The JavaScript text of a value in a template string (`${x}`).
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(x) => js::string(Some(x)),
    }
}

/// lab-usage.js usageOptions: the Lab test's parts, the chats, each lesson set, and a file or folder of one's own.
pub fn usage_options(cfg: &Value) -> Vec<Value> {
    let base = t()["usageBase"].as_array().cloned().unwrap_or_default();
    let (last, head) = base.split_last().map(|(l, h)| (Some(l.clone()), h.to_vec())).unwrap_or((None, vec![]));
    let mut out = head;
    for set in lesson_sets(cfg) {
        out.push(json!({
            "id": format!("set:{}", tpl(set.get("id"))),
            "label": format!("Lesson set: {}", tpl(set.get("name"))),
            "hint": format!("{} lessons, one count for each skill in it.", tpl(set.get("count"))),
        }));
    }
    out.extend(last);
    out
}

/// GET /api/lab/recipes.
pub fn get_recipes(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let options: Vec<Value> = usage_options(&cfg).into_iter().filter(|o| c.local || !truthy(o.get("local"))).collect();
    Reply::ok(json!({ "recipes": t()["recipes"], "options": options }))
}

// ---------------------------------------------------------------- measurements (lab.js measures)

/// Every measurement record in the Lab folder: <brain folder>/measure.json and measure-parent.json.
pub fn measures(cfg: &Value) -> Vec<Value> {
    let root = lab_models_dir(cfg);
    let mut out = vec![];
    for (d, is_dir) in dir_entries(&root) {
        if !is_dir {
            continue;
        }
        for f in ["measure.json", "measure-parent.json"] {
            let Some(rec) = read_json(&root.join(&d).join(f)) else { continue };
            if !truthy(js::at(&rec, &["brain", "name"])) {
                continue;
            }
            out.push(json!({
                "id": format!("{d}/{f}"),
                "name": rec["brain"]["name"],
                "when": js::or(get(&rec, "when"), &json!("")),
                "where": js::or(js::at(&rec, &["where", "place"]), &json!("")),
                "parentOf": if f == "measure-parent.json" { d.clone() } else { String::new() },
            }));
        }
    }
    out
}

/// GET /api/lab/measures (the records without their full contents).
pub fn get_measures(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(json!({ "measures": measures(&b.cfg()) }))
}

// ---------------------------------------------------------------- the brains the Lab can work on (lab-measure.js labBrains)

const LAB_CATEGORIES: [&str; 6] = ["chat", "coding", "vision", "thinking", "small", "tiny"];
const OWN_FAMILY: &str = "Your own";

fn is_gguf(p: &str) -> bool {
    p.to_lowercase().ends_with(".gguf")
}

/// labBrains: the catalogue's brains that are here (and the Lab's own), then the person's own brain files.
pub fn lab_brains(cfg: &Value, _m: &Machine) -> Vec<Value> {
    let cat = catalog::current(cfg);
    let scan = models::found(cfg);
    let made = catalog::made_brains(cfg);
    let mut out: Vec<Value> = vec![];
    for e in js::concat_list(get(&cat, "models")) {
        let made_in_lab = truthy(get(&e, "madeInLab"));
        if !LAB_CATEGORIES.contains(&s(&e, "category")) && !made_in_lab {
            continue;
        }
        let (gguf, mmproj) = if made_in_lab {
            match made.iter().find(|x| x.get("id") == e.get("id")) {
                Some(m) => (js::string_or_empty(get(m, "gguf")), get(m, "mmproj").filter(|v| truthy(Some(v))).cloned()),
                None => (String::new(), None),
            }
        } else {
            let loc = models::locate(cfg, &scan, &e);
            (loc.get("gguf").map(|v| js::string(Some(v))).unwrap_or_default(), loc.get("mmproj").filter(|v| truthy(Some(v))).cloned())
        };
        if gguf.is_empty() || !is_gguf(&gguf) {
            continue;
        }
        out.push(json!({
            "id": e["id"], "name": e["name"], "family": js::or(get(&e, "family"), &json!("")), "category": e["category"],
            "jobs": js::or(get(&e, "jobs"), &json!([])), "license": js::or(get(&e, "license"), &json!("")),
            "community": truthy(get(&e, "community")), "naughty": truthy(get(&e, "naughty")), "madeInLab": made_in_lab,
            "gguf": gguf, "mmproj": mmproj.unwrap_or(Value::Null),
        }));
    }
    for o in config::clean_own_models(cfg.get("ownModels")) {
        let g = js::string_or_empty(get(&o, "gguf"));
        if !is_gguf(&g) || !js::exists(Path::new(&g)) || out.iter().any(|b| s(b, "gguf") == g) {
            continue;
        }
        out.push(json!({
            "id": o["id"], "name": o["name"], "family": OWN_FAMILY, "category": "chat", "jobs": [], "license": "",
            "community": false, "naughty": false, "madeInLab": false, "own": true, "gguf": g,
            "mmproj": get(&o, "mmproj").filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null),
        }));
    }
    out
}

// ---------------------------------------------------------------- Challenges scores (lab-challenges.js)

/// readScores: every <lab>/scores/*.json with a brain name, its id the file name.
pub fn read_scores(cfg: &Value) -> Vec<Value> {
    let dir = lab_dir(cfg).join("scores");
    let mut out = vec![];
    for (f, _) in dir_entries(&dir) {
        if !f.ends_with(".json") {
            continue;
        }
        let Some(Value::Object(body)) = read_json(&dir.join(&f)) else {
            // JSON.parse may give a list or a plain value; `{ id, ...x }` of those has no brain.
            continue;
        };
        let mut o = Map::new();
        o.insert("id".into(), json!(f.strip_suffix(".json").unwrap_or(&f)));
        for (k, v) in body {
            o.insert(k, v);
        }
        let v = Value::Object(o);
        if truthy(js::at(&v, &["brain", "name"])) {
            out.push(v);
        }
    }
    out
}

fn packs() -> Vec<(String, f64, bool)> {
    t()["packs"].as_array().map(|a| a.iter().map(|p| (js::string(p.get("id")), js::number(p.get("version")), p["ranked"] == true)).collect()).unwrap_or_default()
}

fn pack_version(id: &str) -> Option<f64> {
    packs().into_iter().find(|(p, _, _)| p == id).map(|(_, v, _)| v)
}

/// `(v || 1) === PACK_VERSION[id]`: a version stamp that is the pack's current one (strictly: a number).
fn is_current(v: Option<&Value>, id: &str) -> bool {
    let Some(pv) = pack_version(id) else { return false };
    match v {
        Some(x) if truthy(Some(x)) => x.as_f64() == Some(pv),
        _ => pv == 1.0,
    }
}

/// `cur(id)`: the pack's score when it is of the pack's current version.
fn current_pack<'a>(s: &'a Value, id: &str) -> Option<&'a Value> {
    js::at(s, &["packs", id]).filter(|p| truthy(Some(p)) && is_current(get(p, "v"), id))
}

/// `x ?? null`.
fn or_null(v: Option<&Value>) -> Value {
    v.filter(|x| !x.is_null()).cloned().unwrap_or(Value::Null)
}

/// classOf: the size class of a brain from its billions of weights.
pub fn class_of(v: Option<&Value>) -> String {
    let n = js::number(v);
    if n.is_nan() || n <= 0.0 {
        return String::new();
    }
    t()["classes"]
        .as_array()
        .and_then(|a| a.iter().find(|c| n >= js::number(c.get(3)) && c.get(4).map(|h| if h.is_null() { f64::INFINITY } else { js::number(Some(h)) }).is_some_and(|hi| n < hi)))
        .map(|c| js::string(c.get(0)))
        .unwrap_or_default()
}

/// scoreboard: one row per brain (here only the fields brainScores reads, and the rest as Node gives them).
pub fn score_row(sc: &Value) -> Value {
    let ps = packs();
    let ranked: Vec<&String> = ps.iter().filter(|(_, _, r)| *r).map(|(id, _, _)| id).collect();
    let scores: Map<String, Value> = ps.iter().map(|(id, _, _)| (id.clone(), or_null(js::at(sc, &["packs", id, "score"])))).collect();
    let old: Vec<Value> = ps.iter().filter(|(id, _, _)| truthy(js::at(sc, &["packs", id])) && current_pack(sc, id).is_none()).map(|(id, _, _)| json!(id)).collect();
    let counted: Vec<f64> = ranked.iter().filter_map(|id| current_pack(sc, id).and_then(|p| p.get("score")).and_then(Value::as_f64)).collect();
    let overall = if counted.is_empty() { Value::Null } else { js::num(js::round(counted.iter().sum::<f64>() / counted.len() as f64)) };
    let b = &sc["brain"];
    let mut wob = Map::new();
    if let Some(Value::Object(w)) = get(sc, "wobble") {
        for (id, x) in w {
            if is_current(get(x, "v"), id) {
                wob.insert(id.clone(), x.get("pm").cloned().unwrap_or(Value::Null));
            }
        }
    }
    let mut row = json!({
        "id": sc["id"], "brainId": js::or(get(b, "id"), &json!("")), "wobble": wob, "name": b["name"],
        "sizeGB": or_null(get(b, "sizeGB")), "quant": js::or(get(b, "quant"), &json!("")), "paramsB": or_null(get(b, "paramsB")),
        "activeB": or_null(get(b, "activeB")), "moe": truthy(get(b, "experts")), "madeHere": truthy(get(b, "madeHere")),
        "cls": class_of(get(b, "paramsB")), "tps": or_null(js::at(sc, &["speed", "tps"])),
        "bench": js::at(sc, &["speed", "bench"]).filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null),
        "when": js::or(get(sc, "when"), &json!("")), "scores": scores, "old": old, "overall": overall,
        "ran": counted.len(), "all": counted.len() == ranked.len(),
    });
    if truthy(js::at(sc, &["packs", "guard", "parts"])) && current_pack(sc, "guard").is_some() {
        row["guard"] = sc["packs"]["guard"]["parts"].clone();
    }
    if let Some(secs) = current_pack(sc, "jobspeed").and_then(|p| p.get("seconds")).filter(|v| !v.is_null()) {
        row["jobSec"] = secs.clone();
    }
    row
}

/// brainScores: tool skill, coding and speed per brain the Lab has, for the Brains page.
pub fn brain_scores(files: &[Value], brains: &[Value]) -> Map<String, Value> {
    let mut out = Map::new();
    for sc in files {
        let bid = js::at(sc, &["brain", "id"]);
        let hit = brains.iter().find(|x| truthy(bid) && x.get("id") == bid).or_else(|| brains.iter().find(|x| x.get("name") == js::at(sc, &["brain", "name"])));
        let Some(b) = hit else { continue };
        let quiz = current_pack(sc, "quiz");
        let tools = or_null(quiz.and_then(|q| js::at(q, &["parts", "tools", "score"])));
        let code = or_null(current_pack(sc, "code").and_then(|p| p.get("score")));
        let coding = if code.is_null() { or_null(quiz.and_then(|q| js::at(q, &["parts", "coding", "score"]))) } else { code };
        let row = score_row(sc);
        if tools.is_null() && coding.is_null() && row["overall"].is_null() && !truthy(js::at(sc, &["speed", "tps"])) {
            continue;
        }
        out.insert(
            js::string(b.get("id")),
            json!({
                "tools": tools, "coding": coding, "overall": row["overall"], "tps": or_null(js::at(sc, &["speed", "tps"])),
                "when": js::or(get(sc, "when"), &json!("")), "wobble": or_null(js::at(&row, &["wobble", "quiz"])),
            }),
        );
    }
    out
}

/// GET /api/lab/brain-scores.
pub fn get_brain_scores(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let scores = if lab_on(&cfg) { brain_scores(&read_scores(&cfg), &lab_brains(&cfg, &b.machine)) } else { Map::new() };
    Reply::ok(json!({ "scores": scores }))
}

// ---------------------------------------------------------------- the Lab steps' runs (lab-runs.js)

/// listRuns: <lab>/runs/run-*/run.json, newest start first, at most 200.
pub fn list_runs(cfg: &Value) -> Vec<Value> {
    list_runs_upto(cfg, 200)
}

/// listRuns with its limit. lab-runs.js reads each record with a byte-order mark dropped.
pub fn list_runs_upto(cfg: &Value, limit: usize) -> Vec<Value> {
    let dir = lab_dir(cfg).join("runs");
    let mut runs: Vec<Value> = dir_entries(&dir).into_iter().filter(|(n, _)| n.starts_with("run-")).filter_map(|(n, _)| js::read_json(&dir.join(&n).join("run.json"))).filter(|r| truthy(Some(r))).collect();
    // String(b.started).localeCompare(String(a.started)): newest first. Stable, as Array.prototype.sort is. Node
    // compares with the locale's collation, here by code point: the same for the ISO times a run is stamped with.
    runs.sort_by_key(|r| std::cmp::Reverse(js_string_of(r.get("started"))));
    runs.truncate(limit);
    runs
}

fn js_string_of(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(x) => js::string(Some(x)),
    }
}

/// GET /api/lab/runs. Another device gets each run without its file paths.
pub fn get_runs(b: &Brain, c: &Call) -> Reply {
    let mut runs = list_runs(&b.cfg());
    if !c.local {
        for r in runs.iter_mut() {
            for k in ["inputs", "outputs"] {
                if let Some(Value::Array(a)) = r.get_mut(k) {
                    for x in a.iter_mut() {
                        if let Some(o) = x.as_object_mut() {
                            o.shift_remove("path");
                        }
                    }
                }
            }
        }
    }
    Reply::ok(json!({ "runs": runs }))
}

// ---------------------------------------------------------------- Learn, Guard rails and Lessons (lab-learn.js, lab-guard.js, lab-lessons.js)

/// learnBrain as Node answers with no brain loaded: Bob's own engine is needed, then a loaded brain.
fn learn_idle(cfg: &Value) -> Value {
    if s(cfg, "engine") != "llamacpp" {
        return json!({ "ready": false, "why": "These experiments need my own engine, Brain Engine. Get it in Settings, Engines, and I can show you." });
    }
    json!({ "ready": false, "why": "No brain is loaded right now. Say anything to me in the chat, and come back.", "wake": true })
}

/// GET /api/lab/learn.
pub fn get_learn(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let l = learn_idle(&cfg);
    Reply::ok(json!({
        "on": lab_on(&cfg), "ready": false, "why": l["why"], "wake": l["wake"] == true, "busy": false, "brain": "", "ctx": 0,
        "cards": t()["learnCards"],
    }))
}

/// GET /api/lab/guard.
pub fn get_guard(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let l = learn_idle(&cfg);
    let g = &t()["guard"];
    Reply::ok(json!({
        "on": lab_on(&cfg), "ready": false, "why": l["why"], "brain": "", "demo": g["demo"], "maxTurns": g["maxTurns"],
        "canSave": c.local, "settings": g["settings"], "styles": g["styles"],
    }))
}

/// lab-lessons.js readProgress: the lessons marked done, by id (only ids of lessons that exist, only text times).
pub fn read_progress(cfg: &Value) -> Value {
    let f = lab_dir(cfg).join("lessons-progress.json");
    let mut done = Map::new();
    if let Some(j) = std::fs::read(&f).ok().and_then(|b| {
        let t = String::from_utf8_lossy(&b).into_owned();
        serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()
    }) {
        for l in t()["lessons"]["lessons"].as_array().into_iter().flatten() {
            let id = s(l, "id");
            if let Some(Value::String(at)) = js::at(&j, &["done", id]) {
                done.insert(id.into(), json!(at));
            }
        }
    }
    json!({ "done": done })
}

/// GET /api/lab/lessons.
pub fn get_lessons(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let l = learn_idle(&cfg);
    let x = &t()["lessons"];
    let mut o = json!({
        "on": lab_on(&cfg) && cfg.get("labLessons") == Some(&json!(true)),
        "levels": x["levels"], "units": x["units"], "lessons": x["lessons"], "chapters": x["chapters"],
    });
    o["done"] = read_progress(&cfg)["done"].clone();
    o["ready"] = json!(false);
    o["why"] = l["why"].clone();
    o["wake"] = json!(l["wake"] == true);
    o["brain"] = json!("");
    Reply::ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_follow_node() {
        assert_eq!(class_of(Some(&json!(1.5))), "tiny");
        assert_eq!(class_of(Some(&json!(2))), "small");
        assert_eq!(class_of(Some(&json!(35))), "huge");
        assert_eq!(class_of(Some(&json!(400))), "giant");
        assert_eq!(class_of(Some(&json!(0))), "");
        assert_eq!(class_of(Some(&json!("x"))), "");
        assert_eq!(class_of(None), "");
    }
}
