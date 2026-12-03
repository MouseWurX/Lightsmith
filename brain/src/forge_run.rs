// Starting and stopping a Forge run from the Lab, and looking a brain or lesson set up on Hugging Face
// (lab-forge-jobs.js forgeLive, forgeStart, forgeStop; lab-forge.js launchForge, runPodId, runCost; lab-runs.js
// startRun and finishRun for a "forge-plan" run; lab-hf.js hfLookup; lab.js forgeHf).
//
// Group "forge-run", cut-over (off by default): POST /api/lab/forge/start, /stop, /hf. The Forge is Bob's own Node
// script (model-lab/forge/forge.mjs), so it is started with Node (procs.rs node_exe), detached, with the owner's press
// on the purchase card as its "yes"; only the rental key goes to it, and only in its environment. Processes go through
// `Outside` (launch, alive, kill, run_in) and Hugging Face through `Fetch`, so tests pass fakes and never rent, start a
// real Forge or reach the internet.

use crate::forge::{forge_start_problems, has_key, scrub, write_json, FORGE_KEY};
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_pages::forge_dir;
use crate::procs::Launch;
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn not_ported(why: &str) -> Reply {
    Reply::err(501, &format!("Not ported yet: {why}"))
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn live_file(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("forge-live.json")
}

/// lab-forge.js POD_RE: /^[a-z0-9]{6,32}$/i, tested on the value as text.
fn pod_id_ok(s: &str) -> bool {
    (6..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// `rec.pid > 0` and a whole process id: the only ids alive() and process.kill can be asked about.
fn pid_of(v: Option<&Value>) -> Option<u32> {
    let n = js::number(v);
    (n > 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64).then_some(n as u32)
}

/// The text a file's lines end up as for the page: `split(/\r?\n/).filter(Boolean)`.
fn nonblank_lines(t: &str) -> Vec<String> {
    t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty()).map(String::from).collect()
}

// ---------------------------------------------------------------- run records (lab-runs.js)

/// lab-runs.js dropSecrets: key-named fields left out, key-shaped words replaced, all the way down.
pub fn drop_secrets(v: &Value) -> Value {
    static NAME: OnceLock<Regex> = OnceLock::new();
    static SHAPE: OnceLock<Regex> = OnceLock::new();
    let name = NAME.get_or_init(|| Regex::new("(?i)(key|token|secret|pass(word|code)?|auth|cookie|credential)").unwrap());
    let shape = SHAPE.get_or_init(|| Regex::new(r"^(hf_[A-Za-z0-9]{20,}|sk-[A-Za-z0-9_-]{16,}|rpa_[A-Za-z0-9]{16,}|bobsecret\d*:.+|[A-Za-z0-9_-]{40,})$").unwrap());
    match v {
        Value::Array(a) => Value::Array(a.iter().map(drop_secrets).collect()),
        Value::Object(o) => Value::Object(o.iter().filter(|(k, _)| !name.is_match(k)).map(|(k, x)| (k.clone(), drop_secrets(x))).collect()),
        Value::String(s) if shape.is_match(js::trim(s)) => json!("(left out)"),
        x => x.clone(),
    }
}

/// lab-runs.js writeJson: two spaces, through <file>.tmp.
fn write_run(file: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = PathBuf::from(format!("{}.tmp", file.display()));
    std::fs::write(&tmp, crate::saving::spaced(v, 2))?;
    std::fs::rename(&tmp, file)
}

fn run_file(lab: &Path, id: &str) -> PathBuf {
    lab.join("runs").join(id).join("run.json")
}

/// lab-runs.js startRun for a whole Forge plan (RUN_KINDS 'forge-plan': no smoke test, so it starts "running").
pub fn start_run(lab: &Path, settings: &Value, now: f64) -> Option<String> {
    let iso = js::iso_time(now);
    let stamp: String = iso.replace(['-', ':'], "").split('.').next().unwrap_or("").to_string();
    let hex: String = crate::agent::live::random_bytes(3).iter().map(|b| format!("{b:02x}")).collect();
    let id = format!("run-{stamp}-{hex}");
    let rec = json!({
        "id": id, "step": "forge-plan", "name": "Forge plan", "pipeline": "", "pipelineStep": null,
        "bob": crate::catalog::version_label(), "settings": drop_secrets(settings), "inputs": [], "outputs": [], "smoke": null,
        "state": "running", "started": iso, "ended": null, "scores": {}, "cost": null, "message": "",
    });
    write_run(&run_file(lab, &id), &rec).ok().map(|_| id)
}

/// lab-forge.js runCost: about what the run's card cost, from the Forge's pod record (its token is never read out).
pub fn run_cost(dir: &str, run: &str, end_ms: f64) -> Option<Value> {
    let fdir = Path::new(dir).join("out").join("forge");
    let per = (!run.is_empty()).then(|| format!("pod-token-{}.json", run.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c.to_string() } else { "_".repeat(c.len_utf16()) }).collect::<String>()));
    for f in per.into_iter().chain(["pod-token.json".to_string()]) {
        let Some(j) = js::read_json_strict(&fdir.join(&f)) else { continue };
        if j.is_null() {
            continue;
        }
        let or0 = |v: f64| if v.is_nan() { 0.0 } else { v };
        let (price, started) = (or0(js::number(get(&j, "price"))), or0(js::number(get(&j, "started"))));
        if started == 0.0 {
            continue;
        }
        let minutes = js::round((end_ms - started) / 6e4).max(0.0);
        let text = |k: &str| match get(&j, k) {
            x if truthy(x) => js::string(x),
            _ => String::new(),
        };
        return Some(json!({
            "usd": js::num(js::round(price * minutes / 60.0 * 100.0) / 100.0), "perHour": js::num(price), "minutes": js::num(minutes),
            "card": text("gpu"), "dataCenter": text("dataCenter"), "from": "the pod record, about",
        }));
    }
    None
}

/// lab-runs.js finishRun for a forge-plan run (it makes no outputs): the record's end, state, cost and message.
pub fn finish_run(lab: &Path, id: &str, state: &str, cost: Option<Value>, message: &str, now: f64) {
    let f = run_file(lab, id);
    let Some(Value::Object(mut r)) = js::read_json(&f) else { return };
    r.insert("state".into(), json!(state));
    r.insert("outputs".into(), json!([]));
    r.insert("scores".into(), json!({}));
    r.insert("cost".into(), cost.map(|c| drop_secrets(&c)).unwrap_or(Value::Null));
    r.insert("message".into(), json!(message));
    r.insert("ended".into(), json!(js::iso_time(now)));
    let _ = write_run(&f, &Value::Object(r));
}

// ---------------------------------------------------------------- the run the Lab started

/// lab-forge-jobs.js forgeLive: the run the Lab started (lab/forge-live.json), whether its process still runs, and
/// the end of its log. When it has ended while its run record still says running, the record gets its end and cost.
pub fn forge_live(b: &Brain, cfg: &Value) -> Result<Value, Reply> {
    let lr = lab_dir(cfg);
    let Some(rec) = js::read_json_strict(&live_file(cfg)).filter(|r| truthy(Some(r))) else { return Ok(Value::Null) };
    let running = pid_of(get(&rec, "pid")).is_some_and(|p| b.outside.alive(p));
    let log = match get(&rec, "log") {
        Some(Value::String(l)) => Some(l.clone()),
        _ => None,
    };
    let tail: Vec<String> = log.as_deref().and_then(|l| std::fs::read(l).ok()).map(|t| nonblank_lines(&String::from_utf8_lossy(&t))).map(|a| a[a.len().saturating_sub(12)..].iter().map(|x| scrub(x)).collect()).unwrap_or_default();
    if let (Some(Value::String(run)), false) = (get(&rec, "run").filter(|v| truthy(Some(v))), running) {
        if js::read_json(&run_file(&lr, run)).and_then(|r| r.get("state").cloned()) == Some(json!("running")) {
            let end = log.as_deref().and_then(|l| std::fs::metadata(l).ok()).and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or_else(js::now_ms);
            let dir = forge_dir(cfg, &b.machine);
            let state = if truthy(get(&rec, "stopped")) { "stopped" } else if truthy(get(&rec, "failed")) { "failed" } else { "done" };
            let pr = if truthy(get(&rec, "planRun")) { get(&rec, "planRun") } else { get(&rec, "plan") };
            let plan_run = if truthy(pr) { js::string(pr) } else { String::new() };
            let cost = if dir.is_empty() { None } else { run_cost(&dir, &plan_run, end) };
            let message = match get(&rec, "failed") {
                x if truthy(x) => js::string(x),
                _ => String::new(),
            };
            finish_run(&lr, run, state, cost, &message, end);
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
    o.insert("importing".into(), json!(truthy(get(&rec, "importing")) && running));
    o.insert("failed".into(), js::or(get(&rec, "failed"), &json!("")).clone());
    o.insert("podLeft".into(), json!(!running && truthy(get(&rec, "halted")) && truthy(get(&rec, "podLeft"))));
    Ok(Value::Object(o))
}

/// lab.js forgeKeys: the rental key alone, for the Forge's environment. Its value goes nowhere else.
pub fn forge_keys(b: &Brain, cfg: &Value) -> BTreeMap<String, String> {
    let v = crate::rooms::rent_key(cfg, &b.machine, &b.locked_box(), FORGE_KEY);
    if v.is_empty() {
        BTreeMap::new()
    } else {
        BTreeMap::from([(FORGE_KEY.to_string(), v)])
    }
}

/// `{ ...process.env, ...nodeEnv, ...more }`: Bob's own environment with these laid over.
fn env_with(b: &Brain, more: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut e = b.machine.env.clone();
    e.extend(more.iter().map(|(k, v)| (k.clone(), v.clone())));
    e
}

fn node(b: &Brain) -> String {
    crate::procs::node_exe(&b.machine.env, &b.machine.platform)
}

/// lab-forge.js launchForge: forge.mjs --plan <file> (or --resume <pod> --plan <file>), detached, its output added to
/// the log, and "yes" typed for the owner unless it resumes. The process id, or None when it couldn't start (Node's
/// child then has no pid, and writing it leaves the key out).
pub fn launch_forge(b: &Brain, dir: &str, plan_file: &Path, keys: &BTreeMap<String, String>, log: &Path, resume: &str) -> Option<u32> {
    let forge = Path::new(dir).join("forge");
    let mut args = vec![js::ps(&forge.join("forge.mjs"))];
    if !resume.is_empty() {
        args.extend(["--resume".to_string(), resume.to_string()]);
    }
    args.extend(["--plan".to_string(), js::ps(plan_file)]);
    let l = Launch { exe: node(b), args, cwd: forge, env: env_with(b, keys), input: resume.is_empty().then(|| b"yes\n".to_vec()), log: Some(log.to_path_buf()), detached: true };
    b.outside.launch(&l, Box::new(|_| {})).ok()
}

/// lab-forge-jobs.js `{ ...live, pid }` written: the pid key left out when there is none, as JSON.stringify leaves an
/// undefined one.
fn with_pid(live: &Map<String, Value>, pid: Option<u32>, more: &[(&str, Value)]) -> Value {
    let mut o = live.clone();
    if let Some(p) = pid {
        o.insert("pid".into(), json!(p));
    } else {
        o.shift_remove("pid");
    }
    for (k, v) in more {
        o.insert(k.to_string(), v.clone());
    }
    Value::Object(o)
}

/// POST /api/lab/forge/start: lab-forge-jobs.js forgeStart. Every check on the purchase card again (the caps shown must
/// be the plan's), then the Forge is started with the owner's press as its yes. A plan with lessons from Hugging Face
/// has them brought in first by the Forge's own importer, on a copy of the plan.
pub fn post_start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.");
    }
    let cfg = b.cfg();
    let body = body(c);
    let id = crate::place::slug_of(&js::string_or_empty(get(&body, "id")));
    let dir = forge_dir(&cfg, &b.machine);
    let lab = lab_dir(&cfg);
    let file = lab.join("forge-plans").join(format!("{id}.json"));
    let plan = js::read_json_strict(&file).filter(|p| truthy(Some(p)));
    let keys = forge_keys(b, &cfg);
    let running = match forge_live(b, &cfg) {
        Ok(l) => truthy(get(&l, "running")),
        Err(r) => return r,
    };
    let found = !dir.is_empty();
    let problems = match forge_start_problems(
        plan.as_ref(),
        cfg.get("labForgeStart") == Some(&json!(true)),
        has_key(b, &cfg),
        (get(&body, "hours"), get(&body, "dollars")),
        running,
        found,
        found && Path::new(&dir).join("import-lessons.mjs").exists(),
        &if found { on_drive(&dir) } else { vec![] },
        found && Path::new(&dir).join("forge").join("senses.mjs").exists(),
    ) {
        Ok(p) => p,
        Err(e) => return Reply::err(400, &e),
    };
    if let Some(p) = problems.first() {
        return Reply::err(400, p);
    }
    let plan = plan.unwrap_or_default();
    let now = js::now_ms();
    let stamp: String = js::iso_time(now).replace([':', '.'], "-").chars().take(19).collect();
    let log = lab.join("forge-runs").join(format!("{id}-{stamp}.log"));
    if let Err(e) = std::fs::create_dir_all(log.parent().unwrap_or(&lab)) {
        return Reply::err(400, &e.to_string());
    }
    let plan_run = match get(&plan, "run") {
        x if truthy(x) => x.cloned().unwrap_or_default(),
        _ => json!(""),
    };
    let mut settings = Map::new();
    settings.insert("plan".into(), json!(id));
    settings.insert("run".into(), plan_run.clone());
    for (k, src) in [("hours", "hours_max"), ("dollars", "dollars_max")] {
        if let Some(v) = get(&plan, src) {
            settings.insert(k.into(), v.clone());
        }
    }
    settings.insert("gpus".into(), js::or(get(&plan, "gpus"), &json!([])).clone());
    let run = start_run(&lab, &Value::Object(settings), now).unwrap_or_default();
    let mut live = Map::new();
    live.insert("plan".into(), json!(id));
    live.insert("log".into(), json!(js::ps(&log)));
    live.insert("at".into(), js::num(now));
    for (k, src) in [("hours", "hours_max"), ("dollars", "dollars_max")] {
        if let Some(v) = get(&plan, src) {
            live.insert(k.into(), v.clone());
        }
    }
    live.insert("run".into(), json!(run));
    live.insert("planRun".into(), plan_run);
    let lf = live_file(&cfg);
    let hf = get(&plan, "hf_lessons").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if !hf {
        let pid = launch_forge(b, &dir, &file, &keys, &log, "");
        return match write_json(&lf, &with_pid(&live, pid, &[])) {
            Ok(()) => Reply::ok(json!({ "started": true })),
            Err(e) => Reply::err(400, &e.to_string()),
        };
    }
    // The importer brings the lessons in on a copy of the plan; the run starts only when none is left out.
    let run_plan = PathBuf::from(format!("{}.plan.json", js::ps(&log).strip_suffix(".log").unwrap_or(&js::ps(&log))));
    if let Err(e) = std::fs::copy(&file, &run_plan) {
        return Reply::err(400, &e.to_string());
    }
    let twin = b.twin();
    let (dir2, keys2, log2, lf2, live2, plan2) = (dir.clone(), keys.clone(), log.clone(), lf.clone(), live.clone(), run_plan.clone());
    let done = move |code: Option<i32>| {
        if js::read_json_strict(&lf2).is_some_and(|r| truthy(get(&r, "stopped"))) {
            return; // Stop was pressed while importing: never start
        }
        let after = js::read_json_strict(&plan2).filter(|p| truthy(Some(p)));
        let ok = code == Some(0) && after.is_some_and(|a| !get(&a, "hf_lessons").and_then(Value::as_array).is_some_and(|l| !l.is_empty()));
        if !ok {
            let code = code.map(|c| c.to_string()).unwrap_or_else(|| "null".into());
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log2) {
                use std::io::Write as _;
                let _ = write!(f, "\nThe lessons from Hugging Face couldn't all be brought in (importer exit {code}), so the run didn't start and nothing was rented.\n");
            }
            let failed = "The lessons from Hugging Face couldn't all be brought in, so the run didn't start and nothing was rented. The log says which one.";
            let _ = write_json(&lf2, &with_pid(&live2, Some(0), &[("importing", json!(false)), ("failed", json!(failed))]));
            return;
        }
        let pid = launch_forge(&twin, &dir2, &plan2, &keys2, &log2, "");
        let _ = write_json(&lf2, &with_pid(&live2, pid, &[]));
    };
    let imp = Launch {
        exe: node(b),
        args: vec![js::ps(&Path::new(&dir).join("import-lessons.mjs")), "--plan".into(), js::ps(&run_plan)],
        cwd: PathBuf::from(&dir),
        env: env_with(b, &BTreeMap::new()),
        input: None,
        log: Some(log.clone()),
        detached: false,
    };
    // The record says importing before the importer's end can be seen, as Node writes it before its exit event.
    let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
    let g2 = gate.clone();
    let done = std::sync::Mutex::new(Some(done));
    let done = std::sync::Arc::new(done);
    let d2 = done.clone();
    let started = b.outside.launch(
        &imp,
        Box::new(move |code| {
            g2.wait();
            if let Some(f) = d2.lock().unwrap_or_else(|e| e.into_inner()).take() {
                f(code);
            }
        }),
    );
    let pid = started.as_ref().ok().copied();
    let wrote = write_json(&lf, &with_pid(&live, pid, &[("importing", json!(true))]));
    match started {
        Ok(_) => {
            gate.wait();
        }
        Err(_) => {
            // spawn's 'error' event: done(-1).
            if let Some(f) = done.lock().unwrap_or_else(|e| e.into_inner()).take() {
                f(Some(-1));
            }
        }
    }
    match wrote {
        Ok(()) => Reply::ok(json!({ "started": true, "importing": true })),
        Err(e) => Reply::err(400, &e.to_string()),
    }
}

/// lab-forge.js onDrive.
fn on_drive(dir: &str) -> Vec<String> {
    js::read_json_strict(&Path::new(dir).join("out").join("forge").join("drive.json")).and_then(|j| get(&j, "models").and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(Some(x))).collect())).unwrap_or_default()
}

/// lab-forge.js runPodId: the pod this run started, from the Forge's own per-run record, then its plain one.
pub fn run_pod_id(dir: &str, run: &str) -> Result<String, Reply> {
    let fdir = Path::new(dir).join("out").join("forge");
    let per = (!run.is_empty()).then(|| format!("pod-token-{}.json", run.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c.to_string() } else { "_".repeat(c.len_utf16()) }).collect::<String>()));
    for f in per.into_iter().chain(["pod-token.json".to_string()]) {
        let Some(j) = js::read_json_strict(&fdir.join(&f)) else { continue };
        if j.is_null() {
            continue;
        }
        match get(&j, "pod") {
            Some(Value::String(p)) if pod_id_ok(p) => return Ok(p.clone()),
            Some(x @ Value::Number(_)) if pod_id_ok(&js::string(Some(x))) => return Err(not_ported("a pod record whose pod id is a number (Node would hand forge.mjs a number and fail)")),
            _ => {}
        }
    }
    Ok(String::new())
}

/// POST /api/lab/forge/stop: lab-forge-jobs.js forgeStop. The Forge here is ended, then only this run's card is deleted
/// (forge.mjs --kill <pod>, never a bare --kill, which would delete every Forge card).
pub fn post_stop(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.");
    }
    let cfg = b.cfg();
    match forge_stop(b, &cfg) {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

/// forgeStop, for the route and the console's END RENTAL.
pub fn forge_stop(b: &Brain, cfg: &Value) -> Result<Value, Reply> {
    let lf = live_file(cfg);
    let Some(rec) = js::read_json_strict(&lf).filter(|r| truthy(Some(r))) else {
        return Err(Reply::err(400, "No Forge run was started from the Lab."));
    };
    let Value::Object(o) = &rec else { return Err(not_ported("a Forge record that isn't an object")) };
    if let Some(p) = pid_of(get(&rec, "pid")) {
        b.outside.kill(p);
    }
    if truthy(get(&rec, "importing")) {
        let mut n = o.clone();
        n.insert("importing".into(), json!(false));
        n.insert("stopped".into(), json!(true));
        n.insert("pid".into(), json!(0));
        write_json(&lf, &Value::Object(n)).map_err(|e| Reply::err(400, &e.to_string()))?;
        return Ok(json!({ "stopped": true, "pod": false }));
    }
    let dir = forge_dir(cfg, &b.machine);
    let plan_name = match get(&rec, "plan") {
        None => "undefined".to_string(),
        x => js::string(x),
    };
    let plan = js::read_json_strict(&lab_dir(cfg).join("forge-plans").join(format!("{plan_name}.json"))).unwrap_or(json!({}));
    let pod = if dir.is_empty() {
        String::new()
    } else {
        match get(&rec, "pod") {
            Some(Value::String(p)) if pod_id_ok(p) => p.clone(),
            Some(x @ Value::Number(_)) if pod_id_ok(&js::string(Some(x))) => return Err(not_ported("a Forge record whose pod id is a number (Node would hand forge.mjs a number and fail)")),
            _ => {
                if plan.is_null() {
                    return Err(Reply::err(400, "Cannot read properties of null (reading 'run')"));
                }
                let run = if truthy(get(&plan, "run")) { get(&plan, "run") } else { get(&rec, "plan") };
                let run = if truthy(run) { js::string(run) } else { String::new() };
                run_pod_id(&dir, &run)?
            }
        }
    };
    if !pod.is_empty() {
        let forge = Path::new(&dir).join("forge");
        let l = Launch { exe: node(b), args: vec![js::ps(&forge.join("forge.mjs")), "--kill".into(), pod.clone()], cwd: forge, env: env_with(b, &forge_keys(b, cfg)), input: None, log: None, detached: false };
        // Node waits for it to end (or fail to start), however long that takes.
        let _ = b.outside.run_in(&l, None);
    }
    if truthy(get(&rec, "halted")) {
        let mut n = o.clone();
        n.insert("pid".into(), json!(0));
        n.insert("stopped".into(), json!(true));
        n.insert("halted".into(), json!(false));
        n.insert("podLeft".into(), json!(""));
        write_json(&lf, &Value::Object(n)).map_err(|e| Reply::err(400, &e.to_string()))?;
    }
    Ok(json!({ "stopped": true, "pod": !pod.is_empty() }))
}

// ---------------------------------------------------------------- Hugging Face (lab-hf.js)

/// lab-hf.js FILE: /^(?!.*\.\.)[\w./-]{1,200}\.(jsonl|json|parquet|csv)$/i.
fn hf_file_ok(f: &str) -> bool {
    if f.contains("..") {
        return false;
    }
    let low = f.to_ascii_lowercase();
    let Some(ext) = ["jsonl", "json", "parquet", "csv"].iter().find(|e| low.ends_with(&format!(".{e}"))) else { return false };
    let stem = &f[..f.len() - ext.len() - 1];
    (1..=200).contains(&stem.len()) && stem.bytes().all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
}

/// lab-hf.js LICENCE_OK.
fn licence_open(l: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(apache-2\.0|mit|bsd(-[23]-clause)?|cc-by-4\.0|cc-by-sa-4\.0|cc0-1\.0|odc-by|llama3(\.[123])?|gemma|openrail\+*|bigscience-openrail-m|creativeml-openrail-m|other)$").unwrap()).is_match(l)
}

/// encodeURIComponent.
fn encode_uri_component(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// secret-box.js keyValue: the environment's value when it is set to something, else the locked store's.
fn key_value(b: &Brain, cfg: &Value, name: &str) -> String {
    match b.machine.env(name).filter(|v| !v.is_empty()) {
        Some(v) => v.to_string(),
        None => crate::secret_box::saved_key(Path::new(&js::string_or_empty(get(cfg, "dataDir"))), &b.locked_box(), name),
    }
}

fn hf_no(error: &str) -> Value {
    json!({ "ok": false, "error": error })
}

/// One GET to Hugging Face through `Fetch`: redirects refused (Node's redirect: 'error' makes fetch throw), a connect
/// timeout and no whole-request timeout. Err when no answer came at all.
fn hf_get(b: &Brain, url: &str, token: &str) -> Result<(u16, String), ()> {
    let headers: Vec<(String, String)> = if token.is_empty() { vec![] } else { vec![("Authorization".into(), format!("Bearer {token}"))] };
    let cut = crate::outside::Cut::new();
    let mut o = b.fetch.open("GET", url, &headers, &cut).map_err(|_| ())?;
    if (300..400).contains(&o.status) {
        return Err(());
    }
    let mut buf = Vec::new();
    use std::io::Read as _;
    o.body.read_to_end(&mut buf).map_err(|_| ())?;
    Ok((o.status, String::from_utf8_lossy(&buf).into_owned()))
}

/// lab-hf.js hfLookup: what the Lab shows about a repo before it goes in a plan. Err(words) is a TypeError Node throws
/// on an answer of an odd shape (the route answers it 400).
pub fn hf_lookup(b: &Brain, cfg: &Value, r: &Value) -> Result<Value, String> {
    let kind = js::string(get(r, "kind"));
    let dataset = kind == "dataset";
    let repo = js::string(get(r, "repo"));
    let revision = js::string(get(r, "revision"));
    let file = js::string(get(r, "file"));
    let api = format!("https://huggingface.co/api/{}/{repo}{}", if dataset { "datasets" } else { "models" }, if revision.is_empty() { String::new() } else { format!("/revision/{}", encode_uri_component(&revision)) });
    let token = key_value(b, cfg, "HF_TOKEN");
    let Ok((status, text)) = hf_get(b, &api, &token) else {
        return Ok(hf_no("Hugging Face couldn't be reached from this replicant matrix."));
    };
    if status == 401 || status == 403 {
        let error = if token.is_empty() { "This one is private or gated. Put your own HF_TOKEN in your environment, accept its terms on its page, and look again." } else { "Hugging Face says your token can't open this one. If it's gated, accept its terms on its page first." };
        return Ok(json!({ "ok": false, "private": true, "error": error }));
    }
    if status == 404 {
        let at = if revision.is_empty() { String::new() } else { format!(" at {revision}") };
        return Ok(hf_no(&format!("Hugging Face has no {} called {repo}{at}.", if dataset { "dataset" } else { "model" })));
    }
    if !(200..300).contains(&status) {
        return Ok(hf_no(&format!("Hugging Face answered {status}. Try again later.")));
    }
    let Ok(mut j) = serde_json::from_str::<Value>(&text) else {
        return Ok(hf_no("Hugging Face sent something the Lab couldn't read."));
    };
    js::normalize(&mut j);
    if j.is_null() {
        return Err("Cannot read properties of null (reading 'cardData')".into());
    }
    let card = js::or(get(&j, "cardData"), &json!({})).clone();
    if card.is_null() {
        return Err("Cannot read properties of null (reading 'license')".into());
    }
    // `String(Array.isArray(l) ? l[0] : l || tag?.slice(8) || '')`: an empty licence list reads "undefined".
    let lic_text = match get(&card, "license") {
        Some(Value::Array(a)) => js::string(a.first()),
        x if truthy(x) => js::string(x),
        _ => {
            let tags = js::or(get(&j, "tags"), &json!([])).clone();
            let Value::Array(tags) = tags else { return Err("(j.tags || []).find is not a function".into()) };
            match tags.iter().find(|t| js::string(Some(t)).starts_with("license:")) {
                Some(Value::String(t)) => t.chars().skip(8).collect(),
                Some(_) => return Err("Not ported yet: a licence tag that isn't text".into()),
                None => String::new(),
            }
        }
    };
    let lic = js::slice(&lic_text, 60);
    let siblings = js::or(get(&j, "siblings"), &json!([])).clone();
    let Value::Array(siblings) = siblings else { return Err("(j.siblings || []).map is not a function".into()) };
    let mut files = vec![];
    for x in &siblings {
        if x.is_null() {
            return Err("Cannot read properties of null (reading 'rfilename')".into());
        }
        let f = match get(x, "rfilename") {
            v if truthy(v) => js::string(v),
            _ => String::new(),
        };
        if !f.is_empty() {
            files.push(f);
        }
    }
    let known = !lic.is_empty() && lic != "unknown";
    let url = format!("https://huggingface.co/{}{repo}", if dataset { "datasets/" } else { "" });
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("kind".into(), json!(kind));
    out.insert("repo".into(), json!(repo));
    out.insert("revision".into(), json!(revision));
    out.insert("file".into(), json!(file));
    out.insert("license".into(), json!(lic));
    out.insert("licenseKnown".into(), json!(known));
    out.insert("licenseOpen".into(), json!(licence_open(&lic) && lic != "other"));
    out.insert("gated".into(), json!(truthy(get(&j, "gated"))));
    out.insert("private".into(), json!(truthy(get(&j, "private"))));
    out.insert("url".into(), json!(url));
    if !dataset {
        let total = js::number(js::at(&j, &["safetensors", "total"]));
        let total = if total.is_nan() { 0.0 } else { total };
        let cfgj = get(&j, "config");
        let first = match cfgj.and_then(|c| get(c, "architectures")) {
            Some(Value::Array(a)) => a.first().cloned(),
            Some(Value::String(s)) => s.chars().next().map(|c| json!(c.to_string())),
            _ => None,
        };
        let arch = match first.as_ref() {
            x if truthy(x) => js::slice(&js::string(x), 80),
            _ => String::new(),
        };
        let mtype = match cfgj.and_then(|c| get(c, "model_type")) {
            x if truthy(x) => js::slice(&js::string(x), 40),
            _ => String::new(),
        };
        let params = if total != 0.0 { js::num(js::round(total / 1e8) / 10.0) } else { Value::Null };
        out.insert("paramsB".into(), params.clone());
        out.insert("cls".into(), json!(crate::lab::class_of(Some(&params))));
        static MOE: OnceLock<Regex> = OnceLock::new();
        let moe_name = MOE.get_or_init(|| Regex::new(r"(?i)-A\d+(\.\d+)?B\b").unwrap());
        out.insert("moe".into(), json!(format!("{arch}{mtype}").to_lowercase().contains("moe") || moe_name.is_match(&repo)));
        out.insert("arch".into(), json!(arch));
        let weights = files.iter().any(|f| f.to_ascii_lowercase().ends_with(".safetensors"));
        out.insert("weights".into(), json!(weights));
        out.insert("gguf".into(), json!(files.iter().filter(|f| f.to_ascii_lowercase().ends_with(".gguf")).take(40).collect::<Vec<_>>()));
        if !weights {
            out.insert("warn".into(), json!("This repo has no safetensors weights, so the Forge can't teach or cut it. A GGUF-only repo can only be run, not taught."));
        }
    } else {
        let readable: Vec<&String> = files.iter().filter(|f| hf_file_ok(f)).take(60).collect();
        out.insert("files".into(), json!(readable));
        if !file.is_empty() && !files.contains(&file) {
            return Ok(hf_no(&format!("{repo} has no file called {file}.")));
        }
        if readable.is_empty() {
            out.insert("warn".into(), json!("This dataset has no JSONL, JSON, Parquet or CSV files the Forge can read."));
        }
    }
    if !known {
        out.insert("note".into(), json!("No licence on its card, so there's no clear right to share what you make from it: keep it private. The set itself is never uploaded anywhere."));
    }
    Ok(Value::Object(out))
}

/// POST /api/lab/forge/hf: lab.js forgeHf. A name or link read as the kind asked (a model unless "dataset"), and when
/// that doesn't read, the text read again as a model.
pub fn post_hf(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.");
    }
    let cfg = b.cfg();
    let body = body(c);
    let raw = match get(&body, "ref") {
        x if truthy(x) => js::string(x),
        _ => String::new(),
    };
    let r = js::slice(&raw, 400);
    let kind = if get(&body, "kind") == Some(&json!("dataset")) { "dataset" } else { "model" };
    let first = match crate::forge::parse_hf_ref(&r, kind) {
        Ok(v) => v,
        Err(e) => return Reply::err(400, &e),
    };
    let parsed = match first {
        Some(p) => Some(p),
        None => match crate::forge::parse_hf_ref(&r, "model") {
            Ok(v) => v,
            Err(e) => return Reply::err(400, &e),
        },
    };
    let Some(parsed) = parsed else {
        return Reply::ok(hf_no("That isn't a Hugging Face name or link. It looks like owner/name, or a huggingface.co link."));
    };
    match hf_lookup(b, &cfg, &parsed) {
        Ok(v) => Reply::ok(v),
        Err(e) if e.starts_with("Not ported yet") => Reply::err(501, &e),
        Err(e) => Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_leave_a_record_as_node_drops_them() {
        let v = drop_secrets(&json!({ "plan": "p", "apiKey": "x", "nested": [{ "token": 1, "ok": "hf_abcdefghijklmnopqrstuvwxyz" }], "card": "A".repeat(40) }));
        assert_eq!(v, json!({ "plan": "p", "nested": [{ "ok": "(left out)" }], "card": "(left out)" }));
    }

    #[test]
    fn dataset_files_read_as_node_reads_them() {
        assert!(hf_file_ok("data/train.jsonl"));
        assert!(hf_file_ok("A.CSV"));
        assert!(!hf_file_ok("../x.json"));
        assert!(!hf_file_ok(".json"));
        assert!(!hf_file_ok("a b.json"));
        assert!(!hf_file_ok("x.txt"));
        assert!(licence_open("Apache-2.0") && licence_open("openrail++") && !licence_open("cc-by-nc-4.0"));
        assert_eq!(encode_uri_component("v 1/ä"), "v%201%2F%C3%A4");
        assert!(pod_id_ok("abc123") && !pod_id_ok("abc12") && !pod_id_ok("abc-123"));
        assert_eq!(pid_of(Some(&json!("12"))), Some(12));
        assert_eq!(pid_of(Some(&json!(1.5))), None);
        assert_eq!(pid_of(Some(&json!(0))), None);
    }
}
