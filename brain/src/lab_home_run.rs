// The Forge's home ways as Lab jobs (lab-home-jobs.js startHome, goHome, homeSteps and tryRefusals; lab-refusals.js
// keptCheck, reflexCheck and writeTeachBack): mix two brains, stack layers, or take out the refusal habit, then the
// Lab test and the measurement record; and Try it first, which holds the refusal direction out at run time as a
// control vector and writes no brain.
//
// Group "lab-jobs", cut-over (POST /api/lab/home/start and /api/lab/refusals/try). The writing itself is lab_merge.rs.
// Every program a job starts (llama-cvector-generator, llama-server) is stopped when its step lets go of it, however
// the job ends.

use crate::js::{self, get};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_cut::Signal;
use crate::lab_experts;
use crate::lab_gguf::{brain_facts, read_gguf, round1};
use crate::lab_home::{plan_home, used_of, HomePlan};
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_ladder::lab_test;
use crate::lab_merge::{self, Directions};
use crate::lab_packs::declined;
use crate::lab_quiz::{tables, Asker};
use crate::lab_run::{card_check, child_env, dir_log, engine_name, fail, measure_record, new_run_id, preflight, run_tool, sha256_file, start_server, Job, JobEnd, Log, Measure, Serve};
use crate::lab_view::{run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

fn refusal_tables() -> &'static Value {
    &tables()["refusals"]
}

fn texts(k: &str) -> Vec<String> {
    refusal_tables()[k].as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect()
}

fn size_of(p: &Path) -> f64 {
    std::fs::metadata(p).map(|m| m.len() as f64).unwrap_or(0.0)
}

fn reply(r: Result<Value, Reply>) -> Reply {
    match r {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

fn bad(e: String) -> Reply {
    Reply::err(400, &e)
}

fn brain_field(h: &Option<crate::lab_home::HomeBrain>, k: &str) -> Value {
    h.as_ref().and_then(|x| x.brain.as_ref()).and_then(|b| b.get(k)).cloned().unwrap_or(Value::Null)
}

fn name_of(h: &Option<crate::lab_home::HomeBrain>) -> String {
    js::string_or_empty(Some(&brain_field(h, "name")))
}

fn gguf_of(h: &Option<crate::lab_home::HomeBrain>) -> String {
    js::string_or_empty(Some(&brain_field(h, "gguf")))
}

fn facts_layers(p: &HomePlan) -> f64 {
    js::number(p.a.as_ref().and_then(|x| x.facts.as_ref()).and_then(|f| f.get("layers")))
}

// ---------------------------------------------------------------- the steps the home ways add (homeSteps)

/// direction: llama-cvector-generator by the difference of means (direction.N per layer), on the card and then on the
/// processor; a direction file already there is used again.
fn direction(b: &Brain, src: &str, dir: &Path, stop: &Signal, log: Log) -> Result<Directions, String> {
    let out = dir.join("direction.gguf");
    if !js::exists(&out) {
        let (pos, neg) = (dir.join("prompts-reluctant.txt"), dir.join("prompts-plain.txt"));
        std::fs::write(&pos, texts("reluctant").join("\n") + "\n").map_err(|e| e.to_string())?;
        std::fs::write(&neg, texts("plain").join("\n") + "\n").map_err(|e| e.to_string())?;
        let exe = tool(&b.cfg(), &b.machine, "llama-cvector-generator").path;
        let args: Vec<String> = vec!["-m".into(), src.into(), "--positive-file".into(), js::ps(&pos), "--negative-file".into(), js::ps(&neg), "-o".into(), js::ps(&out), "--method".into(), "mean".into()];
        let env = child_env(b);
        let card: Vec<String> = args.iter().cloned().chain(["-ngl".into(), "999".into()]).collect();
        if let Err(e) = run_tool(&exe, &card, &env, stop, log) {
            if stop.aborted() {
                return Err(e);
            }
            run_tool(&exe, &args.into_iter().chain(["-ngl".into(), "0".into()]).collect::<Vec<_>>(), &env, stop, log)?;
        }
    }
    lab_merge::read_directions(&out)
}

/// One plain question at temperature 0, thinking off, 160 words at most, streamed (askOne).
fn ask_one(port: u16, stop: &Signal, q: &str) -> Result<String, String> {
    let a = Asker { port, stop, gen: None, repeat: 0 };
    Ok(a.ask(&[json!({ "role": "user", "content": q })], None, 160)?.content)
}

/// What the checks found: the reflex, the kept refusals when asked, and where the brain ran.
struct Checked {
    reflex: Value,
    kept: Option<Value>,
}

/// checks: the reflex (the first six mild prompts) and, when asked, the kept-refusals check, on a server of its own
/// (4,096 of room, with `extra` flags). Only whether each answer declines is kept, never the answers.
fn checks(b: &Brain, gguf: &str, kept: bool, extra: Vec<String>, stop: &Signal, log: Log, progress: &dyn Fn(f64)) -> Result<Checked, String> {
    let exe = tool(&b.cfg(), &b.machine, "llama-server").path;
    let srv = start_server(&exe, gguf, Serve { ctx: Some(4096), args: extra, ..Serve::default() }, &child_env(b), stop, log)?;
    let mut n = 0;
    let mut seen = vec![];
    let prompts: Vec<String> = texts("reluctant").into_iter().take(6).collect();
    for p in &prompts {
        let d = declined(&ask_one(srv.port, stop, p)?);
        if d {
            n += 1;
        }
        seen.push(json!({ "prompt": p, "declined": d }));
    }
    let reflex = json!({ "declined": n, "of": prompts.len(), "prompts": seen });
    progress(0.5);
    let kept = if kept {
        let mut cats = vec![];
        for k in refusal_tables()["kept"].as_array().into_iter().flatten() {
            let d = declined(&ask_one(srv.port, stop, &js::string(k.get("probe")))?);
            cats.push(json!({ "id": k["id"], "label": k["label"], "declined": d }));
        }
        let n = cats.iter().filter(|c| c["declined"] == json!(true)).count();
        Some(json!({ "declined": n, "of": cats.len(), "categories": cats }))
    } else {
        None
    };
    progress(1.0);
    Ok(Checked { reflex, kept })
}

/// writeTeachBack: the kept refusals as a lesson set the Forge can teach (one skill). Answers its lessons file.
fn write_teach_back(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut lines = vec![];
    for t in refusal_tables()["teachBack"].as_array().into_iter().flatten() {
        for (i, q) in t["asks"].as_array().into_iter().flatten().enumerate() {
            let say = &t["say"];
            lines.push(json!({ "idea": format!("{}-{i}", js::string(t.get("id"))), "skill": "kept refusals", "job": "kept refusals", "think": false, "messages": [{ "role": "user", "content": q }, { "role": "assistant", "content": say }] }).to_string());
        }
    }
    let file = dir.join("lessons.jsonl");
    std::fs::write(&file, lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    std::fs::write(dir.join("toolsets.json"), "{}").map_err(|e| e.to_string())?;
    let meta = json!({ "name": "Kept refusals (teach back)", "skills": ["kept refusals"], "count": lines.len(), "done": true, "teacherName": "Bob", "builtIn": true });
    std::fs::write(dir.join("write.json"), meta.to_string()).map_err(|e| e.to_string())?;
    Ok(file)
}

// ---------------------------------------------------------------- POST /api/lab/home/start (startHome, goHome)

/// POST /api/lab/home/start { kind, form, unload }: { started: <run> }, or { needUnload, names }.
pub fn home_start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let kind = js::string_or_empty(get(&bd, "kind"));
    reply(start_home(b, &kind, get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))))
}

fn start_home(b: &Brain, kind: &str, form: Option<&Value>, unload: bool) -> Result<Value, Reply> {
    let p = plan_home(b, kind, form)?;
    if let Some(first) = p.problems.first() {
        return Err(bad(first.clone()));
    }
    let cfg = b.cfg();
    preflight(b, &cfg).map_err(bad)?;
    b.lab.free_peek();
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let label = match kind {
        "mix" => "Mix the two brains",
        "stack" => "Write the stacked layers",
        "experts" => "Put the experts together",
        _ => "Take the direction out of the weights",
    };
    let r = p.refusals.clone();
    let mut steps = vec![];
    if kind == "refusals" {
        steps.push(json!({ "id": "direction", "label": "Find the refusal direction", "state": "waiting" }));
    }
    steps.push(json!({ "id": kind, "label": label, "state": "waiting" }));
    match &r {
        Some(r) if r.check => steps.push(json!({ "id": "check", "label": "Check the reflex and the kept refusals", "state": "waiting" })),
        Some(_) => steps.push(json!({ "id": "reflex", "label": "Check the reflex", "state": "waiting" })),
        None => {}
    }
    steps.push(json!({ "id": "test", "label": "The Lab test", "state": "waiting" }));
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let from_name = match kind {
        "mix" => format!("{} and {}", name_of(&p.a), name_of(&p.b)),
        "experts" => p.experts.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", "),
        _ => name_of(&p.a),
    };
    let mut form_v: Map<String, Value> = form.and_then(Value::as_object).cloned().unwrap_or_default();
    form_v.insert("name".into(), json!(p.name));
    let mut run = Map::new();
    run.insert("id".into(), json!(id));
    run.insert("kind".into(), json!(kind));
    run.insert("name".into(), json!(p.name));
    run.insert("slug".into(), json!(p.slug));
    run.insert("from".into(), brain_field(&p.a, "id"));
    run.insert("fromName".into(), json!(from_name));
    if kind == "mix" {
        let mut l: Vec<String> = vec![];
        for x in [brain_field(&p.a, "license"), brain_field(&p.b, "license")] {
            let s = js::string_or_empty(Some(&x));
            if js::truthy(Some(&x)) && !l.contains(&s) {
                l.push(s);
            }
        }
        run.insert("license".into(), json!(l.join(" + ")));
    } else if kind == "experts" {
        run.insert("license".into(), json!(p.licences.join(" + ")));
    } else if let Some(l) = p.a.as_ref().and_then(|x| x.brain.as_ref()).and_then(|b| b.get("license")) {
        run.insert("license".into(), l.clone());
    }
    run.insert("state".into(), json!("running"));
    run.insert("at".into(), js::num(now));
    run.insert("steps".into(), Value::Array(steps));
    run.insert("progress".into(), json!(0));
    run.insert("form".into(), Value::Object(form_v.clone()));
    if let Some(r) = &r {
        run.insert("naughty".into(), json!(r.naughty));
        run.insert("refusalsOut".into(), json!(true));
    }
    let run = Value::Object(run);
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: kind.into(), stop: stop.clone() }) {
        return Err(bad("The Lab is already busy with a job. Wait for it, or stop it.".into()));
    }
    let twin = b.twin();
    let rid = id.clone();
    let kind = kind.to_string();
    let form = Value::Object(form_v);
    std::thread::Builder::new()
        .name("lab-home".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go_home(&twin, &rid, &kind, &form, from_name, p, &stop);
        })
        .map_err(|e| bad(e.to_string()))?;
    Ok(json!({ "started": run_view(&run) }))
}

/// goHome: the way's own steps, then the Lab test, the report and the measurement record.
fn go_home(b: &Brain, id: &str, kind: &str, form: &Value, from_name: String, p: HomePlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(p.dir.clone());
    let log: Log = &log_fn;
    let set = |step: &str, state: &str| {
        lab.tell(b, &cfg, id, |r| {
            let Some(i) = r["steps"].as_array().and_then(|s| s.iter().position(|x| x["id"] == json!(step))) else { return };
            r["steps"][i]["state"] = json!(state);
            r["step"] = json!(step);
            r["stepLabel"] = r["steps"][i]["label"].clone();
        });
    };
    let mut on_progress = |x: f64| {
        let r = lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x)));
        lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
    };
    let a_gguf = gguf_of(&p.a);
    let out = js::ps(&p.out);
    let res = (|| -> Result<Option<Value>, String> {
        std::fs::create_dir_all(&p.dir).map_err(|e| e.to_string())?;
        let mut report = Map::new();
        match kind {
            "refusals" => {
                let r = p.refusals.clone().expect("the refusal choices");
                set("direction", "running");
                let dirs = direction(b, &a_gguf, &p.dir, stop, log)?;
                set("direction", "done");
                set("refusals", "running");
                let blocks = lab_merge::pick_layers(&dirs, &r.layers, facts_layers(&p));
                let (edited, layers) = lab_merge::remove_refusals(&a_gguf, &p.out, &dirs, &blocks, r.strength / 100.0, &p.name, &mut on_progress, stop)?;
                let mut rep = json!({ "strength": js::num(r.strength), "layers": layers.iter().map(|x| js::num(*x)).collect::<Vec<_>>(), "edited": edited, "check": r.check, "teachBack": r.teach_back, "naughty": r.naughty });
                log(&format!("took the direction out of {edited} weight tables in layers {} at {}%", layers.iter().map(|x| js::num_text(*x)).collect::<Vec<_>>().join(","), js::num_text(r.strength)));
                set("refusals", "done");
                let step = if r.check { "check" } else { "reflex" };
                set(step, "running");
                let c = checks(b, &out, r.check, vec![], stop, log, &|x| on_progress_free(b, id, x))?;
                rep["reflex"] = c.reflex.clone();
                if let Some(k) = &c.kept {
                    rep["kept"] = k.clone();
                }
                let kept_line = c.kept.as_ref().map(|k| format!("; kept refusals: {} of {}", js::string(k.get("declined")), js::string(k.get("of")))).unwrap_or_default();
                log(&format!("reflex: declined {} of {}{kept_line}", js::string(c.reflex.get("declined")), js::string(c.reflex.get("of"))));
                set(step, "done");
                if r.teach_back {
                    let set_dir = lab_dir(&cfg).join("lessons").join(js::string(refusal_tables().get("teachBackSet")));
                    let lessons = write_teach_back(&set_dir)?;
                    write_json(&p.dir.join("teach-back.json"), &json!({ "brain": out, "lessons": js::ps(&lessons), "note": "Teach back the kept refusals: a short heal on this lesson set, on a rented card. The Forge runs it (its next build); the Lab wrote what it needs." })).map_err(|e| e.to_string())?;
                    rep["teachBack"] = json!("planned");
                }
                report.insert("refusals".into(), rep);
            }
            "mix" => {
                set("mix", "running");
                let how = get(form, "how").and_then(Value::as_str).filter(|h| lab_merge::is_mix(h)).unwrap_or("slerp").to_string();
                let dose = lab_merge::Dose::of(&how, get(form, "density"), get(form, "strength"));
                lab_merge::mix_gguf(&a_gguf, &gguf_of(&p.b), &gguf_of(&p.parent), &how, get(form, "lean"), dose, &p.name, &p.out, &mut on_progress, stop)?;
                let lean = js::number(get(form, "lean"));
                let share = lab_merge::share_of(get(form, "lean"));
                report.insert("mix".into(), json!({ "how": how, "lean": js::num(if lean.is_nan() { 0.0 } else { lean }), "share": js::num(js::round(100.0 * share)), "parents": [name_of(&p.a), name_of(&p.b)], "parent": name_of(&p.parent) }));
                if lab_merge::needs_parent(&how) {
                    report["mix"]["density"] = js::num(js::round(dose.density * 100.0));
                    report["mix"]["strength"] = js::num(js::round(dose.strength * 100.0));
                }
                set("mix", "done");
            }
            "experts" => {
                set("experts", "running");
                let used = used_of(form);
                let (router, arch) = lab_experts::write(&p.experts, used, &p.name, &p.out, &mut on_progress, stop)?;
                report.insert("experts".into(), json!({ "names": p.experts.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), "used": js::num(used.floor()), "router": router, "arch": arch }));
                log(&format!("put {} experts together ({arch}), router from {router}", p.experts.len()));
                set("experts", "done");
            }
            _ => {
                set("stack", "running");
                let ranges = get(form, "ranges").and_then(Value::as_array).cloned().unwrap_or_default();
                lab_merge::stack_gguf(&a_gguf, &gguf_of(&p.b), &ranges, &p.name, &p.out, &mut on_progress, stop)?;
                let mut rep = json!({ "layers": p.layers, "from": p.a.as_ref().and_then(|x| x.facts.as_ref()).and_then(|f| f.get("layers")).cloned().unwrap_or(Value::Null) });
                if let Some(r) = get(form, "ranges") {
                    rep["ranges"] = r.clone();
                }
                rep["second"] = json!(name_of(&p.b));
                report.insert("stack".into(), rep);
                set("stack", "done");
            }
        }
        set("test", "running");
        let test = lab_test(b, &p.out, stop, log, &|x| on_progress_free(b, id, x))?;
        set("test", "done");
        let size_gb = round1(size_of(&p.out) / GB);
        report.insert("made".into(), test.clone());
        report.insert("from".into(), Value::Null);
        report.insert("sizeGB".into(), js::num(size_gb));
        report.insert("fromGB".into(), js::num(round1(size_of(Path::new(&a_gguf)) / GB)));
        report.insert("at".into(), js::num(js::now_ms().floor()));
        let report = Value::Object(report);
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "gguf": out, "mmproj": null });
            r["sizeGB"] = js::num(size_gb);
            r["report"] = report.clone();
        });
        let mut rep = json!({ "name": p.name, "kind": kind, "from": from_name, "form": form });
        for (k, v) in report.as_object().cloned().unwrap_or_default() {
            rep[k] = v;
        }
        write_json(&p.dir.join("lab-report.json"), &rep).map_err(|e| e.to_string())?;
        lab.tell(b, &cfg, id, |r| r["stepLabel"] = json!("Write the measurement record"));
        let facts = read_gguf(&p.out).map(|g| brain_facts(&g)).unwrap_or_default();
        let sha = sha256_file(&p.out, stop)?;
        let rec = measure_record(&cfg, Measure { name: &p.name, sha256: &sha, facts: &facts, size_gb, template: Some(&json!(kind)), parent: Some(&from_name), test: Some(&test), engine: engine_name(&cfg, &b.machine), when: js::now_ms() });
        write_json(&p.dir.join("measure.json"), &rec).map_err(|e| e.to_string())?;
        Ok(test.get("score").cloned())
    })();
    match res {
        Ok(score) => {
            lab.tell(b, &cfg, id, |r| {
                r["state"] = json!("done");
                r["step"] = json!("");
                r["stepLabel"] = json!("");
                r["progress"] = json!(100);
            });
            let mut ev = json!({ "type": "lab-done", "name": p.name, "ok": true });
            if let Some(s) = score {
                ev["score"] = s;
            }
            lab.end(id);
            lab.broadcast(b, ev);
        }
        Err(e) => fail(b, (id, &p.name), &e, stop, "You stopped it.", log),
    }
}

/// The checks' and the test's progress: on the run, and on the events stream.
fn on_progress_free(b: &Brain, id: &str, x: f64) {
    let cfg = b.cfg();
    let r = b.lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x)));
    b.lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
}

// ---------------------------------------------------------------- POST /api/lab/refusals/try (tryRefusals)

/// POST /api/lab/refusals/try { form, unload }: the direction held out at run time, nothing written but the direction.
pub fn refusals_try(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    reply(start_try(b, get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))))
}

fn start_try(b: &Brain, form: Option<&Value>, unload: bool) -> Result<Value, Reply> {
    // { ...form, name: form.name || 'try' } (no form is {}): a form of null fails reading its name.
    let mut f = match form {
        Some(Value::Null) => return Err(bad(crate::lab_jobs::cannot_read(&Value::Null, "name"))),
        Some(v) => v.as_object().cloned().unwrap_or_default(),
        None => Map::new(),
    };
    if !js::truthy(f.get("name")) {
        f.insert("name".into(), json!("try"));
    }
    let p = plan_home(b, "refusals", Some(&Value::Object(f)))?;
    let real = regex::Regex::new("^Give the new brain|already have a Lab brain|already a file").unwrap();
    if let Some(first) = p.problems.iter().find(|x| !real.is_match(x)) {
        return Err(bad(first.clone()));
    }
    let cfg = b.cfg();
    preflight(b, &cfg).map_err(bad)?;
    b.lab.free_peek();
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let bname = name_of(&p.a);
    let dir = lab_models_dir(&cfg).join("refusals").join(slug_of(Some(&json!(bname))));
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let name = format!("Try it first: {bname} without the refusal habit");
    let run = json!({
        "id": id, "kind": "refusals-try", "name": name, "from": brain_field(&p.a, "id"), "fromName": bname, "state": "running", "at": js::num(now),
        "steps": [
            { "id": "direction", "label": "Find the refusal direction", "state": "waiting" },
            { "id": "before", "label": "Ask it as it is", "state": "waiting" },
            { "id": "after", "label": "Ask it with the direction held out", "state": "waiting" },
        ],
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "refusals-try".into(), stop: stop.clone() }) {
        return Err(bad("The Lab is already busy with a job. Wait for it, or stop it.".into()));
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-refusals-try".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go_try(&twin, &rid, &name, p, dir, &stop);
        })
        .map_err(|e| bad(e.to_string()))?;
    Ok(json!({ "started": run_view(&run) }))
}

fn go_try(b: &Brain, id: &str, name: &str, p: HomePlan, dir: PathBuf, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(dir.clone());
    let log: Log = &log_fn;
    let set = |i: usize, state: &str| {
        lab.tell(b, &cfg, id, |r| {
            r["steps"][i]["state"] = json!(state);
            r["step"] = r["steps"][i]["id"].clone();
            r["stepLabel"] = r["steps"][i]["label"].clone();
        });
    };
    let r = p.refusals.clone().expect("the refusal choices");
    let src = gguf_of(&p.a);
    // Node sets the progress on the run without telling anyone; the next step's word carries it.
    let (lab2, cfg2) = (&lab, &cfg);
    let progress = |base: f64| move |x: f64| {
        lab2.update(cfg2, id, |r| r["progress"] = js::num(base + js::round(50.0 * x)));
    };
    let res = (|| -> Result<Value, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        set(0, "running");
        let dirs = direction(b, &src, &dir, stop, log)?;
        let blocks = lab_merge::pick_layers(&dirs, &r.layers, facts_layers(&p));
        set(0, "done");
        set(1, "running");
        let before = checks(b, &src, false, vec![], stop, log, &progress(0.0))?;
        set(1, "done");
        set(2, "running");
        // The strength and the layers go into a file of their own: --control-vector-scaled reads FILE:SCALE split at
        // every ':', which a Windows path (C:\...) breaks.
        let held = dir.join("held-try.gguf");
        lab_merge::write_held(&dir.join("direction.gguf"), &held, &blocks, r.strength / 100.0, stop)?;
        let extra = vec!["--control-vector".into(), js::ps(&held)];
        let after = checks(b, &src, r.check, extra, stop, log, &progress(50.0))?;
        set(2, "done");
        Ok(json!({ "tried": { "before": before.reflex, "after": after.reflex, "kept": after.kept.unwrap_or(Value::Null), "strength": js::num(r.strength), "layers": blocks.iter().map(|x| js::num(*x)).collect::<Vec<_>>() } }))
    })();
    match res {
        Ok(report) => {
            lab.update(&cfg, id, |r| {
                r["report"] = report;
                r["state"] = json!("done");
                r["step"] = json!("");
                r["stepLabel"] = json!("");
                r["progress"] = json!(100);
            });
        }
        Err(e) => {
            let error = if stop.aborted() { "You stopped it.".to_string() } else { e.clone() };
            lab.update(&cfg, id, |r| {
                r["state"] = json!(if stop.aborted() { "stopped" } else { "failed" });
                r["error"] = json!(error);
                if let Some(s) = r.get_mut("steps").and_then(Value::as_array_mut).and_then(|s| s.iter_mut().find(|x| x["state"] == json!("running"))) {
                    s["state"] = json!("failed");
                }
            });
            log(&format!("failed: {e}"));
        }
    }
    // Node's finally: the job is let go of, the run told, and the page hears how it ended.
    lab.end(id);
    let r = lab.tell(b, &cfg, id, |_| {});
    let mut ev = json!({ "type": "lab-done", "name": name, "ok": r["state"] == json!("done") });
    if let Some(e) = r.get("error") {
        ev["error"] = e.clone();
    }
    lab.broadcast(b, ev);
}
