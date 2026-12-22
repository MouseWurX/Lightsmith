// The Forge console's rentals (Bob's src/lab-console.js rentalChoices, makeRentalPlan, endRental; lab-forge.js
// podRecords, findRunPlan, parseForgeStatus, forgeWatching; lab-forge-jobs.js forgeLook, forgeResume, forgeEndPod,
// forgeHalt).
//
// Rented GPUs cost money, so nothing here rents. Open rental only writes a Forge plan (<lab>/forge-plans/
// console-rental.json) and hands back the purchase card; the rental starts only from the card's own press
// (forge_run.rs post_start). Looking for rented GPUs runs `forge.mjs --status` (read-only). Take over carries on
// watching a GPU that is already up (`forge.mjs --resume <pod> --plan <its plan>`): nothing new is rented. Ending one
// always names its pod (`forge.mjs --kill <pod>`; a bare --kill would delete every Forge GPU). STOP never ends a
// rental: the Forge stops watching here and the GPU stays up until END RENTAL. The pod records' tokens are never read
// out.

use crate::js::{self, truthy};
use crate::lab::lab_dir;
use crate::lab_console::{mtime, Console, Looked};
use crate::lab_pages::forge_dir;
use crate::{Brain, Call};
use regex::Regex;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const RENTAL_ID: &str = "console-rental";

fn hf_gguf(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^hf:[A-Za-z0-9_.-]{1,96}/[A-Za-z0-9_.-]{1,96}:[A-Za-z0-9_./-]{1,200}\.gguf$").unwrap()).is_match(s)
}

fn card_ok(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_ .()-]{3,60}$").unwrap()).is_match(s)
}

fn pod_ok(s: &str) -> bool {
    crate::forge_run::pod_ok(s)
}

fn now() -> f64 {
    js::now_ms()
}

/// The Forge's own saved plans (model-lab/forge/plans/*.json): id, plan, when it was written.
fn forge_plan_files(dir: &str) -> Vec<(String, Value, f64)> {
    if dir.is_empty() {
        return vec![];
    }
    let pd = Path::new(dir).join("forge").join("plans");
    let Ok(rd) = std::fs::read_dir(&pd) else { return vec![] };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".json")).collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|f| {
            let p = pd.join(&f);
            let j = js::read_json_strict(&p).filter(Value::is_object)?;
            Some((f[..f.len() - 5].to_string(), j, mtime(&p).unwrap_or(0.0)))
        })
        .collect()
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
}

fn cut_text(v: Option<&Value>, n: usize) -> String {
    js::string_or_empty(v).chars().take(n).collect()
}

/// rentalChoices: the brains, GPUs and engines the Forge's plans already used, the usual GPUs, and the plans.
pub fn rental_choices(dir: &str) -> Value {
    let plans = forge_plan_files(dir);
    let (mut brains, mut cards, mut seen): (Vec<Value>, Vec<String>, Vec<String>) = (vec![], vec![], vec![]);
    for (_, plan, _) in &plans {
        for m in plan.pointer("/benchmark/models").and_then(Value::as_array).cloned().unwrap_or_default() {
            let file = js::string_or_empty(m.get("file"));
            if hf_gguf(&file) && !seen.contains(&file) {
                seen.push(file.clone());
                brains.push(json!({ "file": file, "name": cut_text(m.get("name"), 40), "nickname": cut_text(m.get("nickname"), 60) }));
            }
        }
        for g in strs(plan.get("gpus")).into_iter().chain(strs(plan.get("step_up"))) {
            if card_ok(&g) && !cards.contains(&g) {
                cards.push(g);
            }
        }
    }
    let be = plans.iter().filter(|x| x.1.pointer("/benchmark/brain_engine/ref").is_some_and(|r| truthy(Some(r)))).max_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    let usual: Vec<String> = match plans.iter().find(|x| x.0 == "bench-bobert") {
        Some(x) => strs(x.1.get("gpus")),
        None => cards.iter().take(4).cloned().collect(),
    }
    .into_iter()
    .filter(|g| cards.contains(g))
    .collect();
    let mut engines = vec![];
    if let Some(b) = be {
        engines.push(json!({ "id": "brainengine", "name": "Brain Engine (Bob's patches)", "from": b.0 }));
    }
    engines.push(json!({ "id": "plain", "name": "Plain llama.cpp" }));
    let mut sorted: Vec<&(String, Value, f64)> = plans.iter().collect();
    sorted.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    let list: Vec<Value> = sorted
        .iter()
        .map(|(id, p, _)| {
            let num = |k: &str| {
                let n = js::number(p.get(k));
                js::num(if n.is_finite() { n } else { 0.0 })
            };
            json!({ "id": id, "note": cut_text(p.get("note"), 300), "hours": num("hours_max"), "dollars": num("dollars_max"), "cards": p.get("gpus").and_then(Value::as_array).map(|a| a.iter().take(6).cloned().collect::<Vec<_>>()).unwrap_or_default() })
        })
        .collect();
    json!({ "brains": brains, "cards": cards, "usual": usual, "engines": engines, "plans": list })
}

/// makeRentalPlan: Open rental's choices as a benchmark-only Forge plan whose one command is lab-door.mjs (it runs
/// here, tells the console where the model answers, and waits), or one of the Forge's own saved plans as it is. Either
/// way the caps are typed, and it starts only from its purchase card. { problems, notes, summary, id }.
pub fn make_rental_plan(form: &Value, dir: &str, door: &Path, lab_plans: &Path) -> Value {
    let (mut problems, mut notes): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let out = |problems: Vec<String>, notes: Vec<String>, summary: Vec<String>, id: Option<&str>| {
        let mut v = json!({ "problems": problems, "notes": notes, "summary": summary });
        if let Some(i) = id {
            v["id"] = json!(i);
        }
        v
    };
    if dir.is_empty() {
        problems.push("Bob can't find the Forge: the model-lab folder of Bob's source.".into());
        return out(problems, notes, vec![], None);
    }
    let ch = rental_choices(dir);
    let plans = forge_plan_files(dir);
    let hours = js::number(form.get("hours"));
    let dollars = js::number(form.get("dollars"));
    if !(hours > 0.0 && hours <= 24.0) {
        problems.push("Type the most hours it may run (up to 24).".into());
    }
    if !(dollars > 0.0 && dollars <= 500.0) {
        problems.push("Type the most it may cost, in dollars (up to 500).".into());
    }
    let s = |n: f64| if n == 1.0 { "" } else { "s" };
    let write = |plan: &Value| -> Result<(), String> {
        std::fs::create_dir_all(lab_plans).map_err(|e| e.to_string())?;
        crate::forge::write_json(&lab_plans.join(format!("{RENTAL_ID}.json")), plan).map_err(|e| e.to_string())
    };
    // A Forge plan as it is, with the caps typed here.
    if form.get("kind") == Some(&json!("plan")) {
        let want = js::string_or_empty(form.get("plan"));
        let pick = plans.iter().find(|x| x.0 == want);
        if pick.is_none() {
            problems.push("Pick one of the Forge's plans.".into());
        }
        if !problems.is_empty() {
            return out(problems, notes, vec![], None);
        }
        let (id, base, _) = pick.unwrap();
        let mut plan = base.clone();
        plan["hours_max"] = js::num(hours);
        plan["dollars_max"] = js::num(dollars);
        if let Err(e) = write(&plan) {
            problems.push(e);
            return out(problems, notes, vec![], None);
        }
        notes.push("Everything it prints shows in the Server panel. It ends by itself when it finishes or at a cap. END RENTAL ends it sooner. STOP never ends it.".into());
        let cards = strs(plan.get("gpus")).join(", ");
        return out(problems, notes, vec![format!("Forge plan: {id}"), format!("Cards: {}", if cards.is_empty() { "the Forge's usual list".into() } else { cards }), format!("Caps: {} hour{} or ${}", js::num_text(hours), s(hours), js::num_text(dollars))], Some(RENTAL_ID));
    }
    if !Path::new(dir).join("lab-door.mjs").exists() {
        problems.push("lab-door.mjs isn't in this model-lab folder yet. Update Bob's source.".into());
    }
    let file = js::trim(&js::string_or_empty(form.get("brain"))).to_string();
    if !hf_gguf(&file) {
        problems.push("Pick a brain, or type one on Hugging Face as hf:owner/repo:file.gguf.".into());
    }
    let known = ch["brains"].as_array().and_then(|a| a.iter().find(|x| x["file"] == json!(file))).cloned();
    let fallback = file.rsplit(':').next().map(|x| x.strip_suffix(".gguf").unwrap_or(x).to_string()).filter(|x| !x.is_empty()).unwrap_or_else(|| "brain".into());
    let raw_name = [form.get("name"), known.as_ref().and_then(|k| k.get("name"))].into_iter().flatten().find(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or(fallback);
    let name: String = raw_name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).take(40).collect();
    let name = if name.is_empty() { "brain".to_string() } else { name };
    let n = |v: Option<&Value>, lo: f64, hi: f64, d: f64| {
        let x = js::number(v);
        if x.is_finite() && v.is_some_and(|v| !v.is_null() && js::string(Some(v)) != "") { x.clamp(lo, hi) } else { d }
    };
    let round = |x: f64| (x + 0.5).floor();
    let ctx = round(n(form.get("ctx"), 2048.0, 131072.0, 32768.0));
    let slots = round(n(form.get("slots"), 1.0, 4.0, 1.0));
    let cards: Vec<String> = form.get("cards").and_then(Value::as_array).map(|a| a.iter().map(|g| js::string(Some(g))).filter(|g| card_ok(g)).take(8).collect()).unwrap_or_default();
    if cards.is_empty() {
        problems.push("Tick at least one kind of card.".into());
    }
    let engines = ch["engines"].as_array().cloned().unwrap_or_default();
    let eng = engines.iter().find(|e| Some(&e["id"]) == form.get("engine")).or(engines.first()).cloned().unwrap_or(json!({}));
    let from = eng.get("from").and_then(Value::as_str).and_then(|f| plans.iter().find(|x| x.0 == f)).map(|x| x.1.clone());
    if !problems.is_empty() {
        return out(problems, notes, vec![], None);
    }
    let base = plans.iter().find(|x| x.0 == "bench-bobert").map(|x| x.1.clone()).unwrap_or(json!({}));
    let or = |k: &str, d: Value| base.get(k).filter(|v| truthy(Some(v))).cloned().unwrap_or(d);
    let mut model = json!({ "name": name });
    if let Some(nick) = known.as_ref().and_then(|k| k.get("nickname")).filter(|v| truthy(Some(v))) {
        model["nickname"] = nick.clone();
    }
    model["file"] = json!(file);
    model["ctx"] = js::num(ctx);
    model["slots"] = js::num(slots);
    let door_s: String = js::ps(door).replace('"', "");
    let mut bench = json!({ "hours_each": js::num(hours), "models": [model], "commands": [format!("node lab-door.mjs --file \"{door_s}\" --hours {}", js::num_text(hours))] });
    if let Some(f) = &from {
        let patches: Vec<Value> = f.pointer("/benchmark/brain_engine/patches").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter(|x| !js::string(Some(x)).starts_with("pod:")).collect();
        bench["brain_engine"] = json!({ "ref": f.pointer("/benchmark/brain_engine/ref").cloned().unwrap_or(Value::Null), "patches": patches });
    }
    let mut plan = serde_json::Map::new();
    plan.insert("run".into(), json!(RENTAL_ID));
    plan.insert("note".into(), json!(format!("Opened from the Lab console: the card serves {name} and waits for the console. Caps {} h or ${}.", js::num_text(hours), js::num_text(dollars))));
    plan.insert("benchmark_only".into(), json!(true));
    plan.insert("teacher".into(), or("teacher", json!("Qwen/Qwen3.6-35B-A3B")));
    if let Some(c) = base.get("counts").filter(|v| truthy(Some(v))) {
        plan.insert("counts".into(), c.clone());
    }
    plan.insert("lessons".into(), or("lessons", json!("out/lessons")));
    plan.insert("gpus".into(), json!(cards));
    plan.insert("step_up".into(), json!([]));
    plan.insert("volume_wait_minutes".into(), or("volume_wait_minutes", json!(15)));
    let disk_d = { let d = js::number(base.get("disk_gb")); if d.is_finite() && d != 0.0 { d } else { 80.0 } };
    plan.insert("disk_gb".into(), js::num(round(n(form.get("disk"), 40.0, 400.0, disk_d))));
    plan.insert("general_tokens".into(), json!(0));
    plan.insert("rungs".into(), json!([]));
    plan.insert("hours_max".into(), js::num(hours));
    plan.insert("dollars_max".into(), js::num(dollars));
    plan.insert("rent_minutes".into(), or("rent_minutes", json!(60)));
    plan.insert("download_quants".into(), json!([]));
    plan.insert("direct".into(), json!(true));
    if let Some(tag) = from.as_ref().and_then(|f| f.get("llama_tag")).filter(|v| truthy(Some(v))) {
        plan.insert("llama_tag".into(), tag.clone());
    }
    plan.insert("benchmark".into(), bench);
    if let Err(e) = write(&Value::Object(plan)) {
        problems.push(e);
        return out(problems, notes, vec![], None);
    }
    notes.push("The card builds its engine first (10 to 15 minutes), then fetches the brain, then waits. The Server panel shows each step. The Chat and your tools use the brain once it answers.".into());
    notes.push("It ends by itself at a cap. END RENTAL ends it sooner. STOP never ends it.".into());
    let nick = known.as_ref().map(|k| js::string_or_empty(k.get("nickname"))).unwrap_or_default();
    let summary = vec![
        format!("Brain: {}", if nick.is_empty() { name.clone() } else { format!("{nick} ({name})") }),
        format!("Engine on the card: {}", js::string_or_empty(eng.get("name"))),
        format!("Context: {}, {} at a time", js::num_text(ctx), js::num_text(slots)),
        format!("Cards: {}", cards.join(", ")),
        format!("Caps: {} hour{} or ${}", js::num_text(hours), s(hours), js::num_text(dollars)),
    ];
    out(problems, notes, summary, Some(RENTAL_ID))
}

// ---------------------------------------------------------------- what the Forge knows about its rented GPUs

/// podRecords: the Forge's per-run pod records, without their tokens; a local run is left out. Newest first.
pub fn pod_records(dir: &str) -> Vec<Value> {
    let fdir = Path::new(dir).join("out").join("forge");
    let Ok(rd) = std::fs::read_dir(&fdir) else { return vec![] };
    let mut out = vec![];
    for e in rd.flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        if !(f.starts_with("pod-token") && f.ends_with(".json")) {
            continue;
        }
        let Some(j) = js::read_json_strict(&fdir.join(&f)) else { continue };
        let pod = js::string_or_empty(j.get("pod"));
        if !pod_ok(&pod) || pod == "local" {
            continue;
        }
        let from_name = f.trim_start_matches("pod-token").trim_start_matches('-').trim_end_matches(".json").to_string();
        let run = j.get("run").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or(from_name);
        let n = |k: &str| {
            let x = js::number(j.get(k));
            if x.is_finite() { x } else { 0.0 }
        };
        out.push(json!({ "pod": pod, "run": run, "started": js::num(n("started")), "price": js::num(n("price")), "gpu": js::string_or_empty(j.get("gpu")) }));
    }
    out.sort_by(|a, b| js::number(b.get("started")).partial_cmp(&js::number(a.get("started"))).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// findRunPlan: the newest plan file whose run name is this run's: the Lab's saved plans, the copies its runs made,
/// then the Forge's own.
pub fn find_run_plan(run: &str, dirs: &[PathBuf]) -> Option<Value> {
    let mut best: Option<(f64, Value)> = None;
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let f = e.path();
            if !f.extension().is_some_and(|x| x == "json") {
                continue;
            }
            let Some(p) = js::read_json_strict(&f) else { continue };
            if js::string_or_empty(p.get("run")) != run {
                continue;
            }
            let m = mtime(&f).unwrap_or(0.0);
            if best.as_ref().is_none_or(|b| m > b.0) {
                let n = |k: &str| {
                    let x = js::number(p.get(k));
                    js::num(if x.is_finite() { x } else { 0.0 })
                };
                let rungs: Vec<Value> = p.get("rungs").and_then(Value::as_array).map(|a| a.iter().map(|r| r.get("nickname").filter(|v| truthy(Some(v))).or(r.get("name")).cloned().unwrap_or(Value::Null)).collect()).unwrap_or_default();
                best = Some((m, json!({ "file": js::ps(&f), "hours": n("hours_max"), "dollars": n("dollars_max"), "rungs": rungs, "benchmarkOnly": p.get("benchmark_only") == Some(&json!(true)) })));
            }
        }
    }
    best.map(|b| b.1)
}

/// parseForgeStatus: forge.mjs --status prints one line per pod: "HH:MM:SS <id> <name> <status> <card> $<price>/h".
pub fn parse_forge_status(text: &str) -> Vec<Value> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^\d\d:\d\d:\d\d (\S+) (\S+) (\S+) (.*?) ?\$([\d.]+)/h$").unwrap());
    let mut out = vec![];
    for line in text.replace("\r\n", "\n").split('\n') {
        let Some(m) = re.captures(line.trim()) else { continue };
        if !pod_ok(&m[1]) {
            continue;
        }
        let price = js::str_number(&m[5]);
        out.push(json!({ "pod": &m[1], "name": &m[2], "status": &m[3], "gpu": m[4].trim(), "perHour": js::num(if price.is_finite() { price } else { 0.0 }), "forge": m[2].starts_with("bob-forge") }));
    }
    out
}

/// forgeWatching: a Forge window may still be watching a GPU when one of its timeline logs was written in the last two
/// minutes (when it was, else 0). `before`: logs made after this time are the console's own look, not a watcher.
pub fn forge_watching(dir: &str, now: f64, before: f64) -> f64 {
    static NAME: OnceLock<Regex> = OnceLock::new();
    let name = NAME.get_or_init(|| Regex::new(r"^forge-[\d\-T]+\.log$").unwrap());
    let fdir = Path::new(dir).join("out").join("forge");
    let Ok(rd) = std::fs::read_dir(&fdir) else { return 0.0 };
    let mut newest = 0.0f64;
    for e in rd.flatten() {
        if !name.is_match(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let born = meta.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as f64);
        if born.is_some_and(|b| b >= before) {
            continue; // no birth time known: counted, to be safe
        }
        if let Some(m) = mtime(&e.path()) {
            newest = newest.max(m);
        }
    }
    if newest > 0.0 && now - newest < 120e3 {
        newest
    } else {
        0.0
    }
}

/// runForgeCmd: forge.mjs with these words, its key from the environment, and what it printed (read-only calls:
/// --status, --kill <pod>). (exit code, -1 when it didn't start or took longer than `limit`; its output.)
fn run_forge_cmd(b: &Brain, dir: &str, args: &[&str], limit: Duration) -> (i32, String) {
    let cfg = b.cfg();
    let node = crate::lab_steps::node_program(&b.machine);
    let a: Vec<String> = std::iter::once(js::ps(&Path::new(dir).join("forge").join("forge.mjs"))).chain(args.iter().map(|s| s.to_string())).collect();
    let mut cmd = crate::lab_run::command(&node, &a, &crate::forge_run::env_with_key(b, &cfg));
    cmd.current_dir(Path::new(dir).join("forge")).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else { return (-1, String::new()) };
    let grab = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut s);
            }
            s
        })
    };
    let o = grab(child.stdout.take().map(|x| Box::new(x) as Box<dyn Read + Send>));
    let e = grab(child.stderr.take().map(|x| Box::new(x) as Box<dyn Read + Send>));
    let began = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) if began.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                break -1;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break -1,
        }
    };
    let mut out = String::from_utf8_lossy(&o.join().unwrap_or_default()).into_owned();
    out.push_str(&String::from_utf8_lossy(&e.join().unwrap_or_default()));
    (code, out)
}

fn live_rec(cfg: &Value) -> Option<Value> {
    js::read_json(&crate::forge_run::live_file(cfg)).filter(|r| truthy(Some(r)))
}

fn pid_of(r: &Value) -> u32 {
    let p = js::number(r.get("pid"));
    if p > 0.0 && p < u32::MAX as f64 {
        p as u32
    } else {
        0
    }
}

/// The pod of the Lab's Forge run: its own, else the one the Forge's record for its plan's run names.
fn live_pod(cfg: &Value, dir: &str, rec: &Value) -> String {
    let own = js::string_or_empty(rec.get("pod"));
    if truthy(rec.get("importing")) || dir.is_empty() {
        return String::new();
    }
    if pod_ok(&own) {
        return own;
    }
    let plan = js::read_json(&lab_dir(cfg).join("forge-plans").join(format!("{}.json", js::string_or_empty(rec.get("plan"))))).unwrap_or(json!({}));
    let run = plan.get("run").filter(|v| truthy(Some(v))).or(rec.get("plan")).map(|v| js::string(Some(v))).unwrap_or_default();
    crate::forge_run::run_pod_id(dir, &run)
}

/// forgeHalt (the console's STOP): the Forge stops working here, and its rented GPU stays up. Nothing watches the
/// caps after this, so the console shows END RENTAL until it's pressed.
pub fn forge_halt(b: &Brain) -> Value {
    let cfg = b.cfg();
    let Some(rec) = live_rec(&cfg) else { return json!({ "halted": false }) };
    let pid = pid_of(&rec);
    if pid == 0 || !crate::forge_run::alive(pid) {
        return json!({ "halted": false });
    }
    crate::forge_run::end(pid);
    let pod = live_pod(&cfg, &forge_dir(&cfg, &b.machine), &rec);
    let mut r = rec.clone();
    r["pid"] = json!(0);
    r["stopped"] = json!(true);
    r["importing"] = json!(false);
    r["halted"] = json!(!pod.is_empty());
    r["podLeft"] = json!(pod);
    let _ = crate::forge::write_json(&crate::forge_run::live_file(&cfg), &r);
    json!({ "halted": true, "pod": !pod.is_empty() })
}

/// forgeStop, through forge_run.rs: the Forge ended here, then this run's GPU by its id.
fn forge_stop(b: &Brain) -> Result<Value, String> {
    let r = crate::forge_run::post_stop(b, &Call::post("/api/lab/forge/stop", json!({})));
    if r.status == 200 {
        Ok(r.body)
    } else {
        Err(js::string_or_empty(r.body.get("error")))
    }
}

/// END RENTAL: the Forge's own stop (only this run's GPU, by its pod), and the door closes.
pub fn end_rental(b: &Brain, c: &Console) -> Result<Value, String> {
    let r = forge_stop(b)?;
    let _ = std::fs::remove_file(c.door_file());
    c.push("server", if r.get("pod") == Some(&json!(true)) { "The rental is ended: its card is deleted." } else { "The Forge run is stopped. It hadn't rented a card yet." }, true, "note");
    Ok(r)
}

fn no_forge() -> String {
    "The Forge isn't next to this copy of Bob.".into()
}

/// forgeLook (Look for rented cards): every Forge GPU up on the rental service, with the run each came from and its
/// plan. Nothing is rented, changed or deleted by looking.
pub fn rentals_look(b: &Brain, c: &Console) -> Result<Value, String> {
    c.must(b)?;
    let cfg = b.cfg();
    let dir = forge_dir(&cfg, &b.machine);
    if dir.is_empty() {
        return Err(no_forge());
    }
    if !crate::forge::has_key(b, &cfg) {
        return Err(format!("There's no {} for the rental service, so the Lab can't ask which cards are up. Settings > Rented brains says how to add it.", crate::forge::FORGE_KEY));
    }
    let at = now();
    let watching = forge_watching(&dir, at, at - 1000.0);
    let (code, out) = run_forge_cmd(b, &dir, &["--status"], Duration::from_secs(90));
    if code != 0 {
        return Err("The rental service didn't answer the Forge. Try again in a minute.".into());
    }
    let recs = pod_records(&dir);
    let live = live_rec(&cfg);
    let live_on = live.as_ref().is_some_and(|l| {
        let p = pid_of(l);
        p > 0 && crate::forge_run::alive(p)
    });
    let lab = lab_dir(&cfg);
    let plan_dirs = [lab.join("forge-plans"), lab.join("forge-runs"), Path::new(&dir).join("forge").join("plans")];
    let mut pods = vec![];
    for p in parse_forge_status(&out).into_iter().filter(|p| p["forge"] == json!(true)) {
        let pod = js::string_or_empty(p.get("pod"));
        let rec = recs.iter().find(|x| x["pod"] == json!(pod));
        let run = rec.map(|r| js::string_or_empty(r.get("run"))).unwrap_or_default();
        let plan = rec.and_then(|_| find_run_plan(&run, &plan_dirs));
        let ours = live_on
            && live.as_ref().is_some_and(|l| {
                js::string_or_empty(l.get("pod")) == pod || {
                    let r = l.get("planRun").filter(|v| truthy(Some(v))).or(l.get("plan")).map(|v| js::string(Some(v))).unwrap_or_default();
                    crate::forge_run::run_pod_id(&dir, &r) == pod
                }
            });
        let caps = plan.as_ref().is_some_and(|x| js::number(x.get("hours")) > 0.0 && js::number(x.get("dollars")) > 0.0);
        let why = if ours {
            "The console is already watching it.".to_string()
        } else if rec.is_none() {
            "This computer has no record of it (it was rented somewhere else), so it can only be ended.".into()
        } else if plan.is_none() {
            format!("The plan for {run} isn't on this computer any more, so it can only be ended.")
        } else if !caps {
            "Its plan has no caps, so it can only be ended.".into()
        } else {
            String::new()
        };
        let plan_v = plan.as_ref().map(|x| {
            let id = Path::new(&js::string_or_empty(x.get("file"))).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            json!({ "id": id, "file": x["file"], "hours": x["hours"], "dollars": x["dollars"], "brains": x["rungs"], "benchmarkOnly": x["benchmarkOnly"] })
        });
        pods.push(json!({
            "pod": pod, "status": p["status"], "gpu": p["gpu"], "perHour": p["perHour"], "run": run,
            "started": rec.map(|r| r["started"].clone()).unwrap_or(json!(0)), "plan": plan_v.unwrap_or(Value::Null), "ours": ours, "canTake": why.is_empty(), "why": why,
        }));
    }
    c.lock().look = Some(Looked { at, pods: pods.clone() });
    let shown: Vec<Value> = pods
        .iter()
        .map(|p| {
            let mut p = p.clone();
            if let Some(pl) = p.get_mut("plan").and_then(Value::as_object_mut) {
                pl.remove("file");
            }
            p
        })
        .collect();
    let says = if shown.is_empty() {
        "No Forge cards are up on the rental service.".to_string()
    } else {
        let list: Vec<String> = shown
            .iter()
            .map(|p| {
                let r = js::string_or_empty(p.get("run"));
                let gpu = js::string_or_empty(p.get("gpu"));
                format!("{} ({}, ${}/h)", if r.is_empty() { js::string_or_empty(p.get("pod")) } else { r }, if gpu.is_empty() { "a card".into() } else { gpu }, js::string(p.get("perHour")))
            })
            .collect();
        format!("{} rented card{} up: {}.", shown.len(), if shown.len() == 1 { " is" } else { "s are" }, list.join(", "))
    };
    c.push("server", &says, true, "note");
    Ok(json!({ "at": js::num(at), "pods": shown, "watching": if watching > 0.0 { ((at - watching) / 1000.0).round() } else { 0.0 } }))
}

/// lookedPod: a GPU from the last look, no more than ten minutes old.
fn looked_pod(c: &Console, pod: &str) -> Result<(Value, f64), String> {
    let st = c.lock();
    let l = st.look.as_ref().filter(|l| now() - l.at <= 10.0 * 60e3).ok_or("Look for rented cards again first: the list is more than ten minutes old.")?;
    let x = l.pods.iter().find(|p| p["pod"] == json!(pod)).cloned().ok_or("That card isn't in the list. Look for rented cards again.")?;
    Ok((x, l.at))
}

/// forgeResume (Take over): the Forge carries on watching a GPU that is already up, so the console's STOP and END
/// RENTAL work on it and its caps are watched again. Nothing new is rented. The caps shown must be the plan's.
pub fn take_over(b: &Brain, c: &Console, pod: &str, hours: Option<&Value>, dollars: Option<&Value>) -> Result<Value, String> {
    c.must(b)?;
    let cfg = b.cfg();
    let dir = forge_dir(&cfg, &b.machine);
    if dir.is_empty() {
        return Err(no_forge());
    }
    if cfg.get("labForgeStart") != Some(&json!(true)) {
        return Err("Starting Forge runs from the Lab is off. Turn on \"Let the Lab start Forge runs\" first.".into());
    }
    if !crate::forge::has_key(b, &cfg) {
        return Err(format!("There's no {} for the rental service.", crate::forge::FORGE_KEY));
    }
    if crate::forge::forge_live(&cfg).ok().is_some_and(|v| v.get("running") == Some(&json!(true))) {
        return Err("A Forge run is already going from the Lab. One at a time.".into());
    }
    let (x, looked_at) = looked_pod(c, pod)?;
    if x["canTake"] != json!(true) {
        return Err(js::string_or_empty(x.get("why")));
    }
    let plan = &x["plan"];
    if js::number(hours) != js::number(plan.get("hours")) || js::number(dollars) != js::number(plan.get("dollars")) {
        return Err("The caps changed since the list was shown. Look again.".into());
    }
    let seen = forge_watching(&dir, now(), looked_at - 1000.0);
    if seen > 0.0 {
        return Err(format!("A Forge window wrote to its log {} seconds ago, so it may still be watching this card, and two watchers on one card can both download and delete. Close that window first (Ctrl+C there leaves the card up), wait two minutes, then press Take over.", ((now() - seen) / 1000.0).round()));
    }
    let run = js::string_or_empty(x.get("run"));
    let stamp: String = js::iso_time(now()).replace([':', '.'], "-").chars().take(19).collect();
    let log = lab_dir(&cfg).join("forge-runs").join(format!("{}-resume-{stamp}.log", crate::place::slug_of(if run.is_empty() { pod } else { &run })));
    std::fs::create_dir_all(log.parent().unwrap()).map_err(|e| e.to_string())?;
    let plan_id = js::string_or_empty(plan.get("id"));
    let plan_file = js::string_or_empty(plan.get("file"));
    let rec = crate::lab_steps::start_run(&cfg, "forge-plan", &json!({ "plan": plan_id, "run": run, "hours": plan["hours"], "dollars": plan["dollars"], "resumed": true }), &[], "", None, now()).ok();
    let out = std::fs::OpenOptions::new().create(true).append(true).open(&log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let node = crate::lab_steps::node_program(&b.machine);
    let args: Vec<String> = vec![js::ps(&Path::new(&dir).join("forge").join("forge.mjs")), "--resume".into(), pod.into(), "--plan".into(), plan_file.clone()];
    let mut cmd = crate::lab_run::command(&node, &args, &crate::forge_run::env_with_key(b, &cfg));
    cmd.current_dir(Path::new(&dir).join("forge")).stdin(Stdio::null()).stdout(Stdio::from(out)).stderr(Stdio::from(err));
    let mut child = cmd.spawn().map_err(|e| format!("The Forge couldn't start ({e}). It needs Node.js on this computer."))?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let live = json!({ "plan": plan_id, "planFile": plan_file, "log": js::ps(&log), "at": js::num(now()), "hours": plan["hours"], "dollars": plan["dollars"], "run": rec.as_ref().map(|r| r["id"].clone()).unwrap_or(json!("")), "planRun": run, "pod": pod, "resumed": true, "pid": pid });
    crate::forge::write_json(&crate::forge_run::live_file(&cfg), &live).map_err(|e| e.to_string())?;
    let shown = if run.is_empty() { pod.to_string() } else { run.clone() };
    c.push("server", &format!("Taken over: the Forge watches {shown} from here now. STOP and END RENTAL work on it, and its caps are watched again."), true, "note");
    Ok(json!({ "started": true, "pod": pod, "run": run }))
}

/// forgeEndPod (End it): one GPU from the list, by its pod id. The Forge saves what it can from the GPU first, as END
/// RENTAL does.
pub fn end_pod(b: &Brain, c: &Console, pod: &str) -> Result<Value, String> {
    c.must(b)?;
    let cfg = b.cfg();
    let dir = forge_dir(&cfg, &b.machine);
    if dir.is_empty() {
        return Err(no_forge());
    }
    let (x, _) = looked_pod(c, pod)?;
    let live = live_rec(&cfg);
    let r = if x["ours"] == json!(true) {
        let mut r = forge_stop(b)?;
        r["ended"] = json!(true);
        r["out"] = json!("");
        r
    } else {
        if !pod_ok(pod) {
            return Err("That isn't a card id.".into());
        }
        let (code, out) = run_forge_cmd(b, &dir, &["--kill", pod], Duration::from_secs(600));
        if let Some(l) = live.as_ref().filter(|l| l["pod"] == json!(pod) || l["podLeft"] == json!(pod)) {
            let mut l = l.clone();
            l["pid"] = json!(0);
            l["stopped"] = json!(true);
            l["halted"] = json!(false);
            l["podLeft"] = json!("");
            let _ = crate::forge::write_json(&crate::forge_run::live_file(&cfg), &l);
        }
        if let Some(l) = c.lock().look.as_mut() {
            l.pods.retain(|p| p["pod"] != json!(pod));
        }
        let lines: Vec<String> = crate::forge::scrub(&out).split('\n').map(|l| l.trim_end_matches('\r').to_string()).filter(|l| !l.is_empty()).collect();
        json!({ "ended": code == 0, "out": lines[lines.len().saturating_sub(20)..].join("\n") })
    };
    let said = js::string_or_empty(r.get("out"));
    if !said.is_empty() {
        c.push("server", &said, true, "note");
    }
    let ended = r.get("ended") == Some(&json!(true));
    c.push("server", if ended { "That card is ended." } else { "The Forge couldn't end that card. Its log says why; look again before trying once more." }, true, if ended { "note" } else { "error" });
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let t = std::env::temp_dir().join(format!("ls-console-rent-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(&t).unwrap();
        t
    }

    #[test]
    fn the_pod_list_is_read_line_by_line() {
        let p = parse_forge_status("10:00:00 abc123def456 bob-forge-x RUNNING NVIDIA A40 $0.44/h\n10:00:00 no pods\n10:00:00 zz9zz9zz9zz9 mine EXITED  $0.1/h");
        let got: Vec<(String, bool, String)> = p.iter().map(|x| (js::string(x.get("pod")), x["forge"] == json!(true), js::string(x.get("gpu")))).collect();
        assert_eq!(got, vec![("abc123def456".into(), true, "NVIDIA A40".into()), ("zz9zz9zz9zz9".into(), false, String::new())]);
    }

    #[test]
    fn pod_records_never_carry_their_tokens() {
        let t = tmp("recs");
        let fo = t.join("out").join("forge");
        std::fs::create_dir_all(&fo).unwrap();
        std::fs::write(fo.join("pod-token-riker-interp.json"), r#"{"pod":"abc123def456","token":"SECRET-TOKEN","started":1000,"price":0.44,"run":"riker-interp","gpu":"NVIDIA A40"}"#).unwrap();
        std::fs::write(fo.join("pod-token-local.json"), r#"{"pod":"local","token":"t"}"#).unwrap();
        let recs = pod_records(&js::ps(&t));
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0]["run"], "riker-interp");
        assert!(!Value::Array(recs).to_string().contains("SECRET"));
        let plans = t.join("forge").join("plans");
        std::fs::create_dir_all(&plans).unwrap();
        std::fs::write(plans.join("riker-interp.json"), r#"{"run":"riker-interp","hours_max":2,"dollars_max":1.5,"rungs":[]}"#).unwrap();
        std::fs::write(plans.join("other.json"), r#"{"run":"other","hours_max":1,"dollars_max":1}"#).unwrap();
        let fr = find_run_plan("riker-interp", &[t.join("nope"), plans.clone()]).unwrap();
        assert_eq!((fr["hours"].clone(), fr["dollars"].clone()), (json!(2), json!(1.5)));
        assert!(fr["file"].as_str().unwrap().ends_with("riker-interp.json"));
        assert!(find_run_plan("none", &[plans]).is_none());
        let log = fo.join("forge-2026-11-15T10-00-00.log");
        std::fs::write(&log, "x\n").unwrap();
        assert!(forge_watching(&js::ps(&t), now(), f64::INFINITY) > 0.0, "a window that wrote just now may still be watching");
        assert_eq!(forge_watching(&js::ps(&t), now() + 5.0 * 60e3, f64::INFINITY), 0.0);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn open_rental_writes_a_plan_and_never_rents() {
        let t = tmp("plan");
        let dir = t.join("model-lab");
        let pd = dir.join("forge").join("plans");
        std::fs::create_dir_all(&pd).unwrap();
        std::fs::write(pd.join("bench-bobert.json"), json!({ "run": "bench-bobert", "benchmark_only": true, "teacher": "T", "lessons": "out/lessons", "gpus": ["NVIDIA A40", "NVIDIA RTX A6000"], "step_up": ["NVIDIA H100 80GB HBM3"], "disk_gb": 80, "rungs": [], "hours_max": 4, "dollars_max": 12, "benchmark": { "models": [{ "name": "35Bob", "nickname": "Bobert", "file": "hf:MouseWurX/35Bob-Bobert:35Bob-Q4_K_M.gguf" }], "commands": ["node experts-test.mjs --url {{url}}"] } }).to_string()).unwrap();
        std::fs::write(pd.join("riker-x.json"), json!({ "run": "riker-x", "gpus": ["NVIDIA A40"], "hours_max": 2, "dollars_max": 1.5, "llama_tag": "b1", "benchmark": { "brain_engine": { "ref": "abc", "patches": ["0001-expert-mask", "pod:0015-act-dump"] }, "models": [] } }).to_string()).unwrap();
        let d = js::ps(&dir);
        let ch = rental_choices(&d);
        assert_eq!(ch["brains"][0]["nickname"], "Bobert");
        assert!(ch["cards"].as_array().unwrap().contains(&json!("NVIDIA H100 80GB HBM3")));
        assert_eq!(ch["usual"], json!(["NVIDIA A40", "NVIDIA RTX A6000"]));
        assert_eq!(ch["engines"].as_array().unwrap().iter().map(|e| e["id"].clone()).collect::<Vec<_>>(), vec![json!("brainengine"), json!("plain")]);
        assert_eq!(ch["plans"].as_array().unwrap().len(), 2);
        let lp = t.join("lab-plans");
        let door = t.join("door dir").join("rental-door.json");
        let bad = make_rental_plan(&json!({ "brain": "https://x", "cards": [], "hours": 0, "dollars": 900 }), &d, &door, &lp);
        let probs: Vec<String> = bad["problems"].as_array().unwrap().iter().map(|p| js::string(Some(p))).collect();
        assert!(probs.len() >= 3 && probs.iter().any(|p| p.contains("lab-door.mjs")));
        assert!(!lp.join("console-rental.json").exists());
        std::fs::write(dir.join("lab-door.mjs"), "// stand-in\n").unwrap();
        let ok = make_rental_plan(&json!({ "brain": "hf:MouseWurX/35Bob-Bobert:35Bob-Q4_K_M.gguf", "engine": "brainengine", "cards": ["NVIDIA A40", "bad<card>"], "ctx": 16384, "slots": 2, "hours": 1.5, "dollars": 3 }), &d, &door, &lp);
        assert_eq!(ok["problems"], json!([]));
        assert_eq!(ok["id"], "console-rental");
        let plan = js::read_json(&lp.join("console-rental.json")).unwrap();
        assert_eq!((plan["benchmark_only"].clone(), plan["hours_max"].clone(), plan["dollars_max"].clone(), plan["gpus"].clone()), (json!(true), json!(1.5), json!(3), json!(["NVIDIA A40"])));
        assert_eq!(plan["benchmark"]["models"][0]["ctx"], 16384);
        let cmds = plan["benchmark"]["commands"].as_array().unwrap();
        assert_eq!(cmds.len(), 1);
        assert!(cmds[0].as_str().unwrap().starts_with("node lab-door.mjs --file \"") && cmds[0].as_str().unwrap().contains("door dir"));
        assert_eq!(plan["benchmark"]["brain_engine"], json!({ "ref": "abc", "patches": ["0001-expert-mask"] }), "the lab-only patches stay home");
        assert_eq!(plan["llama_tag"], "b1");
        assert!(!plan.to_string().contains("RUNPOD") && !plan.to_string().contains("API_KEY"), "the plan never names a key");
        make_rental_plan(&json!({ "kind": "plan", "plan": "riker-x", "hours": 1, "dollars": 1 }), &d, &door, &lp);
        let p2 = js::read_json(&lp.join("console-rental.json")).unwrap();
        assert_eq!((p2["run"].clone(), p2["hours_max"].clone(), p2["dollars_max"].clone()), (json!("riker-x"), json!(1), json!(1)));
        assert_eq!(p2["benchmark"]["brain_engine"]["patches"].as_array().unwrap().len(), 2);
        let none = make_rental_plan(&json!({ "kind": "plan", "plan": "nope", "hours": 1, "dollars": 1 }), &d, &door, &lp);
        assert!(none["problems"].as_array().unwrap().iter().any(|p| p.as_str().unwrap().contains("Pick one")));
        let _ = std::fs::remove_dir_all(&t);
    }
}
