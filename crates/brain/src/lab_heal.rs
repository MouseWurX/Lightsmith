// Heal after a cut (Lab gap list item 5, "our heal"): tune only a squeezed file's scales and norms toward the full
// model's next-word odds, on a Lab lesson set plus a share of neutral text, then run the Lab test on the healed file.
// Started from a finished build job in Make a brain.
//
// The method itself is the Models project's (crates/brain/specs/heal.json, through lab_spec.rs). Until its recipe is in, the
// plan says so and Start is refused; everything around it (the form, the job, Stop, progress, the report, Use this
// model) works now.
//
// POST /api/lab/heal/plan { run, form } and POST /api/lab/heal { run, form, unload }. The run goes on the Lab's run
// list as kind "heal"; the healed file is written beside the squeezed one as <name>-healed.gguf, the program's work
// folder and log are <lab>/heal/<slug>/.

use crate::js::{self, get};
use crate::lab::lab_dir;
use crate::lab_cut::Signal;
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, Job, JobEnd, Log};
use crate::lab_spec::{self, Said, Spec};
use crate::lab_view::run_view;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A heal, planned: what it would run, or why it can't start.
pub struct HealPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub spec: Option<Spec>,
    pub values: Map<String, Value>,
    pub name: String,
    pub slug: String,
    /// The build job it heals.
    pub source: Value,
    pub squeezed: PathBuf,
    pub out: PathBuf,
    pub work: PathBuf,
    pub exe: Option<(PathBuf, Vec<String>)>,
    pub args: Vec<String>,
    pub steps: Vec<Value>,
    /// The model it was made from, and its file type: the drift step measures against it when it is a reference
    /// worth measuring against (BF16, F16, F32 or Q8_0) and llama-perplexity is there.
    pub full: PathBuf,
    pub full_type: String,
}

/// Whether a run is a finished build job with a file to heal.
pub fn healable(r: &Value) -> bool {
    matches!(js::string_or_empty(get(r, "kind")).as_str(), "" | "make") && get(r, "state") == Some(&json!("done")) && !js::string_or_empty(js::at(r, &["files", "gguf"])).is_empty()
}

/// Plans a heal of build job `run` with the form's choices. Never fails: what's wrong is in `problems`.
pub fn plan(b: &Brain, run: Option<&Value>, form: Option<&Value>) -> HealPlan {
    let cfg = b.cfg();
    let form = form.cloned().unwrap_or(json!({}));
    let mut p = HealPlan { problems: vec![], notes: vec![], spec: None, values: Map::new(), name: String::new(), slug: String::new(), source: Value::Null, squeezed: PathBuf::new(), out: PathBuf::new(), work: PathBuf::new(), exe: None, args: vec![], steps: vec![], full: PathBuf::new(), full_type: String::new() };
    let spec = match lab_spec::spec(&cfg, "heal") {
        Ok(s) => s,
        Err(e) => {
            p.problems.push(e);
            return p;
        }
    };
    p.values = spec.clean(get(&form, "settings"));
    let id = js::string_or_empty(run);
    let runs = b.lab.runs(&cfg);
    let source = runs.iter().find(|r| !id.is_empty() && get(r, "id") == Some(&json!(id))).cloned();
    let Some(source) = source.filter(healable) else {
        p.problems.push("Choose a finished build job to heal.".into());
        p.spec = Some(spec);
        return p;
    };
    p.squeezed = PathBuf::from(js::string_or_empty(js::at(&source, &["files", "gguf"])));
    if !js::exists(&p.squeezed) {
        p.problems.push(format!("The build job's file is gone: {}.", js::ps(&p.squeezed)));
    }
    let parent = crate::lab_plans::brain_by_id(&cfg, &b.machine, get(&source, "from"));
    let full = parent.as_ref().map(|x| js::string_or_empty(get(x, "gguf"))).unwrap_or_default();
    if full.is_empty() || !js::exists(Path::new(&full)) {
        p.problems.push("The model this job was made from is gone, so there are no full-model odds to heal toward.".into());
    } else if let Some(f) = parent.as_ref().and_then(|x| crate::lab_view::inspect(x).ok().flatten()) {
        p.full = PathBuf::from(&full);
        p.full_type = js::string_or_empty(f.get("fileType")).to_uppercase();
        if f.get("fullSize") != Some(&json!(true)) {
            p.notes.push(format!("The model it was made from is already quantized ({}), so its odds are a rougher guide than a full-size file's.", js::string_or_empty(f.get("fileType"))));
        }
    }
    let lessons = js::string_or_empty(get(&form, "lessons"));
    let mut lesson_path = String::new();
    match (spec.lessons.as_str(), lessons.is_empty()) {
        ("none", _) | ("optional", true) => {}
        _ => match lab_spec::lesson_file(&cfg, &lessons, true) {
            Ok(f) => lesson_path = js::ps(&f),
            Err(e) => p.problems.push(e),
        },
    }
    let given = js::trim(&js::string_or_empty(get(&form, "name"))).to_string();
    p.name = js::slice(if given.is_empty() { format!("{} healed", js::string_or_empty(get(&source, "name"))) } else { given }.trim(), 60);
    p.slug = slug_of(Some(&json!(p.name)));
    let stem = p.squeezed.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());
    p.out = p.squeezed.parent().map(Path::to_path_buf).unwrap_or_default().join(format!("{stem}-healed.gguf"));
    if js::exists(&p.out) {
        p.notes.push(format!("{} is there already; the heal writes over it.", crate::lab_run::base(&p.out)));
    }
    p.work = lab_dir(&cfg).join("heal").join(&p.slug);
    p.notes.extend(spec.notes.iter().cloned());
    if !spec.ready {
        p.problems.push(spec.waiting.clone());
    } else {
        match lab_spec::program(&cfg, &b.machine, &spec) {
            Ok(x) => p.exe = Some(x),
            Err(e) => p.problems.push(e),
        }
        let mut fields = p.values.clone();
        for (k, v) in [("squeezed", js::ps(&p.squeezed)), ("full", full.clone()), ("lessons", lesson_path.clone()), ("out", js::ps(&p.out)), ("report", js::ps(&p.work.join("heal-report.json"))), ("work", js::ps(&p.work)), ("name", p.name.clone())] {
            fields.insert(k.into(), json!(v));
        }
        match lab_spec::fill(&spec.args, &fields) {
            Ok(a) => p.args = a,
            Err(e) => p.problems.push(e),
        }
    }
    let label = if spec.step_label.is_empty() { "Heal".to_string() } else { spec.step_label.clone() };
    p.steps = vec![json!({ "id": "heal", "label": label, "card": spec.card }), json!({ "id": "test", "label": "Lab test of the healed model", "card": true })];
    // Drift before and after the heal, from the same saved reference odds (lab_quality.rs, as Make a brain does).
    if ["BF16", "F16", "F32", "Q8_0"].contains(&p.full_type.as_str()) && crate::lab_view::tool(&cfg, &b.machine, "llama-perplexity").found {
        let pname = parent.as_ref().map(|x| js::string_or_empty(get(x, "name"))).unwrap_or_default();
        p.steps.push(json!({ "id": "drift", "label": format!("Measure drift from {pname} ({}), before and after", p.full_type), "card": true }));
    }
    p.source = source;
    p.spec = Some(spec);
    p
}

fn plan_view(p: &HealPlan) -> Value {
    json!({
        "problems": p.problems, "notes": p.notes, "name": p.name,
        "spec": p.spec.as_ref().map(|s| s.view(&p.values)).unwrap_or(Value::Null),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"] })).collect::<Vec<_>>(),
        "source": if p.source.is_null() { Value::Null } else { json!({ "id": p.source["id"], "name": p.source["name"] }) },
        "out": if p.out.as_os_str().is_empty() { Value::Null } else { json!(js::ps(&p.out)) },
    })
}

/// POST /api/lab/heal/plan { run, form }.
pub fn plan_route(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(plan_view(&plan(b, get(&bd, "run"), get(&bd, "form"))))
}

/// POST /api/lab/heal { run, form, unload }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match start_heal(b, get(&bd, "run"), get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_heal(b: &Brain, run: Option<&Value>, form: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan(b, run, form);
    if let Some(first) = p.problems.first() {
        return Err(first.clone());
    }
    b.lab.free_peek();
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let src = &p.source;
    let from_gb = std::fs::metadata(&p.squeezed).map(|m| crate::lab_gguf::round1(m.len() as f64 / GB)).unwrap_or(0.0);
    let run = json!({
        "id": id, "kind": "heal", "name": p.name, "slug": p.slug, "from": src["from"], "fromName": src["name"], "fromGB": js::num(from_gb),
        "healOf": src["id"], "state": "running", "at": js::num(now),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect::<Vec<_>>(),
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "heal".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-heal".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, p, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// Marks step `i` running (with its label) or done.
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

fn go(b: &Brain, id: &str, p: HealPlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(p.work.clone());
    let log: Log = &log_fn;
    let progress = |x: f64| {
        let r = lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x)));
        lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
    };
    let res = (|| -> Result<Value, String> {
        std::fs::create_dir_all(&p.work).map_err(|e| e.to_string())?;
        let report_file = p.work.join("heal-report.json");
        let _ = std::fs::remove_file(&report_file);
        mark(b, id, 0, "running");
        let (exe, pre) = p.exe.clone().ok_or("The heal recipe names no program.")?;
        let args: Vec<String> = pre.into_iter().chain(p.args.iter().cloned()).collect();
        let label = js::string_or_empty(p.steps[0].get("label"));
        lab_spec::run(&exe, &args, &child_env(b), stop, log, &|s| match s {
            Said::Progress(x) => progress(x),
            Said::Step(w) => {
                let r = lab.update(&cfg, id, |r| r["stepLabel"] = json!(format!("{label}: {w}")));
                lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
            }
            Said::Other => {}
        })?;
        let heal = lab_spec::read_report(&report_file)?;
        if !js::exists(&p.out) {
            return Err(format!("The heal ended without writing the healed file ({}).", js::ps(&p.out)));
        }
        mark(b, id, 0, "done");
        mark(b, id, 1, "running");
        let test = crate::lab_ladder::lab_test(b, &p.out, stop, log, &progress)?;
        mark(b, id, 1, "done");
        let (mut drift, mut before) = (Value::Null, Value::Null);
        if p.steps.len() > 2 {
            mark(b, id, 2, "running");
            let exe = crate::lab_view::tool(&cfg, &b.machine, "llama-perplexity").path;
            let env = child_env(b);
            let text = p.work.join("score.txt");
            std::fs::write(&text, js::string(crate::lab_quiz::tables()["ladder"]["texts"].get("score"))).map_err(|e| e.to_string())?;
            let odds = p.work.join("reference-odds.kld");
            let _gone = crate::lab_ladder::Gone(odds.clone());
            let base = crate::lab_quality::save_reference(&exe, &p.full, &text, &odds, &env, stop, log)?;
            progress(1.0 / 3.0);
            let vs = crate::lab_quality::reference_label(&p.full_type);
            let measure = |f: &Path| -> Result<Value, String> {
                let d = if odds.is_file() {
                    crate::lab_quality::drift(&exe, f, &text, &odds, &env, stop, log)?
                } else {
                    crate::lab_quality::Drift { ppl: crate::lab_quality::surprise(&exe, f, &text, &env, stop, log)?, ..Default::default() }
                };
                Ok(crate::lab_quality::drift_json(&d, &vs, base))
            };
            before = measure(&p.squeezed)?;
            progress(2.0 / 3.0);
            drift = measure(&p.out)?;
            mark(b, id, 2, "done");
        }
        let size_gb = std::fs::metadata(&p.out).map(|m| crate::lab_gguf::round1(m.len() as f64 / GB)).unwrap_or(0.0);
        let from_gb = std::fs::metadata(&p.squeezed).map(|m| crate::lab_gguf::round1(m.len() as f64 / GB)).unwrap_or(0.0);
        let report = json!({
            "heal": heal, "made": test, "from": js::at(&p.source, &["report", "made"]).cloned().unwrap_or(Value::Null),
            "sizeGB": js::num(size_gb), "fromGB": js::num(from_gb), "at": js::num(js::now_ms().floor()),
            "drift": drift, "driftBefore": before,
            "settings": p.values, "recipe": p.spec.as_ref().map(|s| json!({ "version": s.version, "source": s.source })).unwrap_or(Value::Null),
        });
        let mmproj = js::at(&p.source, &["files", "mmproj"]).cloned().unwrap_or(Value::Null);
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "gguf": js::ps(&p.out), "mmproj": mmproj });
            r["sizeGB"] = js::num(size_gb);
            r["report"] = report.clone();
        });
        let mut rep = json!({ "name": p.name, "healOf": p.source["id"], "from": p.source["name"] });
        for (k, v) in report.as_object().cloned().unwrap_or_default() {
            rep[k] = v;
        }
        write_json(&p.work.join("lab-report.json"), &rep).map_err(|e| e.to_string())?;
        Ok(test.get("score").cloned().unwrap_or(Value::Null))
    })();
    match res {
        Ok(score) => {
            lab.tell(b, &cfg, id, |r| {
                r["state"] = json!("done");
                r["step"] = json!("");
                r["stepLabel"] = json!("");
            });
            let mut ev = json!({ "type": "lab-done", "name": p.name, "ok": true });
            if !score.is_null() {
                ev["score"] = score;
            }
            lab.end(id);
            lab.broadcast(b, ev);
        }
        Err(e) => fail(b, (id, &p.name), &e, stop, "You stopped it.", log),
    }
}
