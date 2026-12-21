// The Lab's free steps that run here, the training protocol's steps and pipelines (lab-step-run.js STEP_FORMS,
// stepCheck, stepRun, stepStop and pipelineGo; lab-protocol.js planProtocol, adoptCleaned, protocolRun and
// protocolStop; lab-runs.js startRun, finishRun, contentId and dropSecrets).
//
// Group "lab-jobs", cut-over: each step is a Forge script (model-lab/*.mjs) run with Node, one at a time, its state
// in <lab>/protocol/step-job.json or job.json and its run record in <lab>/runs/<id>/run.json. Node's own program runs
// the scripts in Bob; here it is BOB_NODE when the environment names one, else `node` on the PATH.
//
// Every script a step starts is held by the Lab: Stop ends it, and so does the Lab going (the brain stopping).

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lesson_sets};
use crate::lab_jobs::{body, cannot_read, not_local, slug_of, write_json};
use crate::lab_pages::{block_draft, pack_blocks, pipeline_progress, step_by_id};
use crate::lab_plans::{basename, forge, lab_table, local_url, nums, proto_name, round_or, sweep_readiness, tpl};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const PREV: &str = "@prev";

fn lessons_root(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("lessons")
}

fn protocol_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("protocol")
}

/// `readJson(f, null)` of lab-measure.js: JSON.parse, so a byte-order mark makes it missing.
fn read_job(f: &Path) -> Option<Value> {
    js::read_json_strict(f).filter(|v| !v.is_null())
}

fn running(f: &Path) -> bool {
    read_job(f).is_some_and(|j| get(&j, "state") == Some(&json!("running")))
}

/// freeName: base, else base-2, base-3, ... whichever isn't there.
fn free_name(root: &Path, base: &str) -> String {
    let mut n = base.to_string();
    let mut i = 2;
    while js::exists(&root.join(&n)) {
        n = format!("{base}-{i}");
        i += 1;
    }
    n
}

fn dir_of(file: &str) -> PathBuf {
    Path::new(file).parent().map(Path::to_path_buf).unwrap_or_default()
}

/// `new Date(now).toISOString().replace(/[:.]/g, '-').slice(0, 19)`: a log file's stamp.
fn log_stamp(now: f64) -> String {
    js::iso_time(now).replace([':', '.'], "-").chars().take(19).collect()
}

// ---------------------------------------------------------------- run records (lab-runs.js)

/// lab-runs.js writeJson: spaced by two, through a .tmp file.
fn write_json2(f: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let t = PathBuf::from(format!("{}.tmp", f.display()));
    std::fs::write(&t, crate::saving::spaced(v, 2))?;
    std::fs::rename(&t, f)
}

/// dropSecrets: key-named fields left out, key-shaped words replaced, all the way down.
pub fn drop_secrets(v: &Value) -> Value {
    static NAME: OnceLock<regex::Regex> = OnceLock::new();
    static SHAPE: OnceLock<regex::Regex> = OnceLock::new();
    let name = NAME.get_or_init(|| regex::Regex::new("(?i)(key|token|secret|pass(word|code)?|auth|cookie|credential)").unwrap());
    let shape = SHAPE.get_or_init(|| regex::Regex::new(r"^(hf_[A-Za-z0-9]{20,}|sk-[A-Za-z0-9_-]{16,}|rpa_[A-Za-z0-9]{16,}|bobsecret\d*:.+|[A-Za-z0-9_-]{40,})$").unwrap());
    match v {
        Value::Array(a) => Value::Array(a.iter().map(drop_secrets).collect()),
        Value::Object(o) => Value::Object(o.iter().filter(|(k, _)| !name.is_match(k)).map(|(k, x)| (k.clone(), drop_secrets(x))).collect()),
        Value::String(s) if shape.is_match(js::trim(s)) => json!("(left out)"),
        x => x.clone(),
    }
}

const QUICK_OVER: u64 = 512 * 1024 * 1024;
const MB: usize = 1024 * 1024;

/// contentId: SHA-256 over every file's relative path, size and bytes in name order (a file over 512 MB by its
/// first and last megabyte, marked quick); the NEVER-TRAIN tag file and the filter's filter.json are left out.
pub fn content_id(p: &Path) -> std::io::Result<String> {
    let mut h = crate::hash::Sha256::default();
    let mut quick = false;
    let mut add = |f: &Path, rel: &str, h: &mut crate::hash::Sha256| -> std::io::Result<()> {
        let size = std::fs::metadata(f)?.len();
        h.update(format!("{rel}\0{size}\0").as_bytes());
        if size > QUICK_OVER {
            quick = true;
            let mut file = std::fs::File::open(f)?;
            let mut b = vec![0u8; MB];
            file.read_exact(&mut b)?;
            h.update(&b);
            use std::io::Seek;
            file.seek(std::io::SeekFrom::Start(size - MB as u64))?;
            file.read_exact(&mut b)?;
            h.update(&b);
        } else {
            h.update(&std::fs::read(f)?);
        }
        Ok(())
    };
    fn walk(d: &Path, rel: &str, add: &mut dyn FnMut(&Path, &str) -> std::io::Result<()>) -> std::io::Result<()> {
        let mut names: Vec<String> = std::fs::read_dir(d)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        for n in names {
            if n == "NEVER-TRAIN" || n == crate::lab_filter::SUMMARY {
                continue;
            }
            let f = d.join(&n);
            let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") };
            if std::fs::metadata(&f)?.is_dir() {
                walk(&f, &r, add)?;
            } else {
                add(&f, &r)?;
            }
        }
        Ok(())
    }
    if std::fs::metadata(p)?.is_dir() {
        walk(p, "", &mut |f, r| add(f, r, &mut h))?;
    } else {
        add(p, &basename(&js::ps(p)), &mut h)?;
    }
    Ok(format!("sha256:{}{}", h.hex(), if quick { ":quick" } else { "" }))
}

fn run_file(cfg: &Value, id: &str) -> PathBuf {
    lab_dir(cfg).join("runs").join(id).join("run.json")
}

/// startRun: a run's record, state "running" (neither of these steps has a smoke test).
pub(crate) fn start_run(cfg: &Value, step: &str, settings: &Value, inputs: &[(String, PathBuf)], pipeline: &str, pipeline_step: Option<usize>, now: f64) -> Result<Value, String> {
    let s = step_by_id(Some(&json!(step))).ok_or("There's no step by that name.")?;
    let stamp: String = js::iso_time(now).replace(['-', ':'], "");
    let stamp = stamp.split('.').next().unwrap_or("").to_string();
    let rand: String = crate::agent::live::random_bytes(3).iter().map(|b| format!("{b:02x}")).collect();
    let id = format!("run-{stamp}-{rand}");
    let smoke = s.get("smoke").filter(|x| truthy(Some(x)) && x.get("how") != Some(&json!("todo")));
    let rec = json!({
        "id": id, "step": step, "name": s["name"], "pipeline": pipeline, "pipelineStep": pipeline_step, "bob": crate::catalog::version_label(),
        "settings": drop_secrets(settings),
        "inputs": inputs.iter().map(|(k, p)| json!({ "kind": k, "path": js::ps(p), "id": if js::exists(p) { content_id(p).ok() } else { None } })).collect::<Vec<_>>(),
        "outputs": [], "smoke": smoke.map(|x| json!({ "how": x["how"], "ok": null })),
        "state": if smoke.is_some() { "smoke" } else { "running" }, "started": js::iso_time(now), "ended": null, "scores": {}, "cost": null, "message": "",
    });
    write_json2(&run_file(cfg, &id), &rec).map_err(|e| e.to_string())?;
    Ok(rec)
}

/// finishRun: the run's end; its outputs go into <lab>/index.json with the run's inputs as parents.
fn finish_run(cfg: &Value, id: &str, state: &str, outputs: &[(String, PathBuf)], message: &str, now: f64) -> Result<(), String> {
    let f = run_file(cfg, id);
    let r0 = js::read_json(&f).filter(|v| truthy(Some(v))).ok_or("That run has no record.")?;
    let s = step_by_id(r0.get("step"));
    let never = s.is_some_and(|s| truthy(s.get("neverTrain")));
    let mut outs = vec![];
    if state == "done" {
        for (kind, p) in outputs.iter().filter(|(_, p)| !p.as_os_str().is_empty() && js::exists(p)) {
            outs.push(json!({ "kind": kind, "path": js::ps(p), "id": content_id(p).map_err(|e| e.to_string())?, "neverTrain": never }));
        }
    }
    for o in outs.iter().filter(|o| o["neverTrain"] == json!(true)) {
        let p = PathBuf::from(js::string(o.get("path")));
        let d = if p.is_dir() { p } else { dir_of(&js::ps(&p)) };
        std::fs::write(d.join("NEVER-TRAIN"), format!("Made by {} ({}). Study or publish it; never teach it.\n", tpl(r0.get("name")), tpl(r0.get("id")))).map_err(|e| e.to_string())?;
    }
    let lab = lab_dir(cfg);
    if !outs.is_empty() {
        let idx_file = lab.join("index.json");
        let mut items = js::read_json(&idx_file).filter(|i| i.get("items").is_some_and(Value::is_array)).map(|i| i["items"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
        let parents: Vec<Value> = r0.get("inputs").and_then(Value::as_array).into_iter().flatten().filter_map(|i| i.get("id").filter(|x| truthy(Some(x))).cloned()).collect();
        for o in &outs {
            items.retain(|x| !(x.get("id") == o.get("id") && x.get("path") == o.get("path")));
            items.push(json!({ "id": o["id"], "kind": o["kind"], "path": o["path"], "run": id, "step": r0["step"], "parents": parents, "neverTrain": o["neverTrain"], "at": js::iso_time(now) }));
        }
        let idx = js::read_json(&idx_file).filter(|i| i.get("items").is_some_and(Value::is_array));
        let mut idx = idx.unwrap_or(json!({ "items": [] }));
        idx["items"] = Value::Array(items);
        write_json2(&idx_file, &idx).map_err(|e| e.to_string())?;
    }
    let r = js::read_json(&f).filter(|v| truthy(Some(v))).ok_or("That run has no record.")?;
    let mut o = r.as_object().cloned().unwrap_or_default();
    o.insert("state".into(), json!(state));
    o.insert("outputs".into(), Value::Array(outs));
    o.insert("scores".into(), json!({}));
    o.insert("cost".into(), Value::Null);
    o.insert("message".into(), json!(message));
    o.insert("ended".into(), json!(js::iso_time(now)));
    write_json2(&f, &Value::Object(o)).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- the scripts (Node's spawn, held by the Lab)

/// A Forge script a step started: ended when let go of (Stop, or the Lab going).
pub(crate) struct Kid(pub Child);

impl Drop for Kid {
    fn drop(&mut self) {
        crate::lab_run::stop_child(&mut self.0, Duration::from_secs(5));
    }
}

/// The Node program the Forge's scripts run with: BOB_NODE, else `node` on the PATH, else just "node" (which then
/// fails to start, as a missing program does in Node's spawn).
pub(crate) fn node_program(m: &Machine) -> PathBuf {
    if let Some(n) = m.env.get("BOB_NODE").filter(|n| !n.is_empty()) {
        return PathBuf::from(n);
    }
    let win = m.platform == "win32";
    let name = if win { "node.exe" } else { "node" };
    let path = m.env.get("PATH").or_else(|| m.env.get("Path")).cloned().unwrap_or_default();
    for d in path.split(if win { ';' } else { ':' }).filter(|d| !d.is_empty()) {
        let p = Path::new(d).join(name);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from(name)
}

/// Spawns `node <script> <args>` in the Forge's folder, its output added to `log`. Answers the child, or None when
/// it couldn't start (Node's 'error' event).
fn spawn_script(b: &Brain, dir: &Path, script: &Path, args: &[String], log: &Path) -> Option<Child> {
    let out = std::fs::OpenOptions::new().create(true).append(true).open(log).ok()?;
    let err = out.try_clone().ok()?;
    let mut all = vec![js::ps(script)];
    all.extend(args.iter().cloned());
    let mut env = crate::lab_run::child_env(b);
    env.retain(|(k, _)| k != "ELECTRON_RUN_AS_NODE");
    env.push(("ELECTRON_RUN_AS_NODE".into(), "1".into()));
    crate::lab_run::command(&node_program(&b.machine), &all, &env).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::from(out)).stderr(Stdio::from(err)).spawn().ok()
}

/// The exit code as Node's 'exit' event gives it: null for a script ended by a signal.
fn code_text(code: Option<i32>) -> String {
    code.map_or_else(|| "null".into(), |c| c.to_string())
}

/// Waits for a held script in its own thread and hands its exit code to `done`, with a Brain that has the Lab. The
/// thread holds the script and the Lab weakly, so a Lab that goes (the brain stopping) ends the script and the
/// thread, and `done` is not called.
fn watch(b: &Brain, kid: Child, which: &'static str, done: impl FnOnce(Brain, Option<i32>) + Send + 'static) {
    let kid = Arc::new(Mutex::new(Kid(kid)));
    b.lab.hold_kid(which, kid.clone());
    let weak = Arc::downgrade(&kid);
    drop(kid);
    let lab = b.lab.downgrade();
    let mut t = b.twin();
    t.lab = crate::lab_run::Lab::default();
    std::thread::spawn(move || {
        let code = loop {
            let Some(k) = weak.upgrade() else { return };
            let st = k.lock().unwrap_or_else(|e| e.into_inner()).0.try_wait();
            drop(k);
            match st {
                Ok(Some(s)) => break s.code(),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break Some(-1),
            }
        };
        let Some(lab) = lab.upgrade() else { return };
        lab.forget_kid(which, &weak);
        t.lab = lab;
        done(t, code);
    });
}

// ---------------------------------------------------------------- the Steps tab's forms (lab-step-run.js)

/// What a step form plans: its script's arguments, what it makes and where, and what it reads.
pub(crate) struct StepPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub args: Vec<String>,
    pub out: PathBuf,
    pub kind: &'static str,
    pub inputs: Vec<(String, PathBuf)>,
    /// write.json for a lesson set made (pii-scrub's after()).
    pub after: Option<Value>,
    pub step: Option<&'static Value>,
    pub dir: String,
}

/// stepCheck with the form's plan(). Err is an answer Node gives as an error.
pub(crate) fn step_plan(cfg: &Value, m: &Machine, id: &str, form: Option<&Value>) -> Result<StepPlan, Reply> {
    let mut p = StepPlan { problems: vec![], notes: vec![], args: vec![], out: PathBuf::new(), kind: "", inputs: vec![], after: None, step: None, dir: String::new() };
    let s = lab_table()["steps"].as_array().into_iter().flatten().find(|s| s.get("id") == Some(&json!(id)));
    let needs = lab_table()["stepForms"].get(id);
    let (Some(s), Some(needs)) = (s, needs) else {
        p.problems.push("That step doesn't run from here yet.".into());
        return Ok(p);
    };
    p.step = Some(s);
    if s.get("where") != Some(&json!("here")) {
        p.problems.push("This step runs on a rented card, through a Forge plan.".into());
    }
    let dir = forge(cfg, m);
    if dir.is_empty() {
        p.problems.push("Bob can't find the model-lab folder.".into());
    } else if let Some(script) = s.get("script").filter(|x| truthy(Some(x))) {
        let script = js::string(Some(script));
        if !js::exists(&Path::new(&dir).join(&script)) {
            p.problems.push(format!("{script} isn't in this copy's model-lab folder yet."));
        }
    }
    p.dir = dir;
    let mut set = None;
    if needs.as_array().is_some_and(|n| n.contains(&json!("set"))) {
        let form = match form {
            None => json!({}),
            Some(Value::Null) => return Err(Reply::err(400, &cannot_read(&Value::Null, "set"))),
            Some(f) => f.clone(),
        };
        let want = js::string_or_empty(get(&form, "set"));
        set = lesson_sets(cfg).into_iter().find(|x| x.get("id") == Some(&json!(want)));
        if set.is_none() {
            p.problems.push("Pick a lesson set.".into());
        }
    }
    if !p.problems.is_empty() {
        return Ok(p);
    }
    match id {
        "pii-scrub" => {
            let set = set.unwrap();
            let name = tpl(set.get("name"));
            let from = dir_of(&js::string(set.get("file")));
            let root = lessons_root(cfg);
            let base = basename(&js::ps(&from));
            let out = root.join(free_name(&root, &format!("{base}-scrub")));
            p.args = vec!["--in".into(), js::ps(&from), "--out".into(), js::ps(&out)];
            p.after = Some(json!({ "name": format!("{name}, scrubbed"), "count": set["count"], "done": true, "scrubbedFrom": base }));
            p.out = out;
            p.kind = "lessons";
            p.inputs.push(("lessons".into(), from));
            p.notes.push(format!("A new lesson set \"{name}, scrubbed\" is made. {name} itself is only read."));
            p.notes.push("If anything private is still there after the scrub, it stops and keeps nothing.".into());
        }
        "eval-sets" => {
            let out = protocol_dir(cfg).join("checks").join(format!("checks-{}.jsonl", crate::helpers::base36(js::now_ms() as u64)));
            p.args = vec!["--out".into(), js::ps(&out)];
            p.out = out;
            p.kind = "checks";
            p.notes.push("Only the taught questions go out. The fair tests (packs with \"new\" in their name) are never put in a reward pass.".into());
        }
        _ => return Err(Reply::err(501, &format!("The step form {id} isn't ported to Lightsmith yet."))),
    }
    // checkStart: each input must still be there (neither step trains, so the never-train check doesn't apply).
    for (kind, path) in &p.inputs {
        if !js::exists(path) {
            p.problems.push(format!("{kind} isn't there any more: {}.", m.path_text(path)));
        }
    }
    Ok(p)
}

fn step_file(cfg: &Value) -> PathBuf {
    protocol_dir(cfg).join("step-job.json")
}

/// lab-step-run.js stepRun. Err is the words Node throws.
fn step_run(b: &Brain, id: &str, form: Option<&Value>, pipeline: &str, pipeline_step: Option<usize>) -> Result<Value, Reply> {
    let cfg = b.cfg();
    let e400 = |e: &str| Reply::err(400, e);
    if running(&step_file(&cfg)) {
        return Err(e400("A step is already running. One at a time."));
    }
    if running(&protocol_dir(&cfg).join("job.json")) {
        return Err(e400("A protocol step is running. One at a time."));
    }
    let p = step_plan(&cfg, &b.machine, id, form)?;
    if let Some(first) = p.problems.first() {
        return Err(e400(first));
    }
    let s = p.step.unwrap();
    let now = js::now_ms().floor();
    let root = protocol_dir(&cfg);
    std::fs::create_dir_all(&root).map_err(|e| e400(&e.to_string()))?;
    let log = root.join(format!("{}-{}.log", slug_of(Some(&json!(id))), log_stamp(now)));
    let settings = form.cloned().unwrap_or(json!({}));
    let run = start_run(&cfg, id, &settings, &p.inputs, pipeline, pipeline_step, now).map_err(|e| e400(&e))?;
    let run_id = js::string(run.get("id"));
    let script = Path::new(&p.dir).join(js::string(s.get("script")));
    let child = spawn_script(b, Path::new(&p.dir), &script, &p.args, &log);
    let pid = child.as_ref().map(|c| c.id()).unwrap_or(0);
    let rec = json!({ "step": id, "name": s["name"], "state": "running", "at": js::num(now), "log": js::ps(&log), "pid": pid, "run": run_id, "out": if p.kind == "lessons" { js::ps(&p.out) } else { String::new() }, "pipeline": pipeline });
    write_json(&step_file(&cfg), &rec).map_err(|e| e400(&e.to_string()))?;
    let name = tpl(s.get("name"));
    let (out, kind, after, pipeline) = (p.out.clone(), p.kind, p.after.clone(), pipeline.to_string());
    let done = move |b: Brain, code: Option<i32>| {
        let cfg = b.cfg();
        let file = step_file(&cfg);
        if read_job(&file).is_some_and(|j| get(&j, "state") == Some(&json!("stopped"))) {
            return; // stopped by hand: stepStop wrote it all
        }
        let (mut state, mut message) = if code == Some(0) { ("done", format!("{name} is done.")) } else { ("failed", format!("It stopped (exit {}). The last lines of its log say why.", code_text(code))) };
        if code == Some(0) {
            if let Some(a) = &after {
                if let Err(e) = write_json(&out.join("write.json"), a) {
                    state = "failed";
                    message = e.to_string();
                }
            }
        }
        let outputs = if state == "done" { vec![(kind.to_string(), out.clone())] } else { vec![] };
        let _ = finish_run(&cfg, &run_id, state, &outputs, &message, js::now_ms().floor());
        if state != "done" && kind == "lessons" && !out.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&out); // nothing half-made is kept
        }
        let mut end = rec.clone();
        end["state"] = json!(state);
        end["pid"] = json!(0);
        end["message"] = json!(message);
        let _ = write_json(&file, &end);
        b.lab.broadcast(&b, json!({ "type": "lab-step", "state": state }));
        // In a pipeline, a step that finished well hands on to the next one when that one also runs here, free.
        if state == "done" && !pipeline.is_empty() {
            let _ = pipeline_go(&b, &pipeline, true);
        }
    };
    match child {
        Some(c) => watch(b, c, "step", done),
        None => done(b.twin(), Some(-1)),
    }
    Ok(json!({ "started": true, "run": run.get("id"), "notes": p.notes }))
}

/// POST /api/lab/step/run.
pub fn step_run_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match step_run(b, &js::string_or_empty(get(&bd, "id")), get(&bd, "form"), "", None) {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

/// POST /api/lab/step/stop and /protocol/stop: stepStop and protocolStop. The script is ended when the Lab holds it
/// (a script left from before this brain started is not: its number may be another program's by now).
fn stop_job(b: &Brain, c: &Call, which: &str) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let file = if which == "step" { step_file(&cfg) } else { protocol_dir(&cfg).join("job.json") };
    let Some(job) = read_job(&file).filter(|j| get(j, "state") == Some(&json!("running"))) else {
        return Reply::ok(json!({ "stopped": false }));
    };
    let kid = if js::number(get(&job, "pid")) > 0.0 { b.lab.kid(which) } else { None };
    let mut held = kid.as_ref().map(|k| k.lock().unwrap_or_else(|e| e.into_inner()));
    if let Some(k) = held.as_mut() {
        crate::lab_run::stop_child(&mut k.0, Duration::from_secs(5));
    }
    let run = js::string_or_empty(get(&job, "run"));
    if which == "step" || !run.is_empty() {
        let _ = finish_run(&cfg, &run, "stopped", &[], "Stopped by hand.", js::now_ms().floor());
    }
    if which == "step" {
        let out = js::string_or_empty(get(&job, "out"));
        if !out.is_empty() {
            let _ = std::fs::remove_dir_all(&out);
        }
    }
    let mut end = job.clone();
    end["state"] = json!("stopped");
    end["pid"] = json!(0);
    end["message"] = json!("Stopped. Nothing it was making was kept.");
    let wrote = write_json(&file, &end);
    drop(held);
    if let Err(e) = wrote {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "stopped": true }))
}

pub fn step_stop(b: &Brain, c: &Call) -> Reply {
    stop_job(b, c, "step")
}

pub fn protocol_stop(b: &Brain, c: &Call) -> Reply {
    stop_job(b, c, "protocol")
}

// ---------------------------------------------------------------- pipelines (lab-step-run.js pipelineGo)

/// slugOfName.
fn slug_of_name(name: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let low = name.to_lowercase();
    let dashed = RE.get_or_init(|| regex::Regex::new("[^a-z0-9]+").unwrap()).replace_all(&low, "-");
    js::slice(dashed.trim_matches('-'), 48)
}

/// pipelineGo: the pipeline's next step when it runs here, free, and has a form; otherwise what's next, in words.
fn pipeline_go(b: &Brain, slug: &str, auto: bool) -> Result<Value, Reply> {
    let cfg = b.cfg();
    let e400 = |e: &str| Reply::err(400, e);
    let lab = lab_dir(&cfg);
    let p = js::read_json(&lab.join("pipelines").join(format!("{}.json", slug_of_name(slug)))).filter(|p| truthy(Some(p))).ok_or_else(|| e400("There's no pipeline by that name."))?;
    let Some(steps) = p.get("steps").and_then(Value::as_array).cloned() else {
        return Err(e400(&cannot_read(&Value::Null, "map").replace("null", "undefined")));
    };
    let runs = crate::lab::list_runs_upto(&cfg, 2000);
    let pr = pipeline_progress(&p, &runs).map_err(|e| e400(&e))?;
    let name = tpl(p.get("name"));
    if pr["done"] == json!(true) {
        return Ok(json!({ "started": false, "done": true, "message": format!("{name} is done: every step finished.") }));
    }
    if pr["running"] == json!(true) {
        return Ok(json!({ "started": false, "message": "A step of it is running now." }));
    }
    let i = pr["next"].as_u64().unwrap_or(0) as usize;
    let x = &steps[i];
    let Some(s) = step_by_id(x.get("id")) else {
        return Err(e400("Cannot read properties of undefined (reading 'name')"));
    };
    let at = format!("Step {} of {}, {}", i + 1, steps.len(), tpl(s.get("name")));
    let blocks = pack_blocks(&steps);
    let block = blocks.iter().find(|(_, st)| st.contains(&i)).ok_or_else(|| e400("Cannot read properties of undefined (reading 'on')"))?;
    if block.0 == "rented" {
        let names: Vec<String> = block.1.iter().map(|j| tpl(step_by_id(steps[*j].get("id")).and_then(|s| s.get("name")))).collect();
        let more = if names.len() > 1 { format!(" with {} more step{} in a row ({}), packed so the card starts once", names.len() - 1, if names.len() > 2 { "s" } else { "" }, names.join(", ")) } else { String::new() };
        return Ok(json!({ "started": false, "waiting": "rented", "message": format!("{at}, runs on a rented card{more}. Start it from the Forge with your own caps; they start at $0."), "draft": block_draft(&p, &block.1) }));
    }
    let id = js::string(x.get("id"));
    let has_form = lab_table()["stepForms"].get(&id).is_some() || proto_name(&id);
    if !has_form {
        return Ok(json!({ "started": false, "waiting": "page", "message": format!("{at}, starts from its own page. When it's done, press Continue here.") }));
    }
    let mut form: Map<String, Value> = js::spread(x.get("form"));
    if form.get("set") == Some(&json!(PREV)) {
        let o = (0..i).rev().find_map(|j| pr["steps"][j]["outputs"].as_array().and_then(|os| os.iter().find(|o| o.get("kind") == Some(&json!("lessons"))).cloned()));
        match o {
            None => return Ok(json!({ "started": false, "message": format!("{at}, takes the lessons the step before made, and that step made none.") })),
            Some(o) => {
                form.insert("set".into(), json!(basename(&js::string(o.get("path")))));
            }
        }
    }
    if auto && running(&step_file(&cfg)) {
        return Ok(json!({ "started": false }));
    }
    let mut r = step_run(b, &id, Some(&Value::Object(form)), &js::string(p.get("slug")), Some(i))?;
    r["message"] = json!(format!("{at}, started."));
    Ok(r)
}

/// POST /api/lab/pipeline/go.
pub fn pipeline_go_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match pipeline_go(b, &js::string_or_empty(get(&bd, "slug")), false) {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

// ---------------------------------------------------------------- the training protocol (lab-protocol.js)

/// What one protocol step plans.
pub(crate) struct ProtoPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub args: Vec<String>,
    pub out: Option<PathBuf>,
    pub set: Option<Value>,
    pub targets: Option<PathBuf>,
    pub dir: String,
    pub script: String,
}

/// protocolCheck with planProtocol. Err is an answer Node gives as an error.
pub(crate) fn protocol_plan(cfg: &Value, m: &Machine, tool: &str, form: Option<&Value>) -> Result<ProtoPlan, Reply> {
    let dir = forge(cfg, m);
    let root = protocol_dir(cfg);
    let review = if dir.is_empty() { None } else { Some(Path::new(&dir).join("reviews").join("lessons-v4.json")).filter(|p| js::exists(p)) };
    let mut p = ProtoPlan { problems: vec![], notes: vec![], args: vec![], out: None, set: None, targets: None, dir: dir.clone(), script: String::new() };
    let script = lab_table()["protocolTools"].get(tool).map(|v| js::string(Some(v)));
    if script.is_none() && proto_name(tool) {
        return Err(Reply::err(501, &format!("A protocol step named {tool} isn't ported to Lightsmith yet.")));
    }
    if dir.is_empty() {
        p.problems.push("Bob can't find the Forge's tools: the model-lab folder of Bob's source.".into());
    } else if let Some(sc) = &script {
        if !js::exists(&Path::new(&dir).join(sc)) {
            p.problems.push(format!("{sc} isn't in this model-lab folder yet. Update Bob's source."));
        }
    }
    let Some(script) = script else {
        p.problems.push("There's no protocol step by that name.".into());
        return Ok(p);
    };
    p.script = script;
    let form = match form {
        None => json!({}),
        Some(Value::Null) => return Err(Reply::err(400, &cannot_read(&Value::Null, "set"))),
        Some(f) => f.clone(),
    };
    let want = js::string_or_empty(get(&form, "set"));
    let set = lesson_sets(cfg).into_iter().find(|x| x.get("id") == Some(&json!(want)));
    if set.is_none() {
        p.problems.push("Pick a lesson set.".into());
    }
    let set_dir = set.as_ref().map(|s| dir_of(&js::string(s.get("file"))));
    let set_name = set.as_ref().map(|s| tpl(s.get("name"))).unwrap_or_default();
    let set_slug = set.as_ref().map(|s| slug_of(s.get("id"))).filter(|x| !x.is_empty()).unwrap_or_else(|| "set".into());
    match (tool, &set_dir) {
        ("clean", Some(sd)) => {
            let work = root.join("clean-work");
            let out = work.join(free_name(&work, &set_slug));
            p.args.extend(["--from".into(), js::ps(sd), "--out".into(), js::ps(&out)]);
            // The set's own hand review from Dataset filter (lab_filter.rs) comes first; the Forge's file otherwise.
            let own = set.as_ref().and_then(|s| crate::lab_filter::clean_review_file(cfg, &js::string(s.get("id"))));
            if get(&form, "review") != Some(&json!("none")) {
                if let Some(r) = &own {
                    p.args.extend(["--review".into(), js::ps(r)]);
                    p.notes.push("Your hand review from Dataset filter is used: lessons you marked wrong go to the wrong side of the pairs.".into());
                } else if let Some(r) = &review {
                    p.args.extend(["--review".into(), js::ps(r)]);
                    p.notes.push("The hand review's decisions are used: lessons it marked wrong go to the wrong side of the pairs.".into());
                }
            }
            let lw = js::number(get(&form, "lightWeight"));
            p.args.extend(["--light-weight".into(), js::num_text(if lw.is_finite() && (0.0..=2.0).contains(&lw) { lw } else { 0.5 })]);
            p.notes.push(format!("A new lesson set \"{set_name}, cleaned\" is made next to it. {set_name} itself is only read, never changed."));
            p.out = Some(out);
        }
        ("pairs", Some(sd)) => {
            // Lightsmith's guards (lab_filter.rs): pairs are taught, so a never-train set or held-out jobs stop it.
            if let Some(s) = &set {
                p.problems.extend(crate::lab_filter::train_problems(cfg, &set_name, Path::new(&js::string(s.get("file")))));
            }
            let kind = js::str_in(get(&form, "kind"), &["bob", "style", "distill"]).unwrap_or("bob");
            let pairs = root.join("pairs");
            let out = pairs.join(free_name(&pairs, &set_slug));
            p.args.extend(["--lessons".into(), js::ps(sd), "--out".into(), js::ps(&out), "--kind".into(), kind.into()]);
            if !js::exists(&sd.join("rejected.jsonl")) {
                p.notes.push(format!("{set_name} has no wrong answers kept (rejected.jsonl), so it gives marked answers but no pairs. Clean it first with the hand review, or write lessons with the reviewer on."));
            }
            if kind == "bob" {
                p.notes.push("Lessons with a style line are left out: style sets are taught to their own models, never to Bob.".into());
            }
            p.out = Some(out);
        }
        ("sweep", _) => {
            static USED: OnceLock<regex::Regex> = OnceLock::new();
            static SCALES: OnceLock<regex::Regex> = OnceLock::new();
            let url = js::trim(&js::string_or_empty(get(&form, "url"))).to_string();
            let url = url.strip_suffix('/').unwrap_or(&url).to_string();
            if !local_url().is_match(&url) {
                p.problems.push("The Brain Engine's address on this computer, like http://127.0.0.1:8090. The sweep only talks to a brain on this computer.".into());
            }
            let used = match get(&form, "used") {
                None => "-2,+2,+4".to_string(),
                v => nums(v, USED.get_or_init(|| regex::Regex::new(r"^([+-]?\d{1,2})(,[+-]?\d{1,2})*$").unwrap())),
            };
            let scales = match get(&form, "scales") {
                None => "0.8,1.2".to_string(),
                v => nums(v, SCALES.get_or_init(|| regex::Regex::new(r"^\d(\.\d+)?(,\d(\.\d+)?)*$").unwrap())),
            };
            if truthy(get(&form, "used")) && used.is_empty() {
                p.problems.push("Experts per word: whole numbers with a sign, like -2,+2,+4.".into());
            }
            if truthy(get(&form, "scales")) && scales.is_empty() {
                p.problems.push("Turn layers up or down: numbers from 0 to 9, like 0.8,1.2.".into());
            }
            if used.is_empty() && scales.is_empty() {
                p.problems.push("Give at least one thing to try: experts per word, or layers turned up or down.".into());
            }
            let sample = 10f64.max(200f64.min(round_or(get(&form, "sample"), 60.0)));
            let out = root.join("sweeps");
            if let Some(sd) = &set_dir {
                p.args.extend(["--url".into(), url.clone(), "--lessons".into(), js::ps(sd), "--sample".into(), js::num_text(sample), "--out".into(), js::ps(&out)]);
                if !used.is_empty() {
                    p.args.extend(["--used".into(), used.clone()]);
                }
                if !scales.is_empty() {
                    p.args.extend(["--layer-scale".into(), scales.clone(), "--groups".into(), "4".into()]);
                }
                match sweep_readiness(sd)? {
                    Err(problem) => p.problems.push(problem),
                    Ok(held) => p.notes.push(format!("{held} held-out chats to score, at most {} per kind of lesson.", js::num_text(sample))),
                }
            }
            p.notes.push("Nothing in the brain file changes: the sweep only turns the engine's live switches, and puts them back at the end. It needs a Brain Engine with the live switches (experts per word, dials, expert mask); an older one skips the trials it can't do.".into());
            p.notes.push("Its answers are kept apart, each marked with the setting it was made under: for checks and benchmarks only, never lessons or pairs.".into());
            p.notes.push("Only one card test at a time: don't sweep while a game, a benchmark or another test is using the card.".into());
            if set_dir.is_some() {
                let tf = out.join(format!("targets-{set_slug}.json"));
                p.args.extend(["--targets".into(), js::ps(&tf)]);
                p.notes.push("Every kind of lesson in the set (its jobs) is scored on its own, so a setting that helps one and hurts another shows.".into());
                p.targets = Some(tf);
            }
            p.out = Some(out);
        }
        _ => {}
    }
    p.set = set;
    Ok(p)
}

/// adoptCleaned: a finished cleaning moves into the Lab's lessons as "<name>, cleaned", with its change list.
fn adopt_cleaned(work: &Path, set: &Value, lessons: &Path) -> Result<(String, usize), String> {
    let base = basename(&js::ps(&dir_of(&js::string(set.get("file")))));
    let made = work.join(&base);
    if !js::exists(&made.join("lessons.jsonl")) {
        return Err("The cleaning made no lessons file.".into());
    }
    let id = free_name(lessons, &format!("{base}-clean"));
    let dest = lessons.join(&id);
    copy_dir(&made, &dest).map_err(|e| e.to_string())?;
    for f in ["CHANGES.md", "flagged.jsonl", "clean-info.json", "targets-train.json", "targets-heal.json"] {
        if js::exists(&work.join(f)) {
            std::fs::copy(work.join(f), dest.join(f)).map_err(|e| e.to_string())?;
        }
    }
    let count = std::fs::read(dest.join("lessons.jsonl")).map(|b| String::from_utf8_lossy(&b).split('\n').filter(|x| !js::trim(x).is_empty()).count()).unwrap_or(0);
    write_json(&dest.join("write.json"), &json!({ "name": format!("{}, cleaned", tpl(set.get("name"))), "count": count, "done": true, "cleanedFrom": base })).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(work);
    Ok((id, count))
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

/// POST /api/lab/protocol/run: lab-protocol.js protocolRun.
pub fn protocol_run(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match protocol_go(b, &js::string_or_empty(get(&bd, "tool")), get(&bd, "form")) {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

fn protocol_go(b: &Brain, tool: &str, form: Option<&Value>) -> Result<Value, Reply> {
    let cfg = b.cfg();
    let e400 = |e: &str| Reply::err(400, e);
    let job_file = protocol_dir(&cfg).join("job.json");
    if running(&job_file) {
        return Err(e400("A protocol step is already running. One at a time."));
    }
    let p = protocol_plan(&cfg, &b.machine, tool, form)?;
    if let Some(first) = p.problems.first() {
        return Err(e400(first));
    }
    let root = protocol_dir(&cfg);
    std::fs::create_dir_all(&root).map_err(|e| e400(&e.to_string()))?;
    let set = p.set.clone().unwrap_or(Value::Null);
    let set_file = js::string(set.get("file"));
    if let Some(tf) = &p.targets {
        // The sweep scores each job of the set as its own target.
        let mut jobs: Vec<String> = vec![];
        if let Ok(t) = std::fs::read(&set_file) {
            for line in String::from_utf8_lossy(&t).split('\n') {
                if js::trim(line).is_empty() {
                    continue;
                }
                if let Ok(l) = serde_json::from_str::<Value>(line) {
                    if let Some(j) = l.get("job").filter(|j| truthy(Some(j))) {
                        let j = js::string(Some(j));
                        if !jobs.contains(&j) {
                            jobs.push(j);
                        }
                    }
                }
            }
        }
        jobs.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut t = Map::new();
        for j in jobs {
            t.insert(j.clone(), json!({ "jobs": [j], "weight": 1 }));
        }
        let mut t = Value::Object(t);
        js::normalize(&mut t);
        write_json(tf, &t).map_err(|e| e400(&e.to_string()))?;
    }
    let now = js::now_ms().floor();
    let log = root.join(format!("{tool}-{}.log", log_stamp(now)));
    let child = spawn_script(b, Path::new(&p.dir), &Path::new(&p.dir).join(&p.script), &p.args, &log);
    // PROTOCOL_STEP_IDS.
    let step = match tool {
        "clean" => "dataset-cleaning",
        "pairs" => "preference-pairs",
        _ => "inference-sweep",
    };
    let mut settings = Map::new();
    settings.insert("tool".into(), json!(tool));
    settings.extend(js::spread(form));
    let inputs = if set.is_null() { vec![] } else { vec![("lessons".to_string(), dir_of(&set_file))] };
    let run = start_run(&cfg, step, &Value::Object(settings), &inputs, "", None, now).ok();
    let run_id = run.as_ref().map(|r| js::string(r.get("id"))).unwrap_or_default();
    let pid = child.as_ref().map(|c| c.id()).unwrap_or(0);
    let rec = json!({ "tool": tool, "state": "running", "at": js::num(now), "log": js::ps(&log), "pid": pid, "set": set.get("id").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("")), "run": run_id });
    write_json(&job_file, &rec).map_err(|e| e400(&e.to_string()))?;
    let tool_s = tool.to_string();
    let out = p.out.clone();
    let done = move |b: Brain, code: Option<i32>| {
        let cfg = b.cfg();
        let tool = tool_s.as_str();
        let mut end = rec.clone();
        end["state"] = json!(if code == Some(0) { "done" } else { "failed" });
        end["pid"] = json!(0);
        let out = out.unwrap_or_default();
        if code == Some(0) && tool == "clean" {
            match adopt_cleaned(&out, &set, &lessons_root(&cfg)) {
                Ok((id, count)) => {
                    end["made"] = json!(id);
                    end["message"] = json!(format!("Made \"{}, cleaned\": {count} lessons. Its change list (CHANGES.md) and the lessons to read by hand (flagged.jsonl) are in its folder.", tpl(set.get("name"))));
                }
                Err(e) => {
                    end["state"] = json!("failed");
                    end["message"] = json!(e);
                }
            }
        } else if code == Some(0) && tool == "pairs" {
            let i = js::read_json_strict(&out.join("pref-info.json")).unwrap_or(json!({}));
            let n = |k: &str| get(&i, k).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "0".into());
            end["message"] = json!(format!("{} pairs and {} marked answers. Pick them on the Forge form under New ways to teach.", n("pairs"), n("marked")));
        } else if code == Some(0) && tool == "sweep" {
            end["message"] = json!("The sweep's report is below. A trial marked \"helps one, hurts another\" is never baked.");
        } else if code != Some(0) {
            end["message"] = json!(format!("It stopped (exit {}). The last lines of its log say why.", code_text(code)));
        }
        if !run_id.is_empty() {
            let state = js::string(end.get("state"));
            let kind = match tool {
                "clean" => "lessons",
                "pairs" => "pairs",
                _ => "report",
            };
            let made = if tool == "clean" && state == "done" { lessons_root(&cfg).join(js::string_or_empty(end.get("made"))) } else { out.clone() };
            let outputs = if state == "done" && !made.as_os_str().is_empty() { vec![(kind.to_string(), made)] } else { vec![] };
            let _ = finish_run(&cfg, &run_id, &state, &outputs, &js::string_or_empty(end.get("message")), js::now_ms().floor());
        }
        let _ = write_json(&protocol_dir(&cfg).join("job.json"), &end);
        b.lab.broadcast(&b, json!({ "type": "lab-protocol", "state": end["state"] }));
    };
    match child {
        Some(c) => watch(b, c, "protocol", done),
        None => done(b.twin(), Some(-1)),
    }
    Ok(json!({ "started": true, "notes": p.notes }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_dropped_all_the_way_down() {
        let v = json!({ "set": "a", "apiKey": "x", "deep": [{ "token": 1, "note": "hf_abcdefghijklmnopqrstuvwxyz" }] });
        assert_eq!(drop_secrets(&v), json!({ "set": "a", "deep": [{ "note": "(left out)" }] }));
    }

    #[test]
    fn stamps_and_names() {
        assert_eq!(log_stamp(1_764_740_621_123.0), "2025-12-03T05-43-41");
        assert_eq!(slug_of_name("My Pipe!"), "my-pipe");
    }
}
