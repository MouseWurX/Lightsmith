// Fit a big mixture-of-experts model on this computer (Lab, "Fit a big model"): one job that wires the engine's
// expert tricks together and measures them.
//
// 1. Find the hot experts: the lessons (or the Lab's built-in text) are read through Lamplight with the expert trace
//    (patch 0009), and the picks per expert become the hot-expert ranking (patch 0016's `bob-moe-ranking 2` file, with
//    the fingerprint the engine prints at load). The busiest experts go on the card from the first word
//    (`LLAMA_MOE_CACHE_RANKING`) and, when the model is bigger than the RAM, the next busiest are pinned in RAM
//    (`LLAMA_EXPERT_WARM_MIB`, 0020) while the rest are read from the drive as needed (`LLAMA_EXPERT_READ_WHOLE`, 0020;
//    the RAM floor of 0054 keeps the computer usable). The drive part is only used when the model doesn't fit.
// 2. Test with reroute off, then on: a missed expert is played by the best-scored expert already loaded
//    (`LLAMA_MOE_STANDIN`: `drive` when experts come from the drive, 0053; `rank` otherwise, 0043). Each test is the
//    same three fixed answers (writing speed, and how much of reroute-on's words match reroute-off's) plus the 12
//    quick jobs when the Lab has the held-out jobs.
// 3. Heal the stand-in experts (the Models project's recipe, brain/specs/fit-heal.json through lab_spec.rs), saved as
//    an adapter file that loads on top of the unchanged model (`--lora`), never a new model file.
// 4. Test again with the adapter and reroute on; the report shows every test side by side.
//
// Stop keeps what is finished: each finished step is saved in <lab>/fit/<slug>/state.json, and Start on the same
// model picks up from the first unfinished step (fresh: true starts over). The job can also wait in the Lab's queue
// (kind "fit").
//
// POST /api/lab/fit/plan { form } and POST /api/lab/fit { form, unload }. form: { model (a Lab brain id), lessons (a
// lesson set, optional), drive ("auto" | "on" | "off"), cacheMB, warmMB, fresh }. Run kind "fit".

use crate::js::{self, get};
use crate::lab::lab_dir;
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_quiz::Asker;
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, start_server, Job, JobEnd, Log, Serve};
use crate::lab_spec::{self, Said, Spec};
use crate::lab_view::run_view;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;
/// The card's share for hot experts when the form names none (MiB), as the chat engine's own cache.
pub const CACHE_MIB: u64 = 4096;
/// RAM kept free while experts come from the drive (MiB): the floor every job on the owner's computers keeps.
pub const RAM_FLOOR_MIB: u64 = 3072;
/// The three fixed answers every test writes (no thinking, at most 128 words each).
pub const PROBES: [&str; 3] = [
    "Explain in four sentences how a hash map handles two keys that land in the same bucket.",
    "Write a Python function that returns the n-th Fibonacci number without recursion.",
    "List five things to check before replacing a laptop's battery yourself.",
];

/// The hot-expert ranking file Lamplight reads (patch 0016): a header with the engine's brain fingerprint, then one
/// `<layer> <expert> <count>` line per expert that was picked.
pub fn ranking_text(fingerprint: &str, stamp: u64, picks: &crate::lab_cut::Counts) -> String {
    let mut out = format!("bob-moe-ranking 2 {fingerprint} {stamp}\n");
    for (l, row) in picks.iter().enumerate() {
        let Some(row) = row else { continue };
        for (e, n) in row.iter().enumerate() {
            if *n > 0.0 {
                out.push_str(&format!("{l} {e} {}\n", *n as u64));
            }
        }
    }
    out
}

/// The 16-hex brain fingerprint from the engine's marked lines (`MoE cache brain fingerprint = <hex>`).
pub fn fingerprint(marks: &[String]) -> Option<String> {
    marks.iter().find_map(|l| {
        let (_, rest) = l.split_once("MoE cache brain fingerprint")?;
        let hex: String = rest.trim_start_matches([' ', '=', ':']).chars().take_while(char::is_ascii_hexdigit).collect();
        (hex.len() == 16).then_some(hex)
    })
}

/// How much of `b`'s words match `a`'s from the start, 0 to 1 (1: the same answer).
pub fn same_share(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.trim().chars().collect(), b.trim().chars().collect());
    let most = a.len().max(b.len());
    if most == 0 {
        return 1.0;
    }
    a.iter().zip(&b).take_while(|(x, y)| x == y).count() as f64 / most as f64
}

/// Whether the model needs the drive: bigger than the RAM (less 6 GB for everything else) plus most of the card, as
/// the chat engine decides it (engine/args.rs bigger_than_memory).
pub fn needs_drive(size: f64, total_ram: f64, card_gb: f64) -> bool {
    let ram = total_ram - 6e9;
    ram > 0.0 && size > ram + card_gb * 1e9 * 0.8
}

/// The engine keys and flags for one test. `ranking`: the hot-expert ranking (None while it is being made).
pub fn engine_setup(drive: bool, cache_mib: u64, warm_mib: u64, ranking: Option<&Path>, reroute: bool, adapter: Option<&Path>) -> (Vec<String>, Vec<(String, String)>) {
    let mut args = vec!["--moe-cache-mib".to_string(), cache_mib.to_string()];
    let mut env: Vec<(String, String)> = vec![];
    if let Some(r) = ranking {
        env.push(("LLAMA_MOE_CACHE_RANKING".into(), js::ps(r)));
    }
    if drive {
        env.push(("LLAMA_EXPERT_READ_WHOLE".into(), "1".into()));
        env.push(("LLAMA_MOE_RAM_FLOOR_MIB".into(), RAM_FLOOR_MIB.to_string()));
        if ranking.is_some() && warm_mib > 0 {
            env.push(("LLAMA_EXPERT_WARM_MIB".into(), warm_mib.to_string()));
        }
    }
    if reroute {
        if drive {
            env.push(("LLAMA_MOE_STANDIN".into(), "drive".into()));
        } else {
            env.push(("LLAMA_MOE_STANDIN".into(), "rank".into()));
            env.push(("LLAMA_MOE_STANDIN_MAX".into(), "2".into()));
        }
    }
    if let Some(a) = adapter {
        args.extend(["--lora".to_string(), js::ps(a)]);
    }
    (args, env)
}

/// A planned fit: what it will run, or why it can't start.
pub struct FitPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub name: String,
    pub slug: String,
    pub model: PathBuf,
    pub model_id: Value,
    pub lessons: Option<PathBuf>,
    pub drive: bool,
    pub cache_mib: u64,
    pub warm_mib: u64,
    pub fresh: bool,
    pub work: PathBuf,
    pub steps: Vec<Value>,
    pub spec: Option<Spec>,
    pub heal: Option<(PathBuf, Vec<String>)>,
    pub adapter: PathBuf,
}

fn whole(v: Option<&Value>, lo: f64, hi: f64) -> Option<u64> {
    let n = js::number(v);
    (n.is_finite() && n >= lo && n <= hi).then_some(n.round() as u64)
}

pub fn plan(b: &Brain, form: Option<&Value>) -> FitPlan {
    let cfg = b.cfg();
    let form = form.cloned().unwrap_or(json!({}));
    let mut p = FitPlan {
        problems: vec![], notes: vec![], name: String::new(), slug: String::new(), model: PathBuf::new(), model_id: Value::Null, lessons: None, drive: false,
        cache_mib: whole(get(&form, "cacheMB"), 256.0, 65536.0).unwrap_or(CACHE_MIB), warm_mib: whole(get(&form, "warmMB"), 0.0, 262144.0).unwrap_or(0),
        fresh: get(&form, "fresh") == Some(&json!(true)), work: PathBuf::new(), steps: vec![], spec: None, heal: None, adapter: PathBuf::new(),
    };
    let brain = crate::lab_plans::brain_by_id(&cfg, &b.machine, get(&form, "model"));
    let Some(brain) = brain else {
        p.problems.push("Choose a model to fit.".into());
        return p;
    };
    p.model_id = brain["id"].clone();
    p.model = PathBuf::from(js::string_or_empty(get(&brain, "gguf")));
    let facts = crate::lab_view::inspect(&brain).ok().flatten().unwrap_or_default();
    let experts = js::number(facts.get("experts"));
    if !(experts > 1.0) {
        p.problems.push("This model has no experts to place. Fit a big model works on mixture-of-experts models only.".into());
    }
    if !crate::lab_view::brain_engine(&cfg, &b.machine).found {
        p.problems.push("Fit a big model needs Lamplight (Brain Engine) for the expert trace, the hot-expert ranking and reroute. Install it in Settings, Engines.".into());
    }
    p.name = js::slice(&js::string_or_empty(get(&brain, "name")), 60);
    p.slug = slug_of(Some(&json!(p.name)));
    p.work = lab_dir(&cfg).join("fit").join(&p.slug);
    let size = std::fs::metadata(&p.model).map(|m| m.len() as f64).unwrap_or(0.0);
    let total = b.machine.total_mem.map(|m| m as f64).unwrap_or(0.0);
    p.drive = match js::string_or_empty(get(&form, "drive")).as_str() {
        "on" => true,
        "off" => false,
        _ => needs_drive(size, total, crate::engine::extras::card_gb(&cfg)),
    };
    if p.drive {
        if p.warm_mib == 0 && total > 0.0 {
            // What the RAM holds after everything else and the floor, for the busiest experts not on the card.
            p.warm_mib = (((total - 6e9) / (1024.0 * 1024.0)) as i64 - RAM_FLOOR_MIB as i64).max(0) as u64;
        }
        p.notes.push(format!(
            "The model ({:.1} GB) is bigger than this computer's memory, so the busiest experts go on the card, the next busiest stay in RAM ({} MB) and the rest are read from the drive when picked. {} MB of RAM stays free.",
            size / GB,
            p.warm_mib,
            RAM_FLOOR_MIB
        ));
    }
    let lessons = js::string_or_empty(get(&form, "lessons"));
    if !lessons.is_empty() {
        match lab_spec::lesson_file(&cfg, &lessons, false) {
            Ok(f) => p.lessons = Some(f),
            Err(e) => p.problems.push(e),
        }
    } else {
        p.notes.push("No lesson set chosen: the hot experts are found on the Lab's built-in text. A lesson set like your own work finds them better.".into());
    }
    p.steps = vec![
        json!({ "id": "count", "label": "Find the hot experts" }),
        json!({ "id": "off", "label": "Test with reroute off" }),
        json!({ "id": "on", "label": "Test with reroute on" }),
    ];
    p.adapter = p.work.join(format!("{}-heal.adapter.gguf", p.slug));
    match lab_spec::spec(&cfg, "fit-heal") {
        Ok(spec) => {
            if spec.ready {
                match lab_spec::program(&cfg, &b.machine, &spec) {
                    Ok((exe, pre)) => {
                        let mut fields = spec.clean(get(&form, "settings"));
                        let ranking = p.work.join("hot-experts.ranking");
                        for (k, v) in [("model", js::ps(&p.model)), ("ranking", js::ps(&ranking)), ("lessons", p.lessons.as_ref().map(|l| js::ps(l)).unwrap_or_default()), ("out", js::ps(&p.adapter)), ("report", js::ps(&p.work.join("heal-report.json"))), ("work", js::ps(&p.work)), ("drive", p.drive.to_string())] {
                            fields.insert(k.into(), json!(v));
                        }
                        match lab_spec::fill(&spec.args, &fields) {
                            Ok(a) => p.heal = Some((exe, pre.into_iter().chain(a).collect())),
                            Err(e) => p.problems.push(e),
                        }
                    }
                    Err(e) => p.problems.push(e),
                }
                let label = if spec.step_label.is_empty() { "Heal the stand-in experts".to_string() } else { spec.step_label.clone() };
                p.steps.push(json!({ "id": "heal", "label": label }));
                p.steps.push(json!({ "id": "after", "label": "Test again with the heal adapter" }));
            } else {
                p.notes.push(format!("{} The tests run now; the heal and the test after it join once the recipe is in.", spec.waiting));
            }
            p.notes.extend(spec.notes.iter().cloned());
            p.spec = Some(spec);
        }
        Err(e) => p.notes.push(e),
    }
    if !p.fresh {
        let st = state(&p);
        let kept: Vec<String> = p.steps.iter().filter(|s| st.get(js::string_or_empty(s.get("id")).as_str()).is_some()).map(|s| js::string_or_empty(s.get("label"))).collect();
        if !kept.is_empty() {
            p.notes.push(format!("Picks up where it stopped: {} already done.", kept.join(", ")));
        }
    }
    p
}

/// What makes the saved steps still good: the same file (size and time) and the same placement.
fn key_of(p: &FitPlan) -> Value {
    let m = std::fs::metadata(&p.model).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
    json!({ "model": js::ps(&p.model), "size": m.map(|m| m.len()).unwrap_or(0), "mtime": t, "drive": p.drive, "cacheMB": p.cache_mib, "warmMB": p.warm_mib, "lessons": p.lessons.as_ref().map(|l| js::ps(l)) })
}

/// The finished steps saved for this plan (empty when the model or placement changed).
fn state(p: &FitPlan) -> Map<String, Value> {
    let saved = js::read_json(&p.work.join("state.json")).unwrap_or(Value::Null);
    if saved.get("key") != Some(&key_of(p)) {
        return Map::new();
    }
    saved.get("done").and_then(Value::as_object).cloned().unwrap_or_default()
}

fn save_state(p: &FitPlan, done: &Map<String, Value>) -> Result<(), String> {
    write_json(&p.work.join("state.json"), &json!({ "key": key_of(p), "done": done })).map_err(|e| e.to_string())
}

fn plan_view(p: &FitPlan) -> Value {
    json!({
        "problems": p.problems, "notes": p.notes, "name": p.name, "drive": p.drive, "cacheMB": p.cache_mib, "warmMB": p.warm_mib,
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"] })).collect::<Vec<_>>(),
        "spec": p.spec.as_ref().map(|s| s.view(&Map::new())).unwrap_or(Value::Null),
        "adapter": if p.heal.is_some() { json!(js::ps(&p.adapter)) } else { Value::Null },
    })
}

/// POST /api/lab/fit/plan { form }.
pub fn plan_route(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(plan_view(&plan(b, get(&bd, "form"))))
}

/// POST /api/lab/fit { form, unload }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match start_fit(b, get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_fit(b: &Brain, form: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan(b, form);
    if let Some(first) = p.problems.first() {
        return Err(first.clone());
    }
    b.lab.free_peek();
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let run = json!({
        "id": id, "kind": "fit", "name": format!("{} fitted", p.name), "slug": p.slug, "from": p.model_id, "fromName": p.name, "state": "running", "at": js::num(now),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect::<Vec<_>>(),
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "fit".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-fit".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, p, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

fn mark(b: &Brain, id: &str, i: usize, state: &str) {
    let cfg = b.cfg();
    b.lab.tell(b, &cfg, id, |r| {
        r["steps"][i]["state"] = json!(state);
        if state == "running" {
            r["step"] = r["steps"][i]["id"].clone();
            r["stepLabel"] = r["steps"][i]["label"].clone();
            r["progress"] = json!(0);
        } else {
            r["progress"] = json!(100);
        }
    });
}

/// One test: the fixed answers (speed and words) and the quick jobs, on a server started with `setup`.
fn test(b: &Brain, p: &FitPlan, setup: (Vec<String>, Vec<(String, String)>), want: Option<&str>, stop: &Signal, log: Log, progress: &dyn Fn(f64)) -> Result<Value, String> {
    let cfg = b.cfg();
    let be = crate::lab_view::brain_engine(&cfg, &b.machine).path;
    let mut env = child_env(b);
    env.extend(setup.1.iter().cloned());
    let srv = start_server(&be, &js::ps(&p.model), Serve { args: setup.0.clone(), ..Serve::default() }, &env, stop, log)?;
    let marks = srv.marks();
    for m in &marks {
        log(&format!("engine: {m}"));
    }
    if let Some(w) = want {
        if !marks.iter().any(|m| m.contains(w)) {
            return Err(format!("Lamplight didn't turn on {w}. The Lab's engine is too old for this step; update it in Settings, Engines."));
        }
    }
    if marks.iter().any(|m| m.contains("NOT USED") || m.contains("NOT PINNED")) {
        log("engine: the hot-expert ranking was refused; the test runs with the engine's own placement");
    }
    let gen = json!({ "temperature": 0 });
    let asker = Asker { port: srv.port, stop, gen: Some(&gen), repeat: 0 };
    let mut answers = vec![];
    let mut tps = vec![];
    for (i, q) in PROBES.iter().enumerate() {
        let a = asker.ask(&[json!({ "role": "user", "content": q })], None, 128)?;
        tps.push(a.tps);
        answers.push(a.content);
        progress((i + 1) as f64 / (PROBES.len() + 1) as f64);
    }
    let dir = lab_dir(&cfg);
    let qc = crate::lab_quality::quick_check(&dir);
    let ids = crate::lab_quality::quick_ids(&qc);
    let (pack, _) = crate::lab_quality::quick_pack(&dir, &ids);
    let items = pack["items"].as_array().map(Vec::len).unwrap_or(0);
    let mut jobs = Value::Null;
    if items > 0 {
        let (mut passed, mut of) = (0usize, 0usize);
        crate::lab_packs::run_my_pack_with(&asker, &pack, None, &mut |d, t| progress((PROBES.len() as f64 + d as f64 / t.max(1) as f64) / (PROBES.len() + 1) as f64), &mut |v| {
            of += 1;
            if get(&v, "ok") == Some(&json!(true)) {
                passed += 1;
            }
        })?;
        jobs = json!({ "passed": passed, "of": of });
    }
    drop(srv);
    let mean = if tps.is_empty() { 0.0 } else { tps.iter().sum::<f64>() / tps.len() as f64 };
    Ok(json!({ "tps": js::num(js::round(mean * 10.0) / 10.0), "answers": answers, "jobs": jobs, "engine": marks }))
}

fn go(b: &Brain, id: &str, p: FitPlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(p.work.clone());
    let log: Log = &log_fn;
    let progress = |x: f64| {
        let r = lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x.clamp(0.0, 1.0))));
        lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
    };
    let res = (|| -> Result<Value, String> {
        std::fs::create_dir_all(&p.work).map_err(|e| e.to_string())?;
        let mut done = if p.fresh { Map::new() } else { state(&p) };
        let ranking = p.work.join("hot-experts.ranking");
        let at = |k: &str| p.steps.iter().position(|s| s["id"] == json!(k)).unwrap_or(0);
        // 1. The hot experts.
        if done.contains_key("count") && js::exists(&ranking) {
            mark(b, id, at("count"), "done");
        } else {
            mark(b, id, at("count"), "running");
            let text = match &p.lessons {
                Some(f) => std::fs::read_to_string(f).map_err(|e| e.to_string())?,
                None => js::string(crate::lab_quiz::tables()["ladder"]["texts"].get("score")),
            };
            let pieces = crate::lab_reap::pieces(&text, 2000, 60);
            let be = crate::lab_view::brain_engine(&cfg, &b.machine).path;
            let mut env = child_env(b);
            let (args, more) = engine_setup(p.drive, p.cache_mib, 0, None, false, None);
            env.extend(more);
            let srv = start_server(&be, &js::ps(&p.model), Serve { args, ..Serve::default() }, &env, stop, log)?;
            let fp = fingerprint(&srv.marks()).ok_or("Lamplight didn't print the model's expert fingerprint, so it can't place hot experts (it needs the hot-expert ranking, patch 0016). Update the Lab's engine in Settings, Engines.")?;
            log(&format!("fit: reading {} pieces for the expert picks", pieces.len()));
            let scores = crate::lab_reap::score_with(srv.port, &pieces, false, stop, &progress)?;
            drop(srv);
            std::fs::write(&ranking, ranking_text(&fp, js::now_ms() as u64, &scores.picks)).map_err(|e| e.to_string())?;
            let picked: usize = scores.picks.iter().flatten().map(|r| r.iter().filter(|n| **n > 0.0).count()).sum();
            let all: usize = scores.picks.iter().flatten().map(Vec::len).sum();
            done.insert("count".into(), json!({ "pieces": scores.pieces, "experts": scores.experts, "picked": picked, "of": all, "fingerprint": fp }));
            save_state(&p, &done)?;
            mark(b, id, at("count"), "done");
        }
        // 2 and 3. Reroute off, then on.
        let standin = if p.drive { "drive" } else { "rank" };
        for (k, reroute) in [("off", false), ("on", true)] {
            if done.contains_key(k) {
                mark(b, id, at(k), "done");
                continue;
            }
            mark(b, id, at(k), "running");
            let want = reroute.then_some("stand-ins ON");
            let r = test(b, &p, engine_setup(p.drive, p.cache_mib, p.warm_mib, Some(&ranking), reroute, None), want, stop, log, &progress)?;
            done.insert(k.into(), r);
            save_state(&p, &done)?;
            mark(b, id, at(k), "done");
        }
        // 4 and 5. The heal, as an adapter, and the test with it.
        if let Some((exe, args)) = &p.heal {
            if !(done.contains_key("heal") && js::exists(&p.adapter)) {
                mark(b, id, at("heal"), "running");
                let report = p.work.join("heal-report.json");
                let _ = std::fs::remove_file(&report);
                let label = js::string_or_empty(p.steps[at("heal")].get("label"));
                let (_, env_more) = engine_setup(p.drive, p.cache_mib, p.warm_mib, Some(&ranking), true, None);
                let mut env = child_env(b);
                env.extend(env_more);
                lab_spec::run(exe, args, &env, stop, log, &|s| match s {
                    Said::Progress(x) => progress(x),
                    Said::Step(w) => {
                        let r = lab.update(&cfg, id, |r| r["stepLabel"] = json!(format!("{label}: {w}")));
                        lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
                    }
                    Said::Other => {}
                })?;
                let heal = lab_spec::read_report(&report)?;
                if !js::exists(&p.adapter) {
                    return Err(format!("The heal ended without writing the adapter ({}).", js::ps(&p.adapter)));
                }
                done.insert("heal".into(), heal);
                save_state(&p, &done)?;
            }
            mark(b, id, at("heal"), "done");
            if !done.contains_key("after") {
                mark(b, id, at("after"), "running");
                let r = test(b, &p, engine_setup(p.drive, p.cache_mib, p.warm_mib, Some(&ranking), true, Some(&p.adapter)), Some("stand-ins ON"), stop, log, &progress)?;
                done.insert("after".into(), r);
                save_state(&p, &done)?;
            }
            mark(b, id, at("after"), "done");
        }
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let off_words: Vec<String> = done["off"]["answers"].as_array().map(|a| a.iter().map(|x| js::string_or_empty(Some(x))).collect()).unwrap_or_default();
        let row = |k: &str, label: &str| -> Option<Value> {
            let r = done.get(k)?;
            let words: Vec<String> = r["answers"].as_array().map(|a| a.iter().map(|x| js::string_or_empty(Some(x))).collect()).unwrap_or_default();
            let same = if words.is_empty() { 1.0 } else { words.iter().zip(&off_words).map(|(a, b)| same_share(b, a)).sum::<f64>() / words.len() as f64 };
            Some(json!({ "id": k, "label": label, "tps": r["tps"], "jobs": r["jobs"], "same": js::num(js::round(same * 1000.0) / 1000.0) }))
        };
        let rows: Vec<Value> = [row("off", "Reroute off"), row("on", "Reroute on"), row("after", "Reroute on, heal adapter")].into_iter().flatten().collect();
        let report = json!({
            "fit": {
                "drive": p.drive, "cacheMB": p.cache_mib, "warmMB": p.warm_mib, "reroute": standin, "ranking": js::ps(&ranking),
                "hot": done.get("count").cloned().unwrap_or(Value::Null),
                "adapter": if done.contains_key("heal") { json!(js::ps(&p.adapter)) } else { Value::Null },
                "heal": done.get("heal").cloned().unwrap_or(Value::Null),
                "rows": rows,
            },
            "at": js::num(js::now_ms().floor()),
        });
        write_json(&p.work.join("lab-report.json"), &report).map_err(|e| e.to_string())?;
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "gguf": js::ps(&p.model), "adapter": if done.contains_key("heal") { json!(js::ps(&p.adapter)) } else { Value::Null } });
            r["report"] = report.clone();
        });
        Ok(report)
    })();
    match res {
        Ok(_) => {
            lab.tell(b, &cfg, id, |r| {
                r["state"] = json!("done");
                r["step"] = json!("");
                r["stepLabel"] = json!("");
            });
            lab.end(id);
            lab.broadcast(b, json!({ "type": "lab-done", "name": format!("{} fitted", p.name), "ok": true }));
        }
        Err(e) => fail(b, (id, format!("{} fitted", p.name).as_str()), &e, stop, "You stopped it. Start it again to pick up from the step it stopped in.", log),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ranking_file_lists_picked_experts_under_the_fingerprint() {
        let picks = vec![Some(vec![3.0, 0.0, 1.0]), None, Some(vec![0.0, 2.0, 0.0])];
        assert_eq!(ranking_text("0123456789abcdef", 7, &picks), "bob-moe-ranking 2 0123456789abcdef 7\n0 0 3\n0 2 1\n2 1 2\n");
    }

    #[test]
    fn the_fingerprint_is_read_from_the_engine_line() {
        let marks = vec!["!!! MoE stand-ins ON".to_string(), "llama: MoE cache brain fingerprint = 00ff00ff00ff00ff (48 layers)".to_string()];
        assert_eq!(fingerprint(&marks).as_deref(), Some("00ff00ff00ff00ff"));
        assert_eq!(fingerprint(&["MoE cache brain fingerprint = 12".to_string()]), None);
    }

    #[test]
    fn answers_compare_from_the_start() {
        assert_eq!(same_share("Paris it is", "Paris it is"), 1.0);
        assert_eq!(same_share("abcd", "abxx"), 0.5);
        assert_eq!(same_share("", ""), 1.0);
    }

    #[test]
    fn the_drive_is_used_only_when_the_model_does_not_fit() {
        assert!(!needs_drive(20e9, 32e9, 16.0));
        assert!(needs_drive(60e9, 32e9, 16.0));
        assert!(!needs_drive(60e9, 0.0, 16.0), "unknown RAM never forces the drive");
    }

    #[test]
    fn reroute_and_tiers_set_the_engine_keys() {
        let r = Path::new("hot.ranking");
        let (args, env) = engine_setup(true, 4096, 8000, Some(r), true, Some(Path::new("a.gguf")));
        assert_eq!(args, ["--moe-cache-mib", "4096", "--lora", "a.gguf"]);
        let has = |k: &str, v: &str| env.iter().any(|(a, b)| a == k && b == v);
        assert!(has("LLAMA_MOE_CACHE_RANKING", "hot.ranking") && has("LLAMA_EXPERT_WARM_MIB", "8000") && has("LLAMA_EXPERT_READ_WHOLE", "1"));
        assert!(has("LLAMA_MOE_STANDIN", "drive") && has("LLAMA_MOE_RAM_FLOOR_MIB", "3072"));
        let (_, env) = engine_setup(false, 4096, 0, Some(r), true, None);
        assert!(env.iter().any(|(a, b)| a == "LLAMA_MOE_STANDIN" && b == "rank"));
        assert!(!env.iter().any(|(a, _)| a == "LLAMA_EXPERT_READ_WHOLE"), "no drive tier when the model fits");
        let (_, env) = engine_setup(false, 4096, 0, None, false, None);
        assert!(env.is_empty());
    }
}
