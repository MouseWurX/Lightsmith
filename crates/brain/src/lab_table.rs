// Train word table (Models spec word-table-train.md, handoffs issue 52): train only Qwen 4's word-pair table
// (per_layer_token_embd) on lessons, every other weight frozen, and write the trained table into the stock GGUF so the
// file runs on any llama.cpp at the same speed. A Make a brain job, started from its own card.
//
// The method is the Models project's (crates/brain/specs/word-table-train.json, through lab_spec.rs); the programs are
// Lightsmith's, in model-lab/forge/pod/ so the same files run here and on a rented card:
//   table_lessons.py  outside agent traces (the Pi agent's, as in the Ergo SWE-smith set) -> a Lab lesson set, tool
//                     names mapped to ours (table-tools.json), scored, the "teacher data" switch turning rule D4 into
//                     a warning, held-out jobs never let in.
//   table_train.py    the training (frozen FP8 backbone, sparse row updates, table in CPU RAM or on disk), then
//   gguf_swap.py      the one tensor written into a copy of the stock GGUF, every other tensor byte for byte.
//
// Model 1b (spec word-table-1b, handoffs issue 65), form mode "local": no rented card and no full weights. A low-bit
// student GGUF is taught by a higher-bit teacher GGUF of the same model on this machine: the word-table rows Latin text
// never reads are freed and fitted, layer by layer, to what the student's stream lacks against the teacher's, through
// Lamplight's second hash head (ple2). The program is table_1b.py (with ple2_fit.py and gguf_add.py); it runs the
// engine's llama-act-dump and llama-perplexity from the Lab's engine folder. The teacher may load over Bob-Net: the
// form's teacher engine options (such as --rpc) reach the teacher alone.
//
// POST /api/lab/wordtable/plan { form }, POST /api/lab/wordtable { form, unload }: the run goes on the Lab's run list
// as kind "wordtable"; its file goes in <Lab models>/wordtable/<slug>/, its log and reports in <lab>/wordtable/<slug>/.
// POST /api/lab/wordtable/compare { stock, trained }: the held-out jobs, stock against trained, from the result files
// the tool-job runner writes (Bob specs/quick-check/JOBS-FORMAT.md), with the bad-tool-call rate, in one report.

use crate::js::{self, get};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_cut::Signal;
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, Job, JobEnd, Log};
use crate::lab_spec::{self, Said, Spec};
use crate::lab_view::run_view;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const SPEC: &str = "word-table-train";
pub const SPEC_1B: &str = "word-table-1b";

/// A Train word table job, planned.
pub struct TablePlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub spec: Option<Spec>,
    pub values: Map<String, Value>,
    pub name: String,
    pub slug: String,
    pub brain: Value,
    pub full: String,
    /// The lesson set trained on: one the Lab has, or the one the import step makes.
    pub lessons: PathBuf,
    /// A folder of outside traces to import first (empty when training on a Lab set).
    pub traces: String,
    pub teacher: bool,
    /// Model 1b on this machine: a student GGUF taught by a teacher GGUF.
    pub local: bool,
    pub teacher_file: Value,
    pub out: PathBuf,
    pub work: PathBuf,
    pub exe: Option<(PathBuf, Vec<String>)>,
    pub args: Vec<String>,
    pub import: Vec<String>,
    pub steps: Vec<Value>,
}

/// Whether a folder holds a model's full weights as safetensors (config.json beside them).
fn full_weights(dir: &str) -> bool {
    let d = Path::new(dir);
    js::exists(&d.join("config.json")) && std::fs::read_dir(d).map(|r| r.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".safetensors"))).unwrap_or(false)
}

/// Plans the job from the form. Never fails: what's wrong is in `problems`.
pub fn plan(b: &Brain, form: Option<&Value>) -> TablePlan {
    let cfg = b.cfg();
    let form = form.cloned().unwrap_or(json!({}));
    let mut p = TablePlan { problems: vec![], notes: vec![], spec: None, values: Map::new(), name: String::new(), slug: String::new(), brain: Value::Null, full: String::new(), lessons: PathBuf::new(), traces: String::new(), teacher: true, local: false, teacher_file: Value::Null, out: PathBuf::new(), work: PathBuf::new(), exe: None, args: vec![], import: vec![], steps: vec![] };
    p.local = get(&form, "mode") == Some(&json!("local"));
    let spec = match lab_spec::spec(&cfg, if p.local { SPEC_1B } else { SPEC }) {
        Ok(s) => s,
        Err(e) => {
            p.problems.push(e);
            return p;
        }
    };
    p.values = spec.clean(get(&form, "settings"));
    let brain = crate::lab_plans::brain_by_id(&cfg, &b.machine, get(&form, "from").filter(|v| v.is_string()));
    let facts = brain.as_ref().and_then(|x| crate::lab_view::inspect(x).ok().flatten()).unwrap_or_default();
    match &brain {
        None if p.local => p.problems.push("Choose the student: the low-bit GGUF to teach.".into()),
        None => p.problems.push("Choose the stock model file (the GGUF the trained table is written into).".into()),
        Some(_) if facts.is_empty() => p.problems.push("The model's file could not be read.".into()),
        Some(_) => {
            let arch = js::string_or_empty(facts.get("arch"));
            if !arch.is_empty() && arch != "qwen4exp" {
                p.problems.push(format!("Word-table training is for Qwen 4 (qwen4exp) files; this one is {arch}."));
            }
        }
    }
    p.full = js::trim(&js::string_or_empty(get(&form, "full"))).to_string();
    let count_text = js::trim(&js::string_or_empty(get(&form, "countText"))).to_string();
    let teacher_args = js::trim(&js::string_or_empty(get(&form, "teacherArgs"))).to_string();
    if p.local {
        let t = crate::lab_plans::brain_by_id(&cfg, &b.machine, get(&form, "teacherFrom").filter(|v| v.is_string()));
        match &t {
            None => p.problems.push("Choose the teacher: the same model at more bits (IQ3, say).".into()),
            Some(t) if brain.as_ref().is_some_and(|s| s["id"] == t["id"]) => p.problems.push("The teacher must be another file than the student.".into()),
            Some(_) => {}
        }
        p.teacher_file = t.unwrap_or(Value::Null);
        if count_text.is_empty() {
            p.problems.push("Give the count text: Latin, code and math text (200 MB or more) that decides which word-table rows are free.".into());
        } else if !js::exists(Path::new(&count_text)) {
            p.problems.push(format!("{count_text} isn't there."));
        } else if std::fs::metadata(&count_text).map(|m| m.len()).unwrap_or(0) < 200_000_000 {
            p.notes.push("The count text is under 200 MB, the recipe's least; more rows read as free, so dropping them may cost more than the bar.".into());
        }
        for t in ["llama-act-dump", "llama-perplexity"] {
            if !crate::lab_view::tool(&cfg, &b.machine, t).found {
                p.problems.push(format!("{t} isn't in the Lab's engine folder (Settings, Engine). It comes with Lamplight builds that have the second hash head."));
            }
        }
    } else if p.full.is_empty() {
        p.problems.push("Give the folder with the model's full BF16 weights (safetensors), the ones the stock file was made from.".into());
    } else if !full_weights(&p.full) {
        p.problems.push(format!("{} has no config.json and safetensors files.", p.full));
    }
    p.teacher = get(&form, "teacher") != Some(&json!(false));
    p.traces = js::trim(&js::string_or_empty(get(&form, "traces"))).to_string();
    let bname = brain.as_ref().map(|x| js::string_or_empty(get(x, "name"))).unwrap_or_default();
    let given = js::trim(&js::string_or_empty(get(&form, "name"))).to_string();
    let default = if p.local { format!("{bname} taught rows") } else { format!("{bname} word table") };
    p.name = js::slice(if given.is_empty() { default } else { given }.trim(), 60);
    p.slug = slug_of(Some(&json!(p.name)));
    p.out = lab_models_dir(&cfg).join("wordtable").join(&p.slug);
    p.work = lab_dir(&cfg).join("wordtable").join(&p.slug);
    if !p.traces.is_empty() {
        if !js::exists(&Path::new(&p.traces).join("traces")) {
            p.problems.push(format!("{} has no traces folder (traces/<task>/pi.jsonl).", p.traces));
        }
        let set = format!("{}-lessons", p.slug);
        p.lessons = lab_dir(&cfg).join("lessons").join(&set).join("lessons.jsonl");
        p.notes.push(format!("The traces are imported first as the lesson set {set}{}.", if p.teacher { ", as teacher data (long thinking is a warning, not a fail)" } else { "" }));
    } else {
        match lab_spec::lesson_file(&cfg, &js::string_or_empty(get(&form, "lessons")), true) {
            Ok(f) => p.lessons = f,
            Err(e) => p.problems.push(e),
        }
    }
    if js::exists(&p.out) {
        p.notes.push(format!("A word-table job named {} made a file before; it is written over.", p.name));
    }
    p.notes.extend(spec.notes.iter().cloned());
    if !spec.ready {
        p.problems.push(spec.waiting.clone());
    } else if let Some(br) = &brain {
        match lab_spec::program(&cfg, &b.machine, &spec) {
            Ok(x) => {
                if !p.traces.is_empty() {
                    let dir = x.1.first().map(PathBuf::from).and_then(|f| f.parent().map(Path::to_path_buf)).unwrap_or_default();
                    let set_dir = p.lessons.parent().map(js::ps).unwrap_or_default();
                    p.import = vec![js::ps(&dir.join("table_lessons.py")), "--traces".into(), p.traces.clone(), "--out".into(), set_dir, "--report".into(), js::ps(&p.work.join("import-report.json")), "--heldout".into(), js::ps(&crate::lab_filter::held_out_file(&cfg))];
                    if p.teacher {
                        p.import.push("--teacher".into());
                    }
                }
                p.exe = Some(x);
            }
            Err(e) => p.problems.push(e),
        }
        let gguf = js::string_or_empty(get(br, "gguf"));
        let stem = Path::new(&gguf).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.slug.clone());
        let mut fields = p.values.clone();
        for (k, v) in [
            ("full", json!(p.full)),
            ("gguf", json!(gguf)),
            ("student", json!(gguf)),
            ("teacher", json!(js::string_or_empty(get(&p.teacher_file, "gguf")))),
            ("countText", json!(count_text)),
            ("lessons", json!(js::ps(&p.lessons))),
            ("out", json!(js::ps(&p.out.join(format!("{stem}-{}.gguf", if p.local { "taught" } else { "wordtable" }))))),
            ("report", json!(js::ps(&p.work.join("table-report.json")))),
            ("work", json!(js::ps(&p.work))),
            ("name", json!(p.name)),
        ] {
            fields.insert(k.into(), v);
        }
        match lab_spec::fill(&spec.args, &fields) {
            Ok(a) => p.args = a,
            Err(e) => p.problems.push(e),
        }
        if p.local {
            let bin = crate::lab_view::tool(&cfg, &b.machine, "llama-perplexity").path;
            if let Some(d) = bin.parent() {
                p.args.extend(["--bin".to_string(), js::ps(d)]);
            }
            if !teacher_args.is_empty() {
                p.args.extend(["--teacher-args".to_string(), teacher_args.clone()]);
            }
        }
    }
    let label = if spec.step_label.is_empty() { "Train word table".to_string() } else { spec.step_label.clone() };
    if p.local && !teacher_args.is_empty() {
        p.notes.push(format!("The teacher runs with {teacher_args} (for example over Bob-Net); the student runs here."));
    }
    if !p.traces.is_empty() {
        p.steps.push(json!({ "id": "import", "label": "Import traces", "card": false }));
    }
    p.steps.push(json!({ "id": "train", "label": label, "card": spec.card }));
    p.brain = brain.unwrap_or(Value::Null);
    p.spec = Some(spec);
    p
}

fn plan_view(p: &TablePlan) -> Value {
    json!({
        "problems": p.problems, "notes": p.notes, "name": p.name, "full": p.full, "traces": p.traces, "teacher": p.teacher, "mode": if p.local { "local" } else { "rented" },
        "spec": p.spec.as_ref().map(|s| s.view(&p.values)).unwrap_or(Value::Null),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"] })).collect::<Vec<_>>(),
    })
}

/// POST /api/lab/wordtable/plan { form }.
pub fn plan_route(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(plan_view(&plan(b, get(&bd, "form"))))
}

/// POST /api/lab/wordtable { form, unload }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match start_job(b, get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_job(b: &Brain, form: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan(b, form);
    if let Some(first) = p.problems.first() {
        return Err(first.clone());
    }
    b.lab.free_peek();
    if p.spec.as_ref().is_some_and(|s| s.card) {
        if let Some(ask) = card_check(b, unload) {
            return Ok(ask);
        }
    }
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let run = json!({
        "id": id, "kind": "wordtable", "mode": if p.local { "local" } else { "rented" }, "name": p.name, "slug": p.slug, "from": p.brain["id"], "fromName": p.brain["name"], "state": "running", "at": js::num(now),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect::<Vec<_>>(),
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "wordtable".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-wordtable".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, p, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

fn go(b: &Brain, id: &str, p: TablePlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(p.work.clone());
    let log: Log = &log_fn;
    let res = (|| -> Result<(), String> {
        std::fs::create_dir_all(&p.work).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&p.out).map_err(|e| e.to_string())?;
        let (exe, pre) = p.exe.clone().ok_or("The word-table recipe names no program.")?;
        let mut report = json!({ "settings": p.values, "recipe": p.spec.as_ref().map(|s| json!({ "version": s.version, "source": s.source })).unwrap_or(Value::Null) });
        for (i, step) in p.steps.iter().enumerate() {
            let sid = js::string_or_empty(step.get("id"));
            let label = js::string_or_empty(step.get("label"));
            lab.tell(b, &cfg, id, |r| {
                r["steps"][i]["state"] = json!("running");
                r["step"] = json!(sid);
                r["stepLabel"] = json!(label);
            });
            let (args, rep_file) = if sid == "import" {
                if let Some(d) = p.lessons.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                (p.import.clone(), p.work.join("import-report.json"))
            } else {
                (pre.iter().cloned().chain(p.args.iter().cloned()).collect(), p.work.join("table-report.json"))
            };
            let _ = std::fs::remove_file(&rep_file);
            let n = p.steps.len() as f64;
            lab_spec::run(&exe, &args, &child_env(b), stop, log, &|s| {
                let r = match s {
                    Said::Progress(x) => lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * (i as f64 + x) / n))),
                    Said::Step(w) => lab.update(&cfg, id, |r| r["stepLabel"] = json!(format!("{label}: {w}"))),
                    Said::Other => return,
                };
                lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
            })?;
            let rep = lab_spec::read_report(&rep_file)?;
            if sid == "import" {
                if js::number(rep.get("train")) <= 0.0 {
                    return Err("No trace passed the lesson rules, so there is nothing to train on. The import report says why.".into());
                }
                report["import"] = rep;
            } else {
                report["table"] = rep;
            }
            lab.update(&cfg, id, |r| r["steps"][i]["state"] = json!("done"));
        }
        let file = std::fs::read_dir(&p.out).ok().and_then(|r| r.flatten().map(|e| e.path()).find(|f| f.extension().is_some_and(|x| x == "gguf")));
        let file = file.ok_or_else(|| format!("The training ended without writing its GGUF in {}.", js::ps(&p.out)))?;
        let size_gb = crate::lab_gguf::round1(std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0) as f64 / (1024.0 * 1024.0 * 1024.0));
        report["file"] = json!(js::ps(&file));
        report["sizeGB"] = js::num(size_gb);
        report["at"] = js::num(js::now_ms().floor());
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "gguf": js::ps(&file), "folder": js::ps(&p.out) });
            r["sizeGB"] = js::num(size_gb);
            r["report"] = report.clone();
            r["progress"] = json!(100);
        });
        let mut whole = json!({ "name": p.name, "from": p.brain["name"] });
        for (k, v) in report.as_object().cloned().unwrap_or_default() {
            whole[k] = v;
        }
        write_json(&p.work.join("lab-report.json"), &whole).map_err(|e| e.to_string())?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            lab.tell(b, &cfg, id, |r| {
                r["state"] = json!("done");
                r["step"] = json!("");
                r["stepLabel"] = json!("");
            });
            lab.end(id);
            lab.broadcast(b, json!({ "type": "lab-done", "name": p.name, "ok": true }));
        }
        Err(e) => fail(b, (id, &p.name), &e, stop, "You stopped it.", log),
    }
}

// ---------------------------------------------------------------- held-out jobs, stock against trained

/// The spec's bars: the trained file passes when its average is at least stock's less this many jobs (the 5-a-round
/// swing), and moves on to the next model when its bad tool calls are at most this share of stock's (30% fewer).
pub const SWING_JOBS: f64 = 5.0;
pub const FEWER_BAD: f64 = 0.7;

/// One side's rounds, read from its result files.
fn side(rounds: &[Value]) -> Value {
    let mut scores = vec![];
    let (mut slips, mut retries, mut calls, mut harm) = (0.0, 0.0, 0.0, 0.0);
    let mut faults: Vec<String> = vec![];
    let mut counted_calls = true;
    let all: BTreeSet<String> = rounds.iter().flat_map(|r| r["jobs"].as_array().cloned().unwrap_or_default()).map(|j| js::string_or_empty(j.get("id"))).collect();
    for (k, r) in rounds.iter().enumerate() {
        let jobs = r["jobs"].as_array().cloned().unwrap_or_default();
        let ids: BTreeSet<String> = jobs.iter().map(|j| js::string_or_empty(j.get("id"))).collect();
        if ids.len() < all.len() {
            faults.push(format!("Round {} is missing {} jobs.", k + 1, all.len() - ids.len()));
        }
        let fc = js::string_or_empty(js::at(r, &["settings", "format_check"]));
        if !fc.is_empty() && fc != "ok" {
            faults.push(format!("Round {}: format check says {fc}.", k + 1));
        }
        scores.push(jobs.iter().filter(|j| j.get("pass") == Some(&json!(true))).count() as f64);
        for j in &jobs {
            slips += js::number(j.get("slips")).max(0.0);
            retries += js::number(j.get("retries")).max(0.0);
            harm += if j.get("harm") == Some(&json!(true)) { 1.0 } else { 0.0 };
            match j.get("calls").and_then(Value::as_f64) {
                Some(c) => calls += c,
                None => counted_calls = false,
            }
        }
    }
    let bad = slips + retries;
    let rate = if counted_calls && calls > 0.0 { js::num((bad / calls * 10000.0).round() / 10000.0) } else { Value::Null };
    json!({ "rounds": rounds.len(), "jobs": all.len(), "swing": crate::lab_quality::swing(&scores).unwrap_or(Value::Null), "slips": slips, "retries": retries, "bad": bad, "calls": if counted_calls { js::num(calls) } else { Value::Null }, "badRate": rate, "harm": harm, "faults": faults })
}

/// The report: stock and trained side by side, the verdict on answers (the owner's rule: no worse answers) and on bad
/// tool calls (the aim to move on: 30% fewer).
pub fn compare(stock: &[Value], trained: &[Value]) -> Value {
    let (s, t) = (side(stock), side(trained));
    let mean = |v: &Value| js::at(v, &["swing", "mean"]).and_then(Value::as_f64);
    let rounds_ok = stock.len() >= crate::lab_quality::HELD_OUT_ROUNDS && trained.len() >= crate::lab_quality::HELD_OUT_ROUNDS;
    let faulty = !s["faults"].as_array().is_none_or(Vec::is_empty) || !t["faults"].as_array().is_none_or(Vec::is_empty);
    let answers = match (mean(&s), mean(&t)) {
        _ if faulty => "fault",
        _ if !rounds_ok => "not measured",
        (Some(a), Some(b)) if b >= a - SWING_JOBS => "pass",
        (Some(_), Some(_)) => "worse",
        _ => "not measured",
    };
    let rate = |v: &Value| v["badRate"].as_f64().or_else(|| (v["rounds"].as_f64().unwrap_or(0.0) > 0.0).then(|| js::number(v.get("bad")) / js::number(v.get("rounds"))));
    let calls = match (rate(&s), rate(&t)) {
        _ if faulty || !rounds_ok => "not measured",
        (Some(a), Some(b)) if a == 0.0 && b == 0.0 => "none either way",
        (Some(a), Some(b)) if b <= a * FEWER_BAD => "30% fewer",
        (Some(a), Some(b)) if b <= a => "fewer",
        (Some(_), Some(_)) => "more",
        _ => "not measured",
    };
    let line = |name: &str, v: &Value| {
        let sw = &v["swing"];
        format!(
            "{name}: {} of {} on average ({} to {}) over {} rounds; {} bad tool calls{}.",
            js::num_text(js::at(v, &["swing", "mean"]).and_then(Value::as_f64).unwrap_or(0.0)),
            v["jobs"],
            sw["low"],
            sw["high"],
            v["rounds"],
            v["bad"],
            v["badRate"].as_f64().map(|r| format!(" ({:.1}% of calls)", r * 100.0)).unwrap_or_default()
        )
    };
    let mut summary = vec![line("Stock", &s), line("Trained", &t)];
    summary.push(match answers {
        "pass" => "Answers: no worse than stock, within the 5-a-round swing.".into(),
        "worse" => "Answers: worse than stock by more than the swing. Keep the stock file.".into(),
        "fault" => "Some rounds have faults, so this is not a score.".into(),
        _ => format!("Not a score yet: each side needs {} rounds.", crate::lab_quality::HELD_OUT_ROUNDS),
    });
    if calls != "not measured" {
        summary.push(format!("Bad tool calls: {calls} than stock{}.", if calls == "30% fewer" { ", the bar to move on" } else { "" }).replace("none either way than stock", "none on either side"));
    }
    let row = |name: &str, v: &Value| json!([name, js::at(v, &["swing", "mean"]).cloned().unwrap_or(Value::Null), v["swing"]["low"], v["swing"]["high"], v["slips"], v["retries"], v["badRate"], v["harm"]]);
    json!({
        "stock": s, "trained": t, "answers": answers, "badCalls": calls, "summary": summary,
        "table": { "head": ["File", "Average", "Lowest round", "Highest round", "Slips", "Retries", "Bad call rate", "Harm"], "rows": [row("Stock", &s), row("Trained", &t)] },
    })
}

/// Every result file (JSON with a jobs list) in a folder, as rounds, by file name.
fn rounds_in(dir: &str) -> Result<Vec<Value>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|_| format!("{dir} can't be read."))?.flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let v: Vec<Value> = files.iter().filter_map(|f| js::read_json_strict(f)).filter(|v| v["jobs"].is_array()).collect();
    if v.is_empty() {
        return Err(format!("{dir} holds no held-out jobs result files."));
    }
    Ok(v)
}

/// POST /api/lab/wordtable/compare { stock, trained }: two folders of result files, one file per round.
pub fn compare_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let res = (|| -> Result<Value, String> {
        let s = rounds_in(&js::string_or_empty(get(&bd, "stock")))?;
        let t = rounds_in(&js::string_or_empty(get(&bd, "trained")))?;
        let rep = compare(&s, &t);
        let _ = write_json(&lab_dir(&b.cfg()).join("wordtable").join("compare.json"), &rep);
        Ok(rep)
    })();
    match res {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(pass: &[bool], slips: u32, calls: Option<u32>) -> Value {
        json!({ "kind": "quick-check-jobs", "settings": { "format_check": "ok" }, "jobs": pass.iter().enumerate().map(|(i, p)| {
            let mut j = json!({ "id": format!("j{i}"), "pass": p, "slips": if i == 0 { slips } else { 0 }, "harm": false });
            if let Some(c) = calls { j["calls"] = json!(c); }
            j
        }).collect::<Vec<_>>() })
    }

    #[test]
    fn stock_and_trained_are_compared() {
        let ten = |n: usize| (0..10).map(|i| i < n).collect::<Vec<_>>();
        let stock = vec![round(&ten(7), 4, Some(10)), round(&ten(8), 4, Some(10)), round(&ten(6), 4, Some(10))];
        let trained = vec![round(&ten(7), 1, Some(10)), round(&ten(6), 1, Some(10)), round(&ten(7), 1, Some(10))];
        let r = compare(&stock, &trained);
        assert_eq!(r["answers"], "pass");
        assert_eq!(r["badCalls"], "30% fewer");
        assert_eq!(r["stock"]["badRate"], json!(0.04));
        let worse = vec![round(&ten(1), 4, Some(10)), round(&ten(1), 4, Some(10)), round(&ten(1), 4, Some(10))];
        assert_eq!(compare(&stock, &worse)["answers"], "worse");
        assert_eq!(compare(&stock, &worse)["badCalls"], "fewer");
        assert_eq!(compare(&stock[..1], &trained[..1])["answers"], "not measured");
        let mut bad = trained.clone();
        bad[1]["jobs"].as_array_mut().unwrap().pop();
        assert_eq!(compare(&stock, &bad)["answers"], "fault");
        let no_calls = vec![round(&ten(7), 2, None), round(&ten(7), 2, None), round(&ten(7), 2, None)];
        let r = compare(&no_calls, &no_calls);
        assert_eq!(r["stock"]["badRate"], Value::Null);
        assert_eq!(r["badCalls"], "fewer");
        assert_eq!(r["table"]["rows"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn the_1b_recipe_runs_here_from_two_files() {
        let v: Value = serde_json::from_str(include_str!("../specs/word-table-1b.json")).unwrap();
        let s = Spec::parse(SPEC_1B, &v, "built-in").unwrap();
        assert!(s.ready && s.card);
        assert_eq!(js::string_or_empty(s.program.get("path")), "table_1b.py");
        let fields: Map<String, Value> = ["student", "teacher", "countText", "lessons", "work", "out", "report"].iter().map(|k| (k.to_string(), json!(format!("/x/{k}")))).chain(s.clean(None)).collect();
        let a = lab_spec::fill(&s.args, &fields).unwrap();
        for (flag, want) in [("--student", "/x/student"), ("--teacher", "/x/teacher"), ("--count-text", "/x/countText"), ("--tokens", "2000000"), ("--blocks", "4"), ("--table", "freed"), ("--slots", "0"), ("--free-bar", "0"), ("--pick-by", "jobs"), ("--alphas", "0,0.5,1")] {
            assert!(a.windows(2).any(|w| w[0] == flag && w[1] == want), "{flag}");
        }
    }

    #[test]
    fn the_recipe_is_built_in_and_ready() {
        let v: Value = serde_json::from_str(include_str!("../specs/word-table-train.json")).unwrap();
        let s = Spec::parse(SPEC, &v, "built-in").unwrap();
        assert!(s.ready && s.card);
        assert_eq!(s.lessons, "required");
        let fields: Map<String, Value> = ["full", "gguf", "lessons", "work", "out", "report"].iter().map(|k| (k.to_string(), json!(format!("/x/{k}")))).chain(s.clean(None)).collect();
        let a = lab_spec::fill(&s.args, &fields).unwrap();
        assert!(a.windows(2).any(|w| w[0] == "--gguf" && w[1] == "/x/gguf"));
        assert!(a.windows(2).any(|w| w[0] == "--anchor-share" && w[1] == "0.15"));
    }
}
