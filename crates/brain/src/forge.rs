// The Lab's Forge tab (lab-forge.js, lab-forge-jobs.js, lab.js forgeCard and allowForge): every way to make a brain,
// the Forge's past runs and the brains it brought home from its own files, the lesson library's parts, and the form
// that writes the plan the Forge reads (makeForgePlan, waysToPlan), with the purchase card's checks
// (forgeStartProblems). Nothing here rents, starts the Forge or reads a key's value: whether the rental key is there
// is all the page shows (rental.js rentKeyEnv, as rooms.rs looks keys up).
//
// Groups: "forge" reads (GET /api/lab/forge and the purchase card, POST /api/lab/forge/card); "forge-writes" is
// cut-over (POST /api/lab/forge/plan, /save, /allow): the plan writes the lesson library's picked copies and parts, the
// save writes the plan file, the switch writes settings. Starting, stopping and looking up Hugging Face stay Node's.

use crate::config::{Machine, Settings};
use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_models_dir, lesson_sets};
use crate::lab_library as library;
use crate::lab_pages::{forge_candidates, forge_dir};
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// data/forge-tables.json (crates/brain/tools/forge-tables.mjs), read once.
pub fn tables() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| {
        let mut v: Value = serde_json::from_str(include_str!("../data/forge-tables.json")).expect("forge-tables.json is valid");
        js::normalize(&mut v);
        v
    })
}

pub const FORGE_KEY: &str = "RUNPOD_API_KEY";
const QUANTS: [&str; 5] = ["Q4_K_M", "Q3_K_M", "Q5_K_M", "Q6_K", "Q8_0"];

/// lab-forge.js scrub: anything shaped like a key, token or long hash as [hidden].
pub fn scrub(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(rpa_[A-Za-z0-9]{8,}|hf_[A-Za-z0-9]{8,}|sk-[A-Za-z0-9_-]{8,}|"?token"?\s*[:=]\s*"?[A-Za-z0-9_.-]{12,}"?|[A-Fa-f0-9]{40,}|[A-Za-z0-9_-]{32,})"#).unwrap()).replace_all(text, "[hidden]").into_owned()
}

/// Sorted file names in a folder (Node's readdirSync through libuv, sorted by bytes); empty when it can't be read.
fn names(d: &Path) -> Option<Vec<(String, bool)>> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(d).ok()?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
    v.sort();
    Some(v)
}

fn text(p: &Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `text.split(/\r?\n/).filter(Boolean)`.
fn nonblank_lines(t: &str) -> Vec<String> {
    t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// lab-forge.js forgeRuns: the Forge's timeline logs, newest first, with what each made and cost.
pub fn forge_runs(dir: &str) -> Vec<Value> {
    if dir.is_empty() {
        return vec![];
    }
    let fdir = Path::new(dir).join("out").join("forge");
    static LOG: OnceLock<Regex> = OnceLock::new();
    static MADE: OnceLock<Regex> = OnceLock::new();
    static COST: OnceLock<Regex> = OnceLock::new();
    static DONE: OnceLock<Regex> = OnceLock::new();
    static STOP: OnceLock<Regex> = OnceLock::new();
    let log = LOG.get_or_init(|| Regex::new(r"^forge-[0-9T-]+\.log$").unwrap());
    let mut logs: Vec<String> = names(&fdir).unwrap_or_default().into_iter().map(|(n, _)| n).filter(|n| log.is_match(n)).collect();
    logs.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    logs.reverse();
    logs.into_iter()
        .take(30)
        .map(|f| {
            let t = text(&fdir.join(&f)).unwrap_or_default();
            let all = nonblank_lines(&t);
            let when: String = f.chars().skip(6).take(10).collect();
            let mut made: Vec<String> = vec![];
            for c in MADE.get_or_init(|| Regex::new(r"downloaded ([A-Za-z0-9_.-]+\.gguf)").unwrap()).captures_iter(&t) {
                if !made.contains(&c[1].to_string()) {
                    made.push(c[1].to_string());
                }
            }
            let cost = COST.get_or_init(|| Regex::new(r"\$([0-9]+\.[0-9]{2})").unwrap()).captures_iter(&t).last().map(|c| c[1].to_string());
            let last = all.last().cloned().unwrap_or_default();
            let state = if DONE.get_or_init(|| Regex::new("all Bobs downloaded|counts downloaded|teacher scores downloaded").unwrap()).is_match(&t) {
                "done"
            } else if STOP.get_or_init(|| Regex::new("stopped|failed|cap").unwrap()).is_match(&last) {
                "stopped"
            } else {
                "unknown"
            };
            let tail: Vec<String> = all[all.len().saturating_sub(8)..].iter().map(|l| scrub(l)).collect();
            json!({ "id": f.strip_suffix(".log").unwrap_or(&f), "when": when, "state": state, "made": made, "cost": cost.map(|c| js::num(js::str_number(&c))).unwrap_or(Value::Null), "tail": tail })
        })
        .collect()
}

/// `Math.round(x * 1000) / 1000` when x is a number, else null.
fn thousandths(v: Option<&Value>) -> Value {
    match v.and_then(Value::as_f64) {
        Some(f) => js::num(js::round(f * 1000.0) / 1000.0),
        None => Value::Null,
    }
}

/// lab-forge.js forgeBrains: the brains the Forge brought home (out/bobs), with their teaching-back report. Sorted by
/// name with localeCompare; a name with a character `locale_key` can't order is Err.
pub fn forge_brains(dir: &str) -> Result<Vec<Value>, String> {
    if dir.is_empty() {
        return Ok(vec![]);
    }
    let bdir = Path::new(dir).join("out").join("bobs");
    let mut out = vec![];
    for (n, is_dir) in names(&bdir).unwrap_or_default() {
        if !is_dir {
            continue;
        }
        let rep = js::read_json_strict(&bdir.join(&n).join("heal-report.json")).unwrap_or(Value::Null);
        let files: Vec<String> = names(&bdir.join(&n)).unwrap_or_default().into_iter().map(|(f, _)| f).filter(|f| f.ends_with(".gguf")).collect();
        let pick = |k: &str| get(&rep, k).filter(|v| truthy(Some(v))).cloned();
        out.push(json!({
            "name": n, "files": files, "experts": pick("experts").unwrap_or(json!("")),
            "before": thousandths(js::at(&rep, &["before", "lessons", "ce"])), "after": thousandths(js::at(&rep, &["after", "lessons", "ce"])),
            "floor": thousandths(js::at(&rep, &["before", "lessons", "teacher_ce"])),
            "steps": pick("steps").unwrap_or(Value::Null), "planned": pick("planned_steps").unwrap_or(Value::Null),
        }));
    }
    let mut keyed = vec![];
    for b in out {
        let name = b["name"].as_str().unwrap_or("").to_string();
        let Some(k) = crate::agent::run_tools::locale_key(&name) else { return Err(format!("the Forge's brain {name:?} has a name localeCompare orders by rules this port doesn't carry")) };
        keyed.push((k, b));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(keyed.into_iter().map(|(_, b)| b).collect())
}

/// lab-forge.js forgePlans: the Forge's own plan files with at least one rung.
pub fn forge_plans(dir: &str) -> Vec<Value> {
    if dir.is_empty() {
        return vec![];
    }
    let pdir = Path::new(dir).join("forge").join("plans");
    names(&pdir)
        .unwrap_or_default()
        .into_iter()
        .filter(|(f, _)| f.ends_with(".json"))
        .filter_map(|(f, _)| {
            let p = js::read_json_strict(&pdir.join(&f))?;
            if p.is_null() {
                return None;
            }
            let rungs = match get(&p, "rungs") {
                x if !truthy(x) => vec![],
                Some(Value::Array(a)) => {
                    let mut v = vec![];
                    for r in a {
                        if r.is_null() {
                            return None; // r.nickname throws inside the try
                        }
                        v.push(js::or(get(r, "nickname"), get(r, "name").unwrap_or(&Value::Null)).clone());
                    }
                    v
                }
                _ => return None,
            };
            if rungs.is_empty() {
                return None;
            }
            Some(json!({ "id": f.strip_suffix(".json").unwrap(), "rungs": rungs, "note": js::slice(&js::string_or_empty(get(&p, "note")), 300) }))
        })
        .collect()
}

/// lab-forge-jobs.js keepFiles: the Lab's keep files (cuts, the usage map), named for the page, with their paths.
pub fn keep_files(cfg: &Value) -> Result<Vec<Value>, String> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<Value>) -> Result<(), String> {
        let Some(ents) = names(dir) else { return Ok(()) };
        for (n, is_dir) in ents {
            let f = dir.join(&n);
            if is_dir && depth > 0 {
                walk(&f, depth - 1, out)?;
            } else if f.is_file() && n.ends_with("-keep.json") {
                let j = js::read_json_strict(&f).unwrap_or(Value::Null);
                let Some(layers) = get(&j, "layers").and_then(Value::as_array).filter(|l| !l.is_empty()) else { continue };
                let fp = js::ps(&f);
                let experts = match js::number(get(&j, "experts")) {
                    x if x != 0.0 && !x.is_nan() => Some(js::num(x)),
                    _ => match &layers[0] {
                        Value::Array(a) => Some(json!(a.len())),
                        Value::String(s) => Some(json!(js::len16(s))),
                        Value::Null => return Err("Cannot read properties of null (reading 'length')".into()),
                        _ => None,
                    },
                };
                let mut o = Map::new();
                o.insert("id".into(), json!(&crate::hash::sha1_hex(fp.as_bytes())[..12]));
                o.insert("name".into(), if truthy(get(&j, "name")) { j["name"].clone() } else { json!(n.strip_suffix("-keep.json").unwrap_or(&n)) });
                if let Some(e) = experts {
                    o.insert("experts".into(), e);
                }
                o.insert("layers".into(), json!(layers.len()));
                o.insert("path".into(), json!(fp));
                out.push(Value::Object(o));
            }
        }
        Ok(())
    }
    let mut out = vec![];
    walk(&lab_models_dir(cfg), 2, &mut out)?;
    walk(&lab_dir(cfg).join("usage"), 2, &mut out)?;
    Ok(out)
}

/// Whether the rental key is there (rental.js rentKeyEnv, the Lab's forgeKeys). Its value never leaves this function.
pub fn has_key(b: &Brain, cfg: &Value) -> bool {
    !crate::rooms::rent_key(cfg, &b.machine, &b.locked_box(), FORGE_KEY).is_empty()
}

fn not_ported(why: &str) -> Reply {
    Reply::err(501, &format!("Not ported yet: {why}"))
}

/// lab-forge-jobs.js forgeLive: the run the Lab started (lab/forge-live.json). Err for what Rust can't answer as
/// Node: a record naming a process (whether it still runs is the computer's), or a run Node would close now (its run
/// record still says running, and forgeLive writes its end and cost).
pub fn forge_live(cfg: &Value) -> Result<Value, Reply> {
    let lr = lab_dir(cfg);
    let Some(rec) = js::read_json_strict(&lr.join("forge-live.json")).filter(|r| truthy(Some(r))) else { return Ok(Value::Null) };
    let pid = js::number(get(&rec, "pid"));
    // Lightsmith starts the Forge itself (forge_run.rs): a run is going while its process is.
    let running = pid > 0.0 && pid < u32::MAX as f64 && crate::forge_run::alive(pid as u32);
    let tail: Vec<String> = match get(&rec, "log") {
        Some(Value::String(l)) => text(Path::new(l)).map(|t| nonblank_lines(&t)).map(|a| a[a.len().saturating_sub(12)..].iter().map(|x| scrub(x)).collect()).unwrap_or_default(),
        _ => vec![],
    };
    if let Some(Value::String(run)) = get(&rec, "run").filter(|v| truthy(Some(v)) && !running) {
        let state = js::read_json_strict(&lr.join("runs").join(run).join("run.json")).and_then(|r| r.get("state").cloned());
        if state == Some(json!("running")) {
            return Err(not_ported("a Forge run that ended is still marked running in its run record (Node writes its end and cost while answering)"));
        }
    }
    let mut o = Map::new();
    for k in ["plan", "at"] {
        if let Some(v) = get(&rec, k) {
            o.insert(k.into(), v.clone());
        }
    }
    o.insert("running".into(), json!(running));
    for k in ["hours", "dollars"] {
        if let Some(v) = get(&rec, k) {
            o.insert(k.into(), v.clone());
        }
    }
    o.insert("tail".into(), json!(tail));
    o.insert("importing".into(), json!(false));
    o.insert("failed".into(), js::or(get(&rec, "failed"), &json!("")).clone());
    o.insert("podLeft".into(), json!(truthy(get(&rec, "halted")) && truthy(get(&rec, "podLeft"))));
    Ok(Value::Object(o))
}

/// lab-forge-jobs.js forgeView: GET /api/lab/forge. Another device gets no folders (keepFiles and looked empty).
pub fn get_forge(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    match forge_view(b, &cfg) {
        Ok(mut v) => {
            if !c.local {
                v["keepFiles"] = json!([]);
                v["looked"] = json!([]);
            }
            Reply::ok(v)
        }
        Err(r) => r,
    }
}

fn forge_view(b: &Brain, cfg: &Value) -> Result<Value, Reply> {
    let dir = forge_dir(cfg, &b.machine);
    let mut saved: Vec<String> = names(&lab_dir(cfg).join("forge-plans")).unwrap_or_default().into_iter().map(|(f, _)| f).filter(|f| f.ends_with(".json")).map(|f| f.strip_suffix(".json").unwrap().to_string()).collect();
    saved.sort();
    let live = forge_live(cfg)?;
    let brains = forge_brains(&dir).map_err(|e| not_ported(&e))?;
    let keep: Vec<Value> = keep_files(cfg)
        .map_err(|e| Reply::err(400, &e))?
        .into_iter()
        .map(|mut k| {
            k.as_object_mut().unwrap().shift_remove("path");
            k
        })
        .collect();
    let mut sets = vec![];
    for x in lesson_sets(cfg) {
        let file = PathBuf::from(js::string(get(&x, "file")));
        let parts = library::parts_view(file.parent().unwrap_or(Path::new("")), true).map_err(|e| Reply::err(400, &e))?;
        sets.push(json!({
            "id": x["id"], "name": x["name"], "count": x["count"], "added": get(&x, "added") == Some(&json!(true)),
            "license": js::or(get(&x, "license"), &json!("")), "source": js::or(get(&x, "source"), &json!("")), "parts": parts,
        }));
    }
    let plans = forge_plans(&dir);
    let skills = match plans.first() {
        Some(p) => {
            let base = js::read_json_strict(&Path::new(&dir).join("forge").join("plans").join(format!("{}.json", p["id"].as_str().unwrap_or("")))).unwrap_or(json!({}));
            match get(&base, "skills") {
                Some(Value::Object(o)) => o.keys().cloned().map(Value::String).collect(),
                Some(Value::Array(a)) => (0..a.len()).map(|i| json!(i.to_string())).collect(),
                Some(Value::String(s)) if !s.is_empty() => (0..js::len16(s)).map(|i| json!(i.to_string())).collect(),
                _ => vec![],
            }
        }
        None => vec![],
    };
    let t = &tables()["forge"];
    Ok(json!({
        "live": live, "allowed": cfg.get("labForgeStart") == Some(&json!(true)), "hasKey": has_key(b, cfg),
        "methods": crate::forge_ways::methods(&t["methods"], &dir), "leftOut": t["leftOut"], "found": !dir.is_empty(),
        "looked": if dir.is_empty() { forge_candidates(cfg, &b.machine) } else { vec![] },
        "runs": forge_runs(&dir), "brains": brains, "plans": plans, "saved": saved, "keepFiles": keep, "lessonSets": sets, "skills": skills,
    }))
}

// ---------------------------------------------------------------- the plan (makeForgePlan, waysToPlan)

/// lab-forge.js word: letters, digits, _, space, . and - only, trimmed, `max` long. `String(v ?? '')`.
fn word(v: Option<&Value>, max: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let kept: String = s.chars().filter(|c| js::word(*c) || matches!(c, ' ' | '.' | '-')).collect();
    js::slice(js::trim(&kept), max)
}

/// lab-forge.js num: Number(v) kept within lo..hi, or None when it isn't a finite number.
fn num(v: Option<&Value>, lo: f64, hi: f64) -> Option<f64> {
    let n = js::number(v);
    n.is_finite().then(|| n.max(lo).min(hi))
}

/// `num(...) || d`: a result of 0 counts as none.
fn num_or(v: Option<&Value>, lo: f64, hi: f64, d: f64) -> f64 {
    match num(v, lo, hi) {
        Some(n) if n != 0.0 => n,
        _ => d,
    }
}

/// `v?.[k]` on whatever the value is (only objects have fields here).
fn field<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    v.and_then(|x| get(x, k))
}

/// lab-hf.js parseHfRef: "owner/name", a huggingface.co link, or hf:[datasets/]owner/name[:file][@rev]. Err is the
/// URIError a malformed %-escape in a link's file makes.
pub fn parse_hf_ref(input: &str, kind: &str) -> Result<Option<Value>, String> {
    let mut kind = kind.to_string();
    let mut s = js::trim(input).to_string();
    // .replace(/[?#].*$/, ''): from the first ? or # with no line break after it.
    let cut = s.char_indices().find(|(i, c)| (*c == '?' || *c == '#') && !s[*i..].contains(['\n', '\r', '\u{2028}', '\u{2029}'])).map(|(i, _)| i);
    if let Some(i) = cut {
        s.truncate(i);
    }
    let s = s.trim_end_matches('/').to_string();
    if s.is_empty() || js::len16(&s) > 400 {
        return Ok(None);
    }
    let low = s.to_ascii_lowercase();
    let (mut rev, mut file) = (String::new(), String::new());
    let mut s = s;
    if low.starts_with("hf:") {
        s = s[3..].to_string();
        if s.to_ascii_lowercase().starts_with("datasets/") {
            kind = "dataset".into();
            s = s[9..].to_string();
        }
        if let Some(at) = s.rfind('@').filter(|a| *a > 0) {
            rev = s[at + 1..].to_string();
            s.truncate(at);
        }
        if let Some(colon) = s.find(':').filter(|a| *a > 0) {
            file = s[colon + 1..].to_string();
            s.truncate(colon);
        }
    } else if low.starts_with("http://") || low.starts_with("https://") {
        static LINK: OnceLock<Regex> = OnceLock::new();
        let re = LINK.get_or_init(|| Regex::new(r"(?i)^https://huggingface\.co/(datasets/)?([^/]+/[^/]+)(?:/(?:tree|blob|resolve)/([^/]+)(?:/(.+))?)?$").unwrap());
        let Some(m) = re.captures(&s) else { return Ok(None) };
        if m.get(1).is_some() {
            kind = "dataset".into();
        }
        rev = m.get(3).map_or("", |x| x.as_str()).to_string();
        file = match m.get(4) {
            Some(f) => decode_uri_component(f.as_str())?,
            None => String::new(),
        };
        s = m[2].to_string();
    } else if low.starts_with("datasets/") {
        kind = "dataset".into();
        s = s[9..].to_string();
    }
    let name_part = |p: &str| p.len() <= 96 && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && p.chars().all(|c| js::word(c) || c == '.' || c == '-');
    let name_ok = s.split_once('/').is_some_and(|(a, b)| name_part(a) && name_part(b));
    let rev_ok = |r: &str| js::chars_ok(r, 1, 64, |c| js::word(c) || c == '.' || c == '-');
    if !name_ok || (!rev.is_empty() && !rev_ok(&rev)) {
        return Ok(None);
    }
    // Lightsmith only (not in lab-hf.js): never fetch from an uploader known to ship harmful brains.
    if crate::model_safety::blocked_uploader(&s) {
        return Ok(None);
    }
    if !file.is_empty() {
        let lowf = file.to_ascii_lowercase();
        let ext = [".jsonl", ".json", ".parquet", ".csv"].iter().find(|e| lowf.ends_with(*e)).map(|e| e.len());
        let ok = !file.contains("..") && ext.is_some_and(|e| (1..=200).contains(&(file.len() - e))) && file.chars().all(|c| js::word(c) || matches!(c, '.' | '/' | '-'));
        if kind != "dataset" || !ok {
            return Ok(None);
        }
    }
    Ok(Some(json!({ "kind": kind, "repo": s, "revision": if !rev.is_empty() && rev != "main" { rev } else { String::new() }, "file": file })))
}

/// decodeURIComponent, with its URIError.
fn decode_uri_component(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3).and_then(|x| std::str::from_utf8(x).ok()).and_then(|x| u8::from_str_radix(x, 16).ok()).ok_or("URI malformed")?;
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "URI malformed".to_string())
}

/// (1234).toLocaleString('en-CA'): thousands with commas.
fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// lab-estimate.js rentedEstimate for the Forge's rungs (Bob's own lessons, scores kept, no benchmark): the hours of
/// each part, to the tenth.
pub fn rented_estimate(experts: f64, files: usize, scores_cached: bool, benchmark: bool) -> Value {
    let r = &tables()["estimate"]["rates"];
    let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
    let lessons = tables()["estimate"]["bobLessons"].as_f64().unwrap_or(27000.0);
    let experts = if experts != 0.0 && !experts.is_nan() { experts } else { f("healAtExperts") };
    let card = &tables()["rent"]["cards"]["141"];
    let ph = card["perHour"].as_f64().unwrap_or(5.0);
    let mut parts = vec![("Start the card and fetch the brain".to_string(), f("setupHours"))];
    if !scores_cached {
        parts.push(("The teacher scores the lessons".into(), (f("scoreHoursPer27000") * lessons) / lessons));
    }
    parts.push((format!("Teach it back: one full pass over {} lessons", thousands(lessons as i64)), ((f("healHoursPer1000") * lessons) / 1000.0) * (experts / f("healAtExperts")).max(0.4)));
    parts.push(("Measure and make the running files".into(), f("fileHours") * (files.max(1) as f64)));
    if benchmark {
        parts.push(("Benchmark it on the card".into(), f("benchmarkHours")));
    }
    let hours: f64 = parts.iter().fold(0.0, |a, p| a + p.1);
    let (lo, hi) = (hours * 0.85, hours * 1.25);
    let tidy = |h: f64| {
        let x = js::round(h * 2.0) / 2.0;
        if x == 0.0 {
            0.5
        } else {
            x
        }
    };
    json!({
        "card": card["name"], "perHour": js::num(ph),
        "parts": parts.iter().map(|(w, h)| json!({ "what": w, "hours": js::num(js::round(h * 10.0) / 10.0) })).collect::<Vec<_>>(),
        "hours": [js::num(tidy(lo)), js::num(tidy(hi))], "dollars": [js::num(js::round(lo * ph)), js::num((hi * ph).ceil())],
        "drive": r["driveMonthly"], "scoresCached": scores_cached,
    })
}

/// The lesson sets as the plan sees them (lab-forge-jobs.js forgePlan's sets).
pub struct Set {
    pub id: String,
    pub name: Value,
    pub dir: PathBuf,
    pub total: f64,
    pub picked: f64,
    pub private_only: bool,
    pub path_name: String,
}

/// A pairs folder of the training protocol (lab-protocol.js protocolPairs, with its path).
pub struct Pairs {
    pub id: String,
    pub path: PathBuf,
    pub pairs: f64,
    pub marked: f64,
}

pub fn protocol_pairs(cfg: &Value) -> Vec<Pairs> {
    let root = lab_dir(cfg).join("protocol").join("pairs");
    names(&root)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, d)| *d)
        .filter_map(|(id, _)| {
            let i = js::read_json_strict(&root.join(&id).join("pref-info.json")).unwrap_or(json!({}));
            let n = |k: &str| {
                let x = js::number(get(&i, k));
                if x.is_nan() {
                    0.0
                } else {
                    x
                }
            };
            let (pairs, marked) = (n("pairs"), n("marked"));
            (pairs != 0.0 || marked != 0.0).then(|| Pairs { path: root.join(&id), id, pairs, marked })
        })
        .collect()
}

/// What makeForgePlan gives: the plan, its problems and notes, and the hours the teaching back needs.
pub struct Made {
    pub plan: Value,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub hours: f64,
}

fn type_error_null(prop: &str) -> String {
    format!("Cannot read properties of null (reading '{prop}')")
}

/// node's path.basename and path.extname on this computer's rules.
fn base_name(p: &str) -> String {
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let t = p.trim_end_matches(seps);
    t.rsplit(seps).next().unwrap_or("").to_string()
}
fn ext_name(p: &str) -> String {
    let b = base_name(p);
    match b.rfind('.') {
        Some(i) if i > 0 => b[i..].to_string(),
        _ => String::new(),
    }
}

/// `new Set([...])` of JSON values: equal strings, numbers and switches once; objects and lists are never the same.
fn unique(v: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for x in v {
        let prim = !matches!(x, Value::Array(_) | Value::Object(_));
        if !(prim && out.contains(&x)) {
            out.push(x);
        }
    }
    out
}

/// `s in obj` for the skills a plan names; Err is the TypeError for a value `in` can't look in.
fn has_in(obj: &Value, s: &str) -> Result<bool, String> {
    const PROTO: [&str; 12] = ["constructor", "__proto__", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__", "hasOwnProperty", "isPrototypeOf", "propertyIsEnumerable", "toLocaleString", "toString", "valueOf"];
    match obj {
        Value::Object(o) => Ok(o.contains_key(s) || PROTO.contains(&s)),
        Value::Array(a) => Ok(s.parse::<usize>().is_ok_and(|i| i < a.len() && i.to_string() == s) || s == "length" || PROTO.contains(&s)),
        other => Err(format!("Cannot use 'in' operator to search for '{s}' in {}", js::string(Some(other)))),
    }
}

/// `shares(obj, ids)`: each id's share, rounded, 0 to 100, the ones above 0.
fn shares(obj: Option<&Value>, ids: &[String]) -> Vec<(String, f64)> {
    ids.iter().map(|id| (id.clone(), js::round(num_or(field(obj, id), 0.0, 100.0, 0.0)))).filter(|(_, v)| *v > 0.0).collect()
}

/// `norm(o)`: the shares made to add up to about 100, the ones still above 0.
fn norm(o: &[(String, f64)]) -> Vec<(String, f64)> {
    let t: f64 = o.iter().fold(0.0, |a, x| a + x.1);
    if t == 0.0 {
        return vec![];
    }
    o.iter().map(|(k, v)| (k.clone(), js::round((v * 100.0) / t))).filter(|(_, v)| *v > 0.0).collect()
}

fn obj_of(o: &[(String, f64)]) -> Value {
    let mut v = Value::Object(o.iter().map(|(k, x)| (k.clone(), js::num(*x))).collect());
    js::normalize(&mut v);
    v
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// lab-forge.js makeForgePlan: the form's answers as a plan in the shape forge.mjs and pod/run.sh read.
pub fn make_forge_plan(form: &Value, base: &Value, keep: &[Value], sets: &[Set], pairs: &[Pairs], support: &Value) -> Result<Made, String> {
    let mut problems: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let mut plan = js::spread(Some(base));
    for k in ["hours_max", "dollars_max", "benchmark"] {
        plan.shift_remove(k);
    }
    let run = word(get(form, "run"), 40);
    plan.insert("run".into(), json!(if run.is_empty() { "lab-plan".to_string() } else { run }));
    let rung_in: Vec<Value> = get(form, "rungs").and_then(Value::as_array).map(|a| a.iter().take(4).cloned().collect()).unwrap_or_default();
    let mut rungs: Vec<Map<String, Value>> = vec![];
    let mut folded = false;
    for (i, r) in rung_in.iter().enumerate() {
        if r.is_null() {
            return Err(type_error_null("name"));
        }
        let mut out = Map::new();
        let name = word(get(r, "name"), 24);
        let name = if name.is_empty() { format!("rung{}", i + 1) } else { name };
        out.insert("name".into(), json!(name));
        let from = if i == 0 {
            "teacher".to_string()
        } else {
            Some(word(get(r, "from"), 24)).filter(|f| !f.is_empty()).unwrap_or("teacher".into())
        };
        out.insert("from".into(), json!(from));
        if truthy(get(r, "nickname")) {
            out.insert("nickname".into(), json!(word(get(r, "nickname"), 24)));
        }
        match get(r, "how").and_then(Value::as_str) {
            Some("file") => match keep.iter().find(|k| Some(&k["id"]) == get(r, "keepFile")) {
                None => problems.push(format!("{name}: pick a keep file from the Lab.")),
                Some(f) => {
                    out.insert("keep_file".into(), json!(js::ps(&js::resolve(Path::new(f["path"].as_str().unwrap_or(""))))));
                    if let Some(e) = f.get("experts") {
                        out.insert("keep".into(), e.clone());
                    }
                }
            },
            Some("cover") => {
                out.insert("keep".into(), json!("cover"));
                if let Some(n) = num(get(r, "keep"), 4.0, 256.0).filter(|n| *n != 0.0) {
                    out.insert("keep_n".into(), js::num(js::round(n)));
                }
                if !truthy(plan.get("skills")) {
                    problems.push(format!("{name}: keeping every skill covered needs a plan with a skills list; start from one of the Forge's plans."));
                }
            }
            _ => match num(get(r, "keep"), 4.0, 256.0).filter(|n| *n != 0.0) {
                None => problems.push(format!("{name}: how many experts to keep in each layer?")),
                Some(n) => {
                    out.insert("keep".into(), js::num(js::round(n)));
                }
            },
        }
        folded |= crate::forge_ways::fold_rung(r, &mut out);
        rungs.push(out);
    }
    // Lightsmith: a run that only trains the whole model (train_teacher) makes no cut models.
    let train_on = get(form, "train").and_then(|t| get(t, "on")) == Some(&json!(true));
    if rungs.is_empty() && !train_on {
        problems.push("Add at least one brain to make.".into());
    }
    let lic = |x: Option<&Value>| js::slice(&js::string_or_empty(x).chars().filter(|c| js::word(*c) || matches!(c, '.' | '+' | '-')).collect::<String>(), 60);
    let clean_path = |p: Option<&Value>| {
        let v: String = js::string_or_empty(p).chars().filter(|c| !matches!(c, '\r' | '\n' | '\0')).collect();
        let v = js::slice(js::trim(&v), 400);
        let b = v.as_bytes();
        let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
        if !v.is_empty() && (js::is_abs(&v) || drive) {
            v
        } else {
            String::new()
        }
    };
    let ok_link = |u: Option<&Value>| {
        let s = js::string_or_empty(u);
        let host_end = s.strip_prefix("https://").map(|rest| rest.find('/').unwrap_or(rest.len()));
        let ok = s.strip_prefix("https://").zip(host_end).is_some_and(|(rest, h)| h > 0 && rest[..h].chars().all(|c| js::word(c) || c == '.' || c == '-') && !rest[h..].chars().any(|c| js::is_js_space(c) || matches!(c, '"' | '\'' | '<' | '>')));
        ok && js::len16(&js::string(u)) <= 400
    };
    let brain_v = form.get("brain");
    let brain = if truthy(brain_v) { brain_v.unwrap().clone() } else { json!({}) };
    let src = get(&brain, "source").filter(|v| truthy(Some(v))).cloned();
    let pick = get(&brain, "pick").cloned();
    let not_cover = |rungs: &[Map<String, Value>]| rungs.iter().any(|x| x.get("keep") != Some(&json!("cover")));
    plan.shift_remove("teacher_local");
    let drop = |plan: &mut Map<String, Value>, ks: &[&str]| {
        for k in ks {
            plan.shift_remove(*k);
        }
    };
    if brain_v.is_none() {
        // No chooser sent (another Lab page handing over a plan): the Forge plan's own teacher stays.
    } else if !truthy(pick.as_ref()) {
        problems.push("Choose the brain to start from.".into());
    } else if js::string(pick.as_ref()).starts_with("forge:") {
        let rest = match pick.as_ref().unwrap() {
            Value::String(s) => json!(s.chars().skip(6).collect::<String>()),
            Value::Array(a) => Value::Array(a.iter().skip(6).cloned().collect()),
            _ => return Err("brain.pick.slice is not a function".into()),
        };
        let name = word(Some(&rest), 40);
        if name.is_empty() {
            problems.push("Choose the brain to start from.".into());
        } else {
            plan.insert("teacher_model".into(), json!(format!("bobs/{name}/model")));
            drop(&mut plan, &["train_teacher", "publish"]);
            notes.push(format!("{name} was made by the Forge, so its full-size weights are already on the Forge's drive."));
        }
    } else if pick == Some(json!("source")) {
        match &src {
            None => problems.push("Say where the brain is: paste its name, path or link.".into()),
            Some(src) => match get(src, "kind").and_then(Value::as_str) {
                Some("hf") => {
                    let unchecked = truthy(get(src, "unchecked"));
                    if unchecked {
                        problems.push("Press Look it up on the Hugging Face brain first, so the Lab can read its card.".into());
                    }
                    let r = if unchecked {
                        None
                    } else {
                        let input = if truthy(get(src, "revision")) { format!("hf:{}@{}", js::string(get(src, "repo")), js::string(get(src, "revision"))) } else { js::string_or_empty(get(src, "repo")) };
                        parse_hf_ref(&input, "model")?
                    };
                    if !unchecked && r.as_ref().is_none_or(|r| r["kind"] != "model") {
                        problems.push("The Hugging Face brain isn't a name the Lab can read. Look it up again.".into());
                    }
                    if let Some(r) = r {
                        let repo = r["repo"].as_str().unwrap_or("").to_string();
                        plan.insert("teacher".into(), json!(repo));
                        if r["revision"] != "" {
                            plan.insert("teacher_revision".into(), r["revision"].clone());
                        } else {
                            plan.shift_remove("teacher_revision");
                        }
                        drop(&mut plan, &["teacher_model", "teacher_gguf", "train_teacher", "publish"]);
                        let l = lic(get(src, "license"));
                        plan.insert("teacher_license".into(), json!(if l.is_empty() { "none".into() } else { l }));
                        if get(src, "moe") == Some(&json!(false)) {
                            problems.push(format!("{repo} isn't a mixture of experts, so it can't be cut by experts."));
                        }
                        if not_cover(&rungs) {
                            problems.push(format!("{repo}'s experts haven't been counted yet. For each brain, pick \"Keep every skill covered\": the Forge counts its experts on the rented card first, then cuts."));
                        }
                        if plan.get("teacher_license") == Some(&json!("none")) {
                            notes.push(format!("{repo} has no licence on its card, so there's no clear right to share what you make from it: keep it private."));
                        }
                    }
                }
                Some("local") => {
                    let p = clean_path(get(src, "value"));
                    if p.is_empty() {
                        problems.push("The brain's path has to be a full path on this replicant matrix, like C:\\brains\\my-brain on Windows or /home/you/brains/my-brain on Mac and Linux.".into());
                    } else if p.to_ascii_lowercase().ends_with(".gguf") {
                        problems.push("That is a running file (GGUF). The Forge needs the full-size weights (a folder of safetensors) to teach or cut a brain.".into());
                    } else {
                        plan.insert("teacher_local".into(), json!(p));
                        drop(&mut plan, &["teacher_model", "train_teacher", "publish"]);
                        if not_cover(&rungs) {
                            problems.push("A brain from this replicant matrix hasn't been counted yet. For each brain, pick \"Keep every skill covered\".".into());
                        }
                        notes.push("A brain from this replicant matrix is uploaded to the rented card before the run. The Forge can't take one yet, so this plan can be saved but not started until the Forge update.".into());
                    }
                }
                Some("link") => {
                    if !ok_link(get(src, "value")) {
                        problems.push("A brain at a link needs a full https link.".into());
                    } else {
                        plan.insert("teacher_url".into(), json!(js::string(get(src, "value"))));
                        drop(&mut plan, &["teacher_model", "train_teacher", "publish"]);
                        notes.push("The Forge can't fetch a brain from a plain link yet, so this plan can be saved but not started until the Forge update.".into());
                        if not_cover(&rungs) {
                            problems.push("A brain from a link hasn't been counted yet. For each brain, pick \"Keep every skill covered\".".into());
                        }
                    }
                }
                _ => problems.push("Say where the brain is.".into()),
            },
        }
    } else {
        problems.push("Choose the brain to start from.".into());
    }
    if pick != Some(json!("source")) || src.as_ref().and_then(|s| get(s, "kind")) != Some(&json!("link")) {
        plan.shift_remove("teacher_url");
    }
    // Lightsmith: "Train the whole model first" (lab_train.rs), every expert included when asked. Nothing changes
    // unless it is ticked.
    plan.shift_remove("train_teacher");
    let teach_hours = {
        let est = rented_estimate(0.0, 1, true, false);
        est["parts"].as_array().and_then(|p| p.iter().find(|p| p["what"].as_str().is_some_and(|w| w.starts_with("Teach it back")))).map(|p| js::number(p.get("hours"))).filter(|h| *h != 0.0 && !h.is_nan()).unwrap_or(2.5)
    };
    let teacher = crate::lab_train::teacher_of(form, &plan);
    let train_hours = crate::lab_train::to_plan(form.get("train"), &teacher, teach_hours, support, &mut plan, &mut problems, &mut notes);
    // Lessons: the Lab's own sets go as folders the Forge uploads; sets from elsewhere go to the importer first.
    let own: Vec<&Set> = get(form, "lessonSets").and_then(Value::as_array).map(|a| a.iter().filter_map(|id| id.as_str().and_then(|id| sets.iter().find(|x| x.id == id))).collect()).unwrap_or_default();
    for x in &own {
        let name = js::string(Some(&x.name));
        if x.picked == 0.0 {
            problems.push(format!("{name}: every part is ticked off, so no lessons are left. Tick at least one category, source and way of thinking."));
        } else if x.total.is_finite() && x.picked < x.total {
            notes.push(format!("{name}: {} of {} lessons picked.", js::num_text(x.picked), js::num_text(x.total)));
        }
        if !x.path_name.is_empty() {
            notes.push(format!("{name}: its lessons that show their thinking are tagged \"Think: {}\", so the brain thinks that way when a chat asks for it.", x.path_name));
        }
        if x.private_only {
            notes.push(format!("{name} came with no licence, so there's no clear right to share what you make from it: keep it private."));
        }
    }
    let mut extra: Vec<Value> = get(base, "extra_lessons").and_then(Value::as_array).cloned().unwrap_or_default();
    extra.extend(own.iter().map(|x| json!(js::ps(&js::resolve(&x.dir)))));
    if !extra.is_empty() {
        plan.insert("extra_lessons".into(), Value::Array(unique(extra)));
    } else {
        plan.shift_remove("extra_lessons");
    }
    let mut imports: Vec<Value> = vec![];
    for x in get(form, "lessons").and_then(Value::as_array).map(|a| a.iter().take(8).cloned().collect::<Vec<_>>()).unwrap_or_default() {
        if imports.len() >= 4 {
            problems.push("One run can add at most four lesson sets from elsewhere.".into());
            break;
        }
        if !truthy(Some(&x)) {
            continue;
        }
        match get(&x, "kind").and_then(Value::as_str) {
            Some("hf") => {
                if truthy(get(&x, "unchecked")) {
                    problems.push("Press Look it up on each lesson set from Hugging Face first.".into());
                    continue;
                }
                let refs = format!(
                    "hf:datasets/{}{}{}",
                    js::string_or_empty(get(&x, "repo")),
                    if truthy(get(&x, "file")) { format!(":{}", js::string(get(&x, "file"))) } else { String::new() },
                    if truthy(get(&x, "revision")) { format!("@{}", js::string(get(&x, "revision"))) } else { String::new() }
                );
                let Some(r) = parse_hf_ref(&refs, "model")?.filter(|r| r["kind"] == "dataset") else {
                    problems.push("One lesson set from Hugging Face isn't a name the Lab can read.".into());
                    continue;
                };
                let mut o = Map::new();
                o.insert("repo".into(), r["repo"].clone());
                if r["file"] != "" {
                    o.insert("file".into(), r["file"].clone());
                }
                if r["revision"] != "" {
                    o.insert("revision".into(), r["revision"].clone());
                }
                let l = lic(get(&x, "license"));
                o.insert("license".into(), json!(if l.is_empty() { "none".to_string() } else { l.clone() }));
                if l.is_empty() {
                    o.insert("private_only".into(), json!(true));
                }
                imports.push(Value::Object(o));
            }
            Some("local") => {
                let p = clean_path(get(&x, "value"));
                if p.is_empty() {
                    problems.push("A lesson file here needs its full path, like C:\\lessons\\mine.jsonl.".into());
                    continue;
                }
                let low = p.to_ascii_lowercase();
                if ![".jsonl", ".json", ".csv", ".parquet"].iter().any(|e| low.ends_with(e)) && !ext_name(&p).is_empty() {
                    problems.push(format!("{}: the Forge reads .jsonl, .json, .csv and .parquet lesson files, or a folder of them.", base_name(&p)));
                    continue;
                }
                imports.push(json!({ "path": p, "license": "none", "private_only": true }));
            }
            Some("link") => {
                if !ok_link(get(&x, "value")) {
                    problems.push("A lesson set at a link needs a full https link to the file.".into());
                    continue;
                }
                imports.push(json!({ "url": js::string(get(&x, "value")), "license": "none", "private_only": true }));
            }
            _ => {}
        }
    }
    if !imports.is_empty() {
        notes.push("New lessons change what the teacher scores, so its scoring pass starts over and takes longer.".into());
        if imports.iter().any(|l| truthy(get(l, "private_only"))) {
            notes.push("A lesson set with no licence on its card gives no clear right to share what you make from it: keep it private. The set itself is never uploaded anywhere.".into());
        }
        plan.insert("hf_lessons".into(), Value::Array(imports));
    } else {
        plan.shift_remove("hf_lessons");
    }
    if !own.is_empty() {
        let n = own.len();
        notes.push(format!("{n} lesson set{} from the Lab go{} up to the card with the plan's own lessons.", if n == 1 { "" } else { "s" }, if n == 1 { "es" } else { "" }));
    }
    // plan.rungs = rungs (the hours are added to each below, as Node's objects are shared).
    plan.insert("rungs".into(), json!([]));
    let mut strong = vec![];
    for s in get(form, "strong").and_then(Value::as_array).cloned().unwrap_or_default() {
        let w = word(Some(&s), 20);
        let skills = plan.get("skills").cloned();
        if truthy(skills.as_ref()) && has_in(skills.as_ref().unwrap(), &w)? {
            strong.push(w);
        }
    }
    if !strong.is_empty() {
        plan.insert("strong".into(), json!(strong));
        plan.insert("strong_cover".into(), json!(0.99));
    } else {
        drop(&mut plan, &["strong", "strong_cover"]);
    }
    let quants: Vec<String> = match get(form, "quants") {
        Some(Value::Array(a)) => a.iter().filter_map(|q| q.as_str()).filter(|q| QUANTS.contains(q)).map(String::from).collect(),
        _ => vec!["Q4_K_M".into()],
    };
    let quants = if quants.is_empty() { vec!["Q4_K_M".to_string()] } else { quants };
    plan.insert("quants".into(), json!(quants.join(",")));
    // How the cut judges the experts (pod/run.sh "score"): REAP or REAP mass, else the pick counts as before.
    match get(form, "score").and_then(Value::as_str) {
        Some(sc @ ("reap" | "mass")) => {
            plan.insert("score".into(), json!(sc));
            notes.push("The experts are judged by REAP: the counting passes also measure what each expert writes, so they take about twice as long on the card.".into());
        }
        Some(_) => {
            plan.shift_remove("score");
        }
        // No answer sent (an older page): the base plan's own way stays.
        None => {}
    }
    let heal = form.get("heal");
    let experts = js::str_in(field(heal, "experts"), &["lora", "full", "frozen"]).unwrap_or("lora").to_string();
    let epochs = num_or(field(heal, "epochs"), 0.25, 3.0, 1.0);
    for r in rungs.iter_mut() {
        let e = match r.get("keep") {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            _ => match r.get("keep_n") {
                x if truthy(x) => js::number(x),
                _ => 208.0,
            },
        };
        let est = rented_estimate(e, quants.len(), true, false);
        let teach = est["parts"].as_array().and_then(|p| p.iter().find(|p| p["what"].as_str().is_some_and(|w| w.starts_with("Teach it back")))).map(|p| js::number(p.get("hours"))).filter(|h| *h != 0.0 && !h.is_nan()).unwrap_or(2.5);
        let h = num_or(field(heal, "hours"), 0.5, 48.0, 0.0).max((teach * epochs * 1.33 * 2.0).ceil() / 2.0);
        r.insert("hours".into(), js::num(h));
    }
    let mut heal_o = Map::new();
    heal_o.insert("experts".into(), json!(experts));
    heal_o.insert("epochs".into(), js::num(epochs));
    plan.insert("heal".into(), Value::Object(heal_o));
    // What to teach, and the way of thinking.
    let t = &tables()["thinking"];
    let asked = shares(form.get("teach"), &ids(&t["teach"]));
    let asked_of = |k: &str| asked.iter().find(|(x, _)| x == k).map(|(_, v)| *v);
    let teach: Vec<(String, f64)> = ["thinking", "voice"].iter().filter_map(|k| asked_of(k).map(|v| (k.to_string(), v))).collect();
    if !teach.is_empty() {
        plan.insert("teach".into(), obj_of(&teach));
    } else {
        plan.shift_remove("teach");
    }
    let mut jobs: Vec<(String, f64)> = vec![];
    for (k, list) in tables()["forge"]["teachJobs"].as_object().unwrap() {
        let Some(a) = asked_of(k) else { continue };
        let list = ids(list);
        for j in &list {
            let add = a / list.len() as f64;
            match jobs.iter_mut().find(|(x, _)| x == j) {
                Some(e) => e.1 += add,
                None => jobs.push((j.clone(), add)),
            }
        }
    }
    let jw = norm(&jobs);
    if !jw.is_empty() {
        plan.insert("jobs".into(), obj_of(&jw));
    } else {
        plan.shift_remove("jobs");
    }
    let th_v = form.get("thinking");
    let th = if truthy(th_v) { th_v.unwrap().clone() } else { json!({}) };
    let mut paths: Vec<(String, String, f64)> = vec![];
    for x in get(&th, "paths").and_then(Value::as_array).map(|a| a.iter().take(12).cloned().collect::<Vec<_>>()).unwrap_or_default() {
        if x.is_null() {
            return Err(type_error_null("name"));
        }
        let name = js::string_or_empty(get(&x, "name"));
        let share = js::round(num_or(get(&x, "share"), 0.0, 100.0, 0.0));
        if let Some(p) = t["paths"].as_array().unwrap().iter().find(|p| p["name"] == name.as_str()) {
            if share > 0.0 {
                paths.push((p["name"].as_str().unwrap().into(), p["style"].as_str().unwrap_or("").into(), share));
            }
        }
    }
    let own_path = js::slice(js::trim(&squash_breaks(&js::string_or_empty(get(&th, "own")))), 200);
    let own_share = js::round(num_or(get(&th, "ownShare"), 0.0, 100.0, 0.0));
    if !own_path.is_empty() && own_share != 0.0 {
        paths.push(("Your own path".into(), own_path, own_share));
    }
    let n = norm(&paths.iter().enumerate().map(|(i, x)| (i.to_string(), x.2)).collect::<Vec<_>>());
    for (i, x) in paths.iter_mut().enumerate() {
        x.2 = n.iter().find(|(k, _)| *k == i.to_string()).map(|(_, v)| *v).unwrap_or(0.0);
    }
    paths.retain(|x| x.2 != 0.0);
    let mut pers: Vec<(String, Value)> = vec![];
    for row in ["alignment", "rules", "mood"] {
        let v = shares(field(get(&th, "personality"), row), &ids(&t["personality"][row]));
        let nv = norm(&v);
        if !nv.is_empty() {
            pers.push((row.into(), obj_of(&nv)));
        }
    }
    if teach.iter().any(|(k, _)| k == "thinking") && paths.is_empty() && pers.is_empty() {
        problems.push("Thinking is ticked under What to teach: pick at least one thought path or personality.".into());
    }
    if !paths.is_empty() || !pers.is_empty() {
        let mode = js::str_in(get(&th, "mode"), &["blend", "switch", "both"]).unwrap_or("blend").to_string();
        let mut o = Map::new();
        o.insert("mode".into(), json!(mode));
        o.insert("paths".into(), Value::Array(paths.iter().map(|(n, s, sh)| json!({ "name": n, "style": s, "share": js::num(*sh) })).collect()));
        if !pers.is_empty() {
            o.insert("personality".into(), Value::Object(pers.iter().cloned().collect()));
        }
        plan.insert("thinking".into(), Value::Object(o));
        if mode != "switch" {
            let mut by_name: Vec<(String, f64)> = vec![];
            for (n, _, sh) in &paths {
                match by_name.iter_mut().find(|(k, _)| k == n) {
                    Some(e) => e.1 = *sh,
                    None => by_name.push((n.clone(), *sh)),
                }
            }
            let hi = |n: &str| by_name.iter().find(|(k, _)| k == n).is_some_and(|(_, v)| *v > 30.0);
            for c in t["clashes"].as_array().unwrap() {
                for a in ids(&c[0]).iter().filter(|a| hi(a)) {
                    for b in ids(&c[1]).iter().filter(|b| hi(b)) {
                        notes.push(format!("{a} and {b} pull against each other when both are above 30% in a blend. Lower one, or teach them as a switch."));
                    }
                }
            }
            if pers.iter().any(|(k, v)| k == "mood" && v.as_object().is_some_and(|o| o.len() > 1)) {
                notes.push("Moods mixed in a blend just sound confused. Teach them as a switch.".into());
            }
        }
    } else {
        plan.shift_remove("thinking");
    }
    let learn = js::str_in(field(heal, "learn"), &["answer", "thinking", "both"]).unwrap_or("answer");
    if learn != "answer" {
        let h = plan.get_mut("heal").unwrap().as_object_mut().unwrap();
        h.insert("learn".into(), json!(learn));
        h.insert("thinking_weight".into(), js::num(num_or(field(heal, "thinking_weight"), 0.05, 2.0, 0.5)));
    }
    if field(heal, "odds_cover") == Some(&json!("both")) {
        plan.get_mut("heal").unwrap().as_object_mut().unwrap().insert("odds_cover".into(), json!("both"));
        notes.push("The teacher scores the thinking too: that pass takes much longer, fewer lessons fit in its time box, and saved teacher scores from earlier runs can't be reused, so it starts over.".into());
    }
    let ways_v = form.get("ways");
    let ways = if truthy(ways_v) { ways_v.unwrap().clone() } else { json!({}) };
    ways_to_plan(&ways, &mut plan, &mut problems, &mut notes, pairs, &rungs);
    crate::forge_ways::ways_to_plan(form, folded, &js::string_or_empty(pick.as_ref()), &mut plan, &mut problems, &mut notes);
    let grpo = plan.get("grpo").and_then(|g| g.get("hours")).map(|h| js::number(Some(h)));
    let rung_hours: f64 = rungs.iter().fold(0.0, |a, r| a + js::number(r.get("hours")));
    let hours = js::round(rung_hours + train_hours + 1.5 + grpo.map_or(0.0, |g| g * rungs.len() as f64));
    plan.insert("rungs".into(), Value::Array(rungs.into_iter().map(Value::Object).collect()));
    let hm = num_or(get(form, "hours_max"), 0.0, 72.0, 0.0);
    let dm = num_or(get(form, "dollars_max"), 0.0, 500.0, 0.0);
    plan.insert("hours_max".into(), js::num(hm));
    plan.insert("dollars_max".into(), js::num(dm));
    if hm == 0.0 || dm == 0.0 {
        notes.push("The caps are 0, so this plan can be saved and read but never started. Type the hours and dollars you'll allow before a run.".into());
    } else if hm < hours {
        problems.push(format!("The time cap is {} hours, but the teaching back alone needs about {}. Raise the cap, or make fewer brains in one run.", js::num_text(hm), js::num_text(hours)));
    }
    let note = match get(form, "note").filter(|n| truthy(Some(n))) {
        Some(n) => format!(": {}", js::slice(&squash_breaks(&js::string(Some(n))), 300)),
        None => String::new(),
    };
    plan.insert("note".into(), json!(format!("Written in Bob's Computer Science Lab{note}.")));
    let mut plan = Value::Object(plan);
    js::normalize(&mut plan);
    Ok(Made { plan, problems, notes, hours })
}

/// `.replace(/[\r\n]+/g, ' ')`.
fn squash_breaks(s: &str) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !run {
                out.push(' ');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out
}

/// lab-forge.js waysToPlan: the training protocol's rented steps, each off unless picked.
fn ways_to_plan(w: &Value, plan: &mut Map<String, Value>, problems: &mut Vec<String>, notes: &mut Vec<String>, pairs: &[Pairs], rungs: &[Map<String, Value>]) {
    for k in ["pref", "grpo", "targets", "surgery"] {
        plan.shift_remove(k);
    }
    if let Some(Value::Object(h)) = plan.get_mut("heal") {
        h.shift_remove("pref");
        h.shift_remove("onpolicy");
    }
    let heal_add = |plan: &mut Map<String, Value>, k: &str, v: Value| {
        let mut h = js::spread(plan.get("heal"));
        h.insert(k.into(), v);
        plan.insert("heal".into(), Value::Object(h));
    };
    if let Some(kind) = js::str_in(get(w, "pref"), &["orpo", "dpo", "kto"]) {
        let want = js::string_or_empty(get(w, "pairs"));
        match pairs.iter().find(|x| x.id == want) {
            None => problems.push("Right-vs-wrong pairs: pick the pairs to learn from (make them on this page first, under The training protocol).".into()),
            Some(ps) => {
                plan.insert("pref".into(), json!(js::ps(&js::resolve(&ps.path))));
                heal_add(plan, "pref", json!({ "kind": kind }));
                if kind != "kto" && ps.pairs == 0.0 {
                    problems.push(format!("{} has no pairs, only marked answers. Pick KTO, which learns from those, or make pairs from a set with wrong answers kept.", ps.id));
                }
                notes.push(format!(
                    "{} on {} ({} pairs, {} marked answers).{} The held-out chats are measured, never learned.",
                    kind.to_uppercase(),
                    ps.id,
                    js::num_text(ps.pairs),
                    js::num_text(ps.marked),
                    if kind == "orpo" { " It mixes into the teaching back, with no second brain." } else { " A short pass after the teaching back." }
                ));
            }
        }
    }
    let op = match js::number(get(w, "onpolicy")) {
        x if x.is_nan() => 0.0,
        x => x,
    };
    if op > 0.0 {
        if op > 50.0 {
            problems.push("On-policy teaching: at most 50% of the lessons.".into());
        } else {
            heal_add(plan, "onpolicy", json!({ "frac": js::num(js::round(op) / 100.0) }));
            notes.push("On-policy teaching needs the teacher on the same card as the small Bob, so it suits brains of 20 GB and under on the usual card.".into());
        }
    }
    if get(w, "grpo") == Some(&json!(true)) {
        let h = js::number(get(w, "grpoHours"));
        plan.insert("grpo".into(), json!({ "hours": js::num(if h.is_finite() && (0.25..=6.0).contains(&h) { h } else { 1.5 }) }));
        notes.push("Reward pass on tool calls: kept for a brain only if its held-out grade is no worse and no target drops. It adds its hours to each brain.".into());
    }
    let mut targets: Vec<(String, Vec<String>, f64)> = vec![];
    for t in get(w, "targets").and_then(Value::as_array).map(|a| a.iter().take(8).cloned().collect::<Vec<_>>()).unwrap_or_default() {
        let name = js::slice(&js::string_or_empty(get(&t, "name")).chars().filter(|c| js::word(*c) || *c == '-').collect::<String>(), 24);
        let jobs: Vec<String> = js::string_or_empty(get(&t, "jobs")).split(',').map(|x| js::trim(x).chars().filter(|c| js::word(*c) || matches!(c, '.' | '-')).collect::<String>()).filter(|x| !x.is_empty()).take(40).collect();
        let weight = js::number(get(&t, "weight"));
        if name.is_empty() && jobs.is_empty() {
            continue;
        }
        if name.is_empty() || jobs.is_empty() {
            problems.push("Each target needs a name and at least one kind of lesson (job).".into());
            continue;
        }
        if !(0.0..=5.0).contains(&weight) {
            problems.push(format!("Target {name}: a weight from 0 to 5."));
            continue;
        }
        for j in &jobs {
            if let Some(other) = targets.iter().find(|(_, js, _)| js.contains(j)) {
                problems.push(format!("{j} is in two targets ({} and {name}). Each kind of lesson belongs to one.", other.0));
            }
        }
        match targets.iter_mut().find(|(n, _, _)| *n == name) {
            Some(e) => {
                e.1 = jobs;
                e.2 = weight;
            }
            None => targets.push((name, jobs, weight)),
        }
    }
    if !targets.is_empty() {
        let n = targets.len();
        plan.insert("targets".into(), Value::Object(targets.into_iter().map(|(n, j, w)| (n, json!({ "jobs": j, "weight": js::num(w) }))).collect()));
        notes.push(format!("{n} targets, each with its own weight and its own grade in every report."));
    }
    let sx = js::trim(&js::string_or_empty(get(w, "surgery"))).to_string();
    if !sx.is_empty() {
        let edits = serde_json::from_str::<Value>(&sx).ok().map(|mut j| {
            js::normalize(&mut j);
            j
        });
        let edits = match edits {
            Some(Value::Array(a)) => Some(Value::Array(a)),
            Some(Value::Null) | None => {
                problems.push("Surgery edits: that isn't readable JSON. Paste the edits list, like [{\"layer\": 12, \"expert\": 37, \"scale\": 0.8}].".into());
                None
            }
            Some(o) => get(&o, "edits").cloned(),
        };
        if let Some(Value::Array(edits)) = edits {
            let ok: Vec<&Value> = edits
                .iter()
                .take(64)
                .filter(|e| {
                    let scale = js::number(get(e, "scale"));
                    js::int_of(get(e, "layer")).is_some_and(|l| l >= 0.0)
                        && (0.0..=8.0).contains(&scale)
                        && (js::is_integer(get(e, "head")) || js::is_integer(get(e, "expert")) || get(e, "expert") == Some(&json!("shared")))
                        && (get(e, "neuron").is_none() || js::is_integer(get(e, "neuron")))
                })
                .collect();
            if ok.len() != edits.len() {
                problems.push("Surgery edits: each needs a layer, an expert (a number or \"shared\") or a head, an optional neuron, and a scale from 0 to 8.".into());
            } else if !ok.is_empty() {
                let list: Vec<Value> = ok
                    .iter()
                    .map(|e| {
                        let mut o = Map::new();
                        o.insert("layer".into(), e["layer"].clone());
                        if js::is_integer(get(e, "head")) {
                            o.insert("head".into(), e["head"].clone());
                        } else {
                            o.insert("expert".into(), e["expert"].clone());
                        }
                        if let Some(n) = get(e, "neuron") {
                            o.insert("neuron".into(), n.clone());
                        }
                        o.insert("scale".into(), js::num(js::number(get(e, "scale"))));
                        Value::Object(o)
                    })
                    .collect();
                let n = list.len();
                plan.insert("surgery".into(), json!({ "edits": list }));
                let names: Vec<String> = rungs.iter().map(|r| js::string(r.get("name"))).collect();
                let names = if names.is_empty() { "none yet".to_string() } else { names.join(", ") };
                notes.push(format!("{n} surgery edit{} will be baked into every brain this run makes ({names}). Bake only edits a sweep showed help and hurt nothing; pressing Start is your go.", if n == 1 { "" } else { "s" }));
            }
        }
    }
}

/// lab-forge-jobs.js forgePlan: the plan from the form, with the Forge's own plan as its base.
pub fn forge_plan(cfg: &Value, m: &Machine, form: &Value) -> Result<Made, String> {
    if form.is_null() {
        return Err(type_error_null("base"));
    }
    let dir = forge_dir(cfg, m);
    if dir.is_empty() {
        return Err("The Forge isn't next to this copy of Bob. It lives in the model-lab folder of Bob's source.".into());
    }
    let id: String = js::string_or_empty(get(form, "base")).chars().filter(|c| js::word(*c) || matches!(c, '.' | '-')).collect();
    let base = if id.is_empty() { None } else { js::read_json_strict(&Path::new(&dir).join("forge").join("plans").join(format!("{id}.json"))).filter(|b| truthy(Some(b))) };
    if !id.is_empty() && base.is_none() {
        return Err("That Forge plan isn't there any more.".into());
    }
    let picks = get(form, "lessonParts").filter(|v| truthy(Some(v)) && (v.is_object() || v.is_array())).cloned().unwrap_or(json!({}));
    let ticked: Vec<Value> = get(form, "lessonSets").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut sets = vec![];
    for x in lesson_sets(cfg) {
        let id = x["id"].as_str().unwrap_or("").to_string();
        let dir = PathBuf::from(js::string(get(&x, "file"))).parent().map(Path::to_path_buf).unwrap_or_default();
        let count = js::number(get(&x, "count"));
        let mut one = Set { id: id.clone(), name: x["name"].clone(), dir: dir.clone(), total: count, picked: count, private_only: get(&x, "added") == Some(&json!(true)) && !truthy(get(&x, "license")), path_name: String::new() };
        let pick = get(&picks, &id);
        if ticked.contains(&json!(id)) && truthy(pick) && (pick.unwrap().is_object() || pick.unwrap().is_array()) {
            let pick = pick.unwrap();
            let arr = |k: &str| -> Vec<String> { get(pick, k).and_then(Value::as_array).map(|a| a.iter().take(200).map(|v| js::string(Some(v))).collect()).unwrap_or_default() };
            let path_name = js::string_or_empty(get(pick, "pathName"));
            let (out, n) = library::pick_lessons(&dir, &arr("offCategories"), &arr("offSources"), &arr("offThinking"), &path_name)?;
            one.picked = n as f64;
            one.path_name = if out.is_some() { js::trim(&path_name).to_string() } else { String::new() };
            if let Some(o) = out {
                one.dir = o;
            }
        }
        sets.push(one);
    }
    let keep = keep_files(cfg)?;
    let mut made = make_forge_plan(form, &base.unwrap_or(json!({})), &keep, &sets, &protocol_pairs(cfg), &crate::lab_train::support(&dir))?;
    // Lightsmith's guards (lab_filter.rs): a ticked set marked never train, or holding held-out test jobs, isn't taught.
    for x in lesson_sets(cfg).iter().filter(|x| ticked.contains(&x["id"])) {
        made.problems.extend(crate::lab_filter::train_problems(cfg, &js::string(get(x, "name")), Path::new(&js::string(get(x, "file")))));
    }
    Ok(made)
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn not_local() -> Reply {
    Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.")
}

/// `b.form`, undefined as {} (the default in forgePlan).
fn form_of(c: &Call) -> Value {
    body(c).get("form").cloned().unwrap_or(json!({}))
}

/// POST /api/lab/forge/plan: the plan as text, with its problems, notes and hours.
pub fn post_plan(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    match forge_plan(&cfg, &b.machine, &form_of(c)) {
        Ok(r) => {
            let mut o = json!({ "problems": r.problems, "notes": r.notes, "hours": js::num(r.hours), "text": crate::saving::spaced(&r.plan, 1) });
            // Lightsmith: training the whole model shows its family, readiness and cards (lab_train.rs).
            if let Some(t) = crate::lab_train::check_view(&r.plan, &crate::lab_train::support(&forge_dir(&cfg, &b.machine))) {
                o["train"] = t;
            }
            Reply::ok(o)
        }
        Err(e) => Reply::err(400, &e),
    }
}

/// POST /api/lab/forge/save: lab-forge-jobs.js saveForgePlan, into <lab>/forge-plans/<slug of its run>.json.
pub fn post_save(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let r = match forge_plan(&cfg, &b.machine, &form_of(c)) {
        Ok(r) => r,
        Err(e) => return Reply::err(400, &e),
    };
    if let Some(p) = r.problems.first() {
        return Reply::err(400, p);
    }
    let name = format!("{}.json", crate::place::slug_of(&js::string_or_empty(r.plan.get("run"))));
    let file = lab_dir(&cfg).join("forge-plans").join(&name);
    if let Err(e) = write_json(&file, &r.plan) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "file": name }))
}

/// lab-measure.js writeJson: one space, through <file>.part.
pub fn write_json(file: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = PathBuf::from(format!("{}.part", file.display()));
    std::fs::write(&part, crate::saving::spaced(v, 1))?;
    std::fs::rename(&part, file)
}

/// POST /api/lab/forge/allow: lab.js allowForge, "Let the Lab start Forge runs".
pub fn post_allow(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let on = get(&body(c), "on") == Some(&json!(true));
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&json!({ "labForgeStart": on })) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "allowed": on }))
}

/// lab-forge.js onDrive: what the Forge says is on its drive.
pub fn on_drive(dir: &str) -> Vec<String> {
    js::read_json_strict(&Path::new(dir).join("out").join("forge").join("drive.json")).and_then(|j| get(&j, "models").and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(Some(x))).collect())).unwrap_or_default()
}

/// lab-forge.js forgeStartProblems.
#[allow(clippy::too_many_arguments)]
pub fn forge_start_problems(plan: Option<&Value>, allowed: bool, has_key: bool, shown: (Option<&Value>, Option<&Value>), running: bool, found: bool, importer: bool, drive: &[String], senses: bool, train_support: &Value) -> Result<Vec<String>, String> {
    let mut p = vec![];
    if !found {
        p.push("The Forge isn't next to this copy of Bob.".to_string());
    }
    if !allowed {
        p.push("Starting Forge runs from the Lab is off. Turn on \"Let the Lab start Forge runs\" first.".into());
    }
    if !has_key {
        p.push(format!("There's no {FORGE_KEY} for the rental service. Settings > Rented brains says how to add it; it stays in your environment, never in Bob's files."));
    }
    if running {
        p.push("A Forge run is already going. One at a time.".into());
    }
    let Some(plan) = plan else {
        p.push("That plan isn't saved.".into());
        return Ok(p);
    };
    let (h, d) = (js::number(get(plan, "hours_max")), js::number(get(plan, "dollars_max")));
    if h.is_nan() || h <= 0.0 || d.is_nan() || d <= 0.0 {
        p.push("This plan's caps are 0. Type the hours and dollars you'll allow and save it again.".into());
    } else if js::number(shown.0) != h || js::number(shown.1) != d {
        p.push("The caps changed since the card was shown. Look at the card again.".into());
    }
    let rungs_ok = match get(plan, "rungs") {
        Some(Value::Array(a)) => {
            let mut ok = true;
            for r in a {
                if r.is_null() {
                    return Err(type_error_null("hours"));
                }
                let hours = js::number(get(r, "hours"));
                if hours.is_nan() || hours <= 0.0 {
                    ok = false;
                    break;
                }
            }
            ok
        }
        _ => false,
    };
    if !rungs_ok {
        p.push("Every brain in the plan needs a time limit; save the plan again from the form.".into());
    }
    if let Some(tm) = get(plan, "teacher_model").filter(|v| truthy(Some(v))) {
        let s = js::string(Some(tm));
        if !drive.contains(&s) {
            let n = s.split('/').nth(1).filter(|x| !x.is_empty()).unwrap_or("that brain");
            p.push(format!("The Forge's record of its drive doesn't show the full weights of {n} there, and a run that starts without them would rent a card and stop at once. Pick another brain, or wait for the Forge to rebuild them."));
        }
    }
    if truthy(get(plan, "teacher_local")) || truthy(get(plan, "teacher_url")) {
        p.push("This plan starts from a brain on this replicant matrix or at a link, and the Forge can't take one of those yet. Pick a brain the Forge made or one on Hugging Face, or wait for the Forge update.".into());
    }
    if get(plan, "hf_lessons").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) && !importer {
        p.push("This plan has lessons from Hugging Face, and the Forge's lesson importer isn't on this replicant matrix yet. Remove them, or wait for the Forge update.".into());
    }
    if truthy(get(plan, "senses")) && !senses {
        p.push("This is a Sharpen plan (eyes or ears), and the Forge can't teach a brain to see or hear yet. It stays saved until the Forge update.".into());
    }
    // Lightsmith: training the whole model waits for the Forge to mark the family (lab_train.rs).
    p.extend(crate::lab_train::start_problems(plan, train_support));
    Ok(p)
}

/// POST /api/lab/forge/card: lab.js forgeCard, what the purchase card shows, read from the saved plan only.
pub fn post_card(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let id = crate::place::slug_of(&js::string_or_empty(get(&body(c), "id")));
    let Some(plan) = js::read_json_strict(&lab_dir(&cfg).join("forge-plans").join(format!("{id}.json"))).filter(|p| truthy(Some(p))) else {
        return Reply::err(400, "That plan isn't saved.");
    };
    let dir = forge_dir(&cfg, &b.machine);
    let running = match forge_live(&cfg) {
        Ok(_) => false,
        Err(r) => return r,
    };
    let found = !dir.is_empty();
    let problems = match forge_start_problems(
        Some(&plan),
        cfg.get("labForgeStart") == Some(&json!(true)),
        has_key(b, &cfg),
        (get(&plan, "hours_max"), get(&plan, "dollars_max")),
        running,
        found,
        found && Path::new(&dir).join("import-lessons.mjs").exists(),
        &if found { on_drive(&dir) } else { vec![] },
        found && Path::new(&dir).join("forge").join("senses.mjs").exists(),
        &crate::lab_train::support(&dir),
    ) {
        Ok(mut p) => {
            p.extend(crate::forge_ways::waiting_problems(&plan, &dir, found));
            p
        }
        Err(e) => return Reply::err(400, &e),
    };
    let brains = match get(&plan, "rungs") {
        x if !truthy(x) => vec![],
        Some(Value::Array(a)) => {
            let mut v = vec![];
            for r in a {
                if r.is_null() {
                    return Reply::err(400, &type_error_null("name"));
                }
                let mut o = Map::new();
                for k in ["name"] {
                    if let Some(x) = get(r, k) {
                        o.insert(k.into(), x.clone());
                    }
                }
                o.insert("nickname".into(), js::or(get(r, "nickname"), &json!("")).clone());
                for k in ["keep", "hours"] {
                    if let Some(x) = get(r, k) {
                        o.insert(k.into(), x.clone());
                    }
                }
                v.push(Value::Object(o));
            }
            v
        }
        _ => return Reply::err(400, "(plan.rungs || []).map is not a function"),
    };
    let volume = match get(&plan, "volume") {
        x if truthy(x) => js::or(field(x, "gb"), &json!(100)).clone(),
        _ => json!(0),
    };
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("brains".into(), json!(brains));
    o.insert("quants".into(), js::or(get(&plan, "quants"), &json!("")).clone());
    o.insert("cards".into(), js::or(get(&plan, "gpus"), &json!([])).clone());
    for (k, src) in [("hours", "hours_max"), ("dollars", "dollars_max")] {
        if let Some(v) = get(&plan, src) {
            o.insert(k.into(), v.clone());
        }
    }
    o.insert("volume".into(), volume);
    // Lightsmith: a plan that trains the whole model shows how, and on how many cards (lab_train.rs).
    if let Some(t) = get(&plan, "train_teacher").filter(|t| t.is_object()) {
        let mut tr = Map::new();
        for k in ["name", "experts", "family", "hours", "cards", "card", "memory_gb"] {
            if let Some(x) = get(t, k) {
                tr.insert(k.into(), x.clone());
            }
        }
        o.insert("train".into(), Value::Object(tr));
    }
    o.insert("problems".into(), json!(problems));
    Reply::ok(Value::Object(o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hugging_face_names_read_as_node_reads_them() {
        let r = parse_hf_ref("hf:datasets/a/b:x/y.jsonl@v1", "model").unwrap().unwrap();
        assert_eq!(r, json!({ "kind": "dataset", "repo": "a/b", "revision": "v1", "file": "x/y.jsonl" }));
        let r = parse_hf_ref("https://huggingface.co/Qwen/Qwen3/tree/main", "model").unwrap().unwrap();
        assert_eq!(r, json!({ "kind": "model", "repo": "Qwen/Qwen3", "revision": "", "file": "" }));
        assert_eq!(parse_hf_ref("hf:a/b:f.jsonl", "model").unwrap(), None); // a file only for a dataset
        assert_eq!(parse_hf_ref("-a/b", "model").unwrap(), None);
        assert_eq!(parse_hf_ref("hf:datasets/a/b:../x.json", "model").unwrap(), None);
        assert!(parse_hf_ref("https://huggingface.co/datasets/a/b/blob/main/%zz.json", "model").is_err());
        assert_eq!(parse_hf_ref("https://huggingface.co/mir2k/x", "model").unwrap(), None);
        assert_eq!(parse_hf_ref("hf:datasets/Timdedid/y", "model").unwrap(), None);
        assert_eq!(parse_hf_ref("a/b?x=1#y/", "model").unwrap().unwrap()["repo"], "a/b");
    }

    #[test]
    fn the_estimate_is_node_s() {
        let e = rented_estimate(208.0, 1, true, false);
        assert_eq!(e["parts"][1], json!({ "what": "Teach it back: one full pass over 27,000 lessons", "hours": 16.2 }));
        assert_eq!(e["hours"], json!([14.5, 21.5]));
        assert_eq!(e["dollars"], json!([73, 108]));
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn the_cut_judges_experts_as_the_form_says() {
        let form = |score: Value| json!({ "rungs": [{ "name": "a", "keep": 96 }, { "name": "b", "from": "a", "keep": 64 }], "score": score });
        let base = json!({ "score": "mass" });
        let made = make_forge_plan(&form(json!("reap")), &base, &[], &[], &[], &json!({})).unwrap();
        assert_eq!(made.plan["score"], "reap");
        assert_eq!(made.plan["rungs"][1]["from"], "a", "the second model is made from the first");
        assert!(made.notes.iter().any(|n| n.starts_with("The experts are judged by REAP")));
        assert!(make_forge_plan(&form(json!("counts")), &base, &[], &[], &[], &json!({})).unwrap().plan.get("score").is_none());
        // An older page sends no answer: the base plan's own way stays.
        let old = json!({ "rungs": [{ "name": "a", "keep": 96 }] });
        assert_eq!(make_forge_plan(&old, &base, &[], &[], &[], &json!({})).unwrap().plan["score"], "mass");
    }

    #[test]
    fn keys_never_show() {
        assert_eq!(scrub("token: abcdefghijklmnop and rpa_ABCDEFGH1"), "[hidden] and [hidden]");
    }
}
