// WickTrim (Lab gap list item 6): one byte budget spent across expert cuts and bits per part, wherever the measured
// drift costs least, written as WQH files. A Make a brain job, started from its own card.
//
// The method is the Models project's (crates/brain/specs/wicktrim.json, through lab_spec.rs). Until its recipe is in, the plan
// says so and Start is refused; the form, the job, Stop, progress and the report work now.
//
// POST /api/lab/wicktrim/plan { form } and POST /api/lab/wicktrim { form, unload }. The run goes on the Lab's run list
// as kind "wicktrim"; its files go in <Lab models>/wicktrim/<slug>/, its log and report in <lab>/wicktrim/<slug>/.

use crate::js::{self, get};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_cut::Signal;
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, Job, JobEnd, Log};
use crate::lab_spec::{self, Said, Spec};
use crate::lab_view::run_view;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// What drift is measured against.
pub const AGAINST: [(&str, &str); 2] = [("bf16", "The full-size file (BF16 or F16)"), ("q8_0", "A Q8_0 made from it")];

/// A WickTrim job, planned.
pub struct WickPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub spec: Option<Spec>,
    pub values: Map<String, Value>,
    pub name: String,
    pub slug: String,
    pub brain: Value,
    pub size_gb: f64,
    pub experts: f64,
    pub budget_gb: f64,
    pub against: String,
    pub cuts: bool,
    pub out: PathBuf,
    pub work: PathBuf,
    pub exe: Option<(PathBuf, Vec<String>)>,
    pub args: Vec<String>,
    pub steps: Vec<Value>,
}

/// Plans a WickTrim job from the form. Never fails: what's wrong is in `problems`.
pub fn plan(b: &Brain, form: Option<&Value>) -> WickPlan {
    let cfg = b.cfg();
    let form = form.cloned().unwrap_or(json!({}));
    let mut p = WickPlan { problems: vec![], notes: vec![], spec: None, values: Map::new(), name: String::new(), slug: String::new(), brain: Value::Null, size_gb: 0.0, experts: 0.0, budget_gb: 0.0, against: "bf16".into(), cuts: false, out: PathBuf::new(), work: PathBuf::new(), exe: None, args: vec![], steps: vec![] };
    let spec = match lab_spec::spec(&cfg, "wicktrim") {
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
        None => p.problems.push("Choose a model to start from.".into()),
        Some(_) if facts.is_empty() => p.problems.push("The model's file could not be read.".into()),
        Some(_) if facts.get("fullSize") != Some(&json!(true)) => p.problems.push(format!("WickTrim starts from the full-size file (F16 or BF16); this one is {}.", js::string_or_empty(facts.get("fileType")))),
        Some(_) => {}
    }
    p.size_gb = facts.get("sizeGB").and_then(Value::as_f64).unwrap_or(0.0);
    p.experts = facts.get("experts").and_then(Value::as_f64).unwrap_or(0.0);
    p.budget_gb = get(&form, "budgetGB").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))).filter(|x| x.is_finite()).unwrap_or(0.0);
    if p.budget_gb <= 0.0 {
        p.problems.push("Set the size budget.".into());
    } else if p.size_gb > 0.0 && p.budget_gb >= p.size_gb {
        p.problems.push(format!("The budget is at or above the model's own size ({} GB), so there is nothing to trim.", js::num_text(p.size_gb)));
    }
    p.against = js::string_or_empty(get(&form, "against"));
    if !AGAINST.iter().any(|(k, _)| *k == p.against) {
        p.against = "bf16".into();
    }
    p.cuts = get(&form, "cuts") == Some(&json!(true));
    if p.cuts && p.experts <= 0.0 && brain.is_some() {
        p.cuts = false;
        p.notes.push("This is not a mixture-of-experts model, so WickTrim only chooses bits per part.".into());
    }
    let lessons = js::string_or_empty(get(&form, "lessons"));
    let mut lesson_path = String::new();
    match (spec.lessons.as_str(), lessons.is_empty()) {
        ("none", _) | ("optional", true) => {}
        // Measuring drift is not training, so a never-train set may be read.
        _ => match lab_spec::lesson_file(&cfg, &lessons, false) {
            Ok(f) => lesson_path = js::ps(&f),
            Err(e) => p.problems.push(e),
        },
    }
    let bname = brain.as_ref().map(|x| js::string_or_empty(get(x, "name"))).unwrap_or_default();
    let given = js::trim(&js::string_or_empty(get(&form, "name"))).to_string();
    p.name = js::slice(if given.is_empty() { format!("{bname} WickTrim") } else { given }.trim(), 60);
    p.slug = slug_of(Some(&json!(p.name)));
    p.out = lab_models_dir(&cfg).join("wicktrim").join(&p.slug);
    p.work = lab_dir(&cfg).join("wicktrim").join(&p.slug);
    if js::exists(&p.out) {
        p.notes.push(format!("A WickTrim job named {} made files before; they are written over.", p.name));
    }
    p.notes.extend(spec.notes.iter().cloned());
    if !spec.ready {
        p.problems.push(spec.waiting.clone());
    } else if let Some(br) = &brain {
        match lab_spec::program(&cfg, &b.machine, &spec) {
            Ok(x) => p.exe = Some(x),
            Err(e) => p.problems.push(e),
        }
        let mut fields = p.values.clone();
        let budget_bytes = (p.budget_gb * GB).round();
        for (k, v) in [
            ("model", json!(js::string_or_empty(get(br, "gguf")))),
            ("budgetGB", js::num(p.budget_gb)),
            ("budgetBytes", js::num(budget_bytes)),
            ("against", json!(p.against)),
            ("cuts", json!(p.cuts)),
            ("lessons", json!(lesson_path)),
            ("out", json!(js::ps(&p.out))),
            ("report", json!(js::ps(&p.work.join("wicktrim-report.json")))),
            ("work", json!(js::ps(&p.work))),
            ("name", json!(p.name)),
        ] {
            fields.insert(k.into(), v);
        }
        match lab_spec::fill(&spec.args, &fields) {
            Ok(a) => p.args = a,
            Err(e) => p.problems.push(e),
        }
    }
    let label = if spec.step_label.is_empty() { "WickTrim".to_string() } else { spec.step_label.clone() };
    p.steps = vec![json!({ "id": "wicktrim", "label": label, "card": spec.card })];
    p.brain = brain.unwrap_or(Value::Null);
    p.spec = Some(spec);
    p
}

fn plan_view(p: &WickPlan) -> Value {
    json!({
        "problems": p.problems, "notes": p.notes, "name": p.name,
        "spec": p.spec.as_ref().map(|s| s.view(&p.values)).unwrap_or(Value::Null),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"] })).collect::<Vec<_>>(),
        "sizeGB": js::num(p.size_gb), "experts": js::num(p.experts), "budgetGB": js::num(p.budget_gb), "against": p.against, "cuts": p.cuts,
        "against_choices": AGAINST.iter().map(|(k, l)| json!({ "id": k, "label": l })).collect::<Vec<_>>(),
    })
}

/// POST /api/lab/wicktrim/plan { form }.
pub fn plan_route(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(plan_view(&plan(b, get(&bd, "form"))))
}

/// POST /api/lab/wicktrim { form, unload }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match start_wick(b, get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_wick(b: &Brain, form: Option<&Value>, unload: bool) -> Result<Value, String> {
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
        "id": id, "kind": "wicktrim", "name": p.name, "slug": p.slug, "from": p.brain["id"], "fromName": p.brain["name"], "fromGB": js::num(p.size_gb),
        "budgetGB": js::num(p.budget_gb), "state": "running", "at": js::num(now),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect::<Vec<_>>(),
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "wicktrim".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-wicktrim".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, p, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// The WQH files in the out folder, by name.
fn wqh_files(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wqh"))).collect()).unwrap_or_default();
    v.sort();
    v
}

fn go(b: &Brain, id: &str, p: WickPlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(p.work.clone());
    let log: Log = &log_fn;
    let res = (|| -> Result<(), String> {
        std::fs::create_dir_all(&p.work).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&p.out).map_err(|e| e.to_string())?;
        for f in wqh_files(&p.out) {
            let _ = std::fs::remove_file(f);
        }
        let report_file = p.work.join("wicktrim-report.json");
        let _ = std::fs::remove_file(&report_file);
        lab.tell(b, &cfg, id, |r| {
            r["steps"][0]["state"] = json!("running");
            r["step"] = r["steps"][0]["id"].clone();
            r["stepLabel"] = r["steps"][0]["label"].clone();
        });
        let (exe, pre) = p.exe.clone().ok_or("The WickTrim recipe names no program.")?;
        let args: Vec<String> = pre.into_iter().chain(p.args.iter().cloned()).collect();
        let label = js::string_or_empty(p.steps[0].get("label"));
        lab_spec::run(&exe, &args, &child_env(b), stop, log, &|s| {
            let r = match s {
                Said::Progress(x) => lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x))),
                Said::Step(w) => lab.update(&cfg, id, |r| r["stepLabel"] = json!(format!("{label}: {w}"))),
                Said::Other => return,
            };
            lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
        })?;
        let rep = lab_spec::read_report(&report_file)?;
        let files = wqh_files(&p.out);
        if files.is_empty() {
            return Err(format!("WickTrim ended without writing any WQH file in {}.", js::ps(&p.out)));
        }
        let bytes: u64 = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
        let size_gb = crate::lab_gguf::round1(bytes as f64 / GB);
        let list: Vec<String> = files.iter().map(|f| js::ps(f)).collect();
        let report = json!({
            "wicktrim": rep, "files": list, "folder": js::ps(&p.out), "sizeGB": js::num(size_gb), "fromGB": js::num(p.size_gb), "budgetGB": js::num(p.budget_gb),
            "against": p.against, "cuts": p.cuts, "settings": p.values, "at": js::num(js::now_ms().floor()),
            "recipe": p.spec.as_ref().map(|s| json!({ "version": s.version, "source": s.source })).unwrap_or(Value::Null),
        });
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "wqh": list, "folder": js::ps(&p.out) });
            r["sizeGB"] = js::num(size_gb);
            r["report"] = report.clone();
            r["steps"][0]["state"] = json!("done");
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
