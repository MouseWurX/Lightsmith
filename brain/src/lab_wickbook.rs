// WickBook: the Models project's code-book squeeze as a Make a brain job, started from its own card. Each 128-row
// tile of each part gets a learned code book at a width picked under one exact size; the program writes the packed
// WickBook file and a full-size preview of it.
//
// The method is the Models project's (brain/specs/wickbook.json, through lab_spec.rs; their recipe in Bob PR 475,
// app/model-lab/specs/wickbook.json and specs/squeeze/lab_wickbook.py). Until their coder is in the Lab, the plan says
// so and Start is refused; the form, the "Speed first" switch, the job, Stop, progress, the report and the model card
// work now.
//
// Speed first (handoffs issue 18, Bob PR 475 specs/wickbook/SPEED.md): one plain switch, off by default. On, the run
// passes --widths d4b8,d2b8 --shared-signs true (the spec's `{speedFirst?}` group).
//
// The model card (handoffs issue 19): README.md beside the files states the source model's real parameter count,
// read from its own tensors, because Hugging Face's size field counts the packed index bytes and undercounts it.
//
// POST /api/lab/wickbook/plan { form } and POST /api/lab/wickbook { form, unload }. The run goes on the Lab's run list
// as kind "wickbook"; its files go in <Lab models>/wickbook/<slug>/, its log and report in <lab>/wickbook/<slug>/.

use crate::js::{self, get};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_cut::Signal;
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, Job, JobEnd, Log};
use crate::lab_spec::{self, Said, Spec};
use crate::lab_view::run_view;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A WickBook job, planned.
pub struct BookPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub spec: Option<Spec>,
    pub values: Map<String, Value>,
    pub name: String,
    pub slug: String,
    pub brain: Value,
    pub facts: Map<String, Value>,
    pub size_gb: f64,
    pub folder: PathBuf,
    pub out: PathBuf,
    pub work: PathBuf,
    pub exe: Option<(PathBuf, Vec<String>)>,
    pub args: Vec<String>,
    pub steps: Vec<Value>,
}

/// Plans a WickBook job from the form. Never fails: what's wrong is in `problems`.
pub fn plan(b: &Brain, form: Option<&Value>) -> BookPlan {
    let cfg = b.cfg();
    let form = form.cloned().unwrap_or(json!({}));
    let mut p = BookPlan { problems: vec![], notes: vec![], spec: None, values: Map::new(), name: String::new(), slug: String::new(), brain: Value::Null, facts: Map::new(), size_gb: 0.0, folder: PathBuf::new(), out: PathBuf::new(), work: PathBuf::new(), exe: None, args: vec![], steps: vec![] };
    let spec = match lab_spec::spec(&cfg, "wickbook") {
        Ok(s) => s,
        Err(e) => {
            p.problems.push(e);
            return p;
        }
    };
    p.values = spec.clean(get(&form, "settings"));
    let brain = crate::lab_plans::brain_by_id(&cfg, &b.machine, get(&form, "from").filter(|v| v.is_string()));
    p.facts = brain.as_ref().and_then(|x| crate::lab_view::inspect(x).ok().flatten()).unwrap_or_default();
    match &brain {
        None => p.problems.push("Choose a model to start from.".into()),
        Some(_) if p.facts.is_empty() => p.problems.push("The model's file could not be read.".into()),
        Some(_) if p.facts.get("fullSize") != Some(&json!(true)) => p.problems.push(format!("WickBook starts from the full-size file (F16 or BF16); this one is {}.", js::string_or_empty(p.facts.get("fileType")))),
        Some(_) => {}
    }
    p.size_gb = p.facts.get("sizeGB").and_then(Value::as_f64).unwrap_or(0.0);
    let lessons = js::string_or_empty(get(&form, "lessons"));
    let mut lesson_path = String::new();
    match (spec.lessons.as_str(), lessons.is_empty()) {
        ("none", _) | ("optional", true) => {}
        // Measuring each part on the lesson text is not training, so a never-train set may be read.
        _ => match lab_spec::lesson_file(&cfg, &lessons, false) {
            Ok(f) => lesson_path = js::ps(&f),
            Err(e) => p.problems.push(e),
        },
    }
    let bname = brain.as_ref().map(|x| js::string_or_empty(get(x, "name"))).unwrap_or_default();
    let given = js::trim(&js::string_or_empty(get(&form, "name"))).to_string();
    p.name = js::slice(if given.is_empty() { format!("{bname} WickBook") } else { given }.trim(), 60);
    p.slug = slug_of(Some(&json!(p.name)));
    p.folder = lab_models_dir(&cfg).join("wickbook").join(&p.slug);
    p.out = p.folder.join(format!("{}.gguf", p.slug));
    p.work = lab_dir(&cfg).join("wickbook").join(&p.slug);
    if js::exists(&p.folder) {
        p.notes.push(format!("A WickBook job named {} made files before; they are written over.", p.name));
    }
    if p.values.get("speedFirst") == Some(&json!(true)) {
        p.notes.push("Speed first: only the widths the fast kernel runs, and shared signs. The predicted speed shows here once Lamplight's fast WickBook kernel is in.".into());
    }
    p.notes.extend(spec.notes.iter().cloned());
    if !spec.ready {
        p.problems.push(spec.waiting.clone());
    } else if let Some(br) = &brain {
        match lab_spec::program(&cfg, &b.machine, &spec) {
            Ok(x) => p.exe = Some(x),
            Err(e) => p.problems.push(e),
        }
        let quantize = crate::lab_view::tool(&cfg, &b.machine, "llama-quantize");
        if !quantize.found {
            p.problems.push("llama-quantize is not in the Lab's engine folder. It comes with the engine; check Settings, Engine.".into());
        }
        let mut fields = p.values.clone();
        for (k, v) in [
            ("model", json!(js::string_or_empty(get(br, "gguf")))),
            ("lessons", json!(lesson_path)),
            ("quantize", json!(js::ps(&quantize.path))),
            ("llamacpp", json!("")),
            ("out", json!(js::ps(&p.out))),
            ("report", json!(js::ps(&p.work.join("wickbook-report.json")))),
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
    let label = if spec.step_label.is_empty() { "WickBook".to_string() } else { spec.step_label.clone() };
    p.steps = vec![json!({ "id": "wickbook", "label": label, "card": spec.card })];
    p.brain = brain.unwrap_or(Value::Null);
    p.spec = Some(spec);
    p
}

fn plan_view(p: &BookPlan) -> Value {
    json!({
        "problems": p.problems, "notes": p.notes, "name": p.name,
        "spec": p.spec.as_ref().map(|s| s.view(&p.values)).unwrap_or(Value::Null),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"] })).collect::<Vec<_>>(),
        "sizeGB": js::num(p.size_gb), "params": p.facts.get("params").cloned().unwrap_or(Value::Null),
        "args": p.args,
    })
}

/// POST /api/lab/wickbook/plan { form }.
pub fn plan_route(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(plan_view(&plan(b, get(&bd, "form"))))
}

/// POST /api/lab/wickbook { form, unload }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match start_book(b, get(&bd, "form"), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_book(b: &Brain, form: Option<&Value>, unload: bool) -> Result<Value, String> {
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
        "id": id, "kind": "wickbook", "name": p.name, "slug": p.slug, "from": p.brain["id"], "fromName": p.brain["name"], "fromGB": js::num(p.size_gb),
        "speedFirst": p.values.get("speedFirst") == Some(&json!(true)), "state": "running", "at": js::num(now),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect::<Vec<_>>(),
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "wickbook".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-wickbook".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, p, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// A parameter count in everyday words: 4_020_000_000 -> "4B", 35_100_000_000 -> "35B", 600_000_000 -> "600M".
pub fn params_words(n: f64) -> String {
    let (v, unit) = if n >= 1e9 { (n / 1e9, "B") } else { (n / 1e6, "M") };
    let r = if v >= 10.0 { v.round() } else { (v * 10.0).round() / 10.0 };
    format!("{}{unit}", js::num_text(r))
}

/// A whole number with thousands commas: 4021000000 -> "4,021,000,000".
fn commas(n: f64) -> String {
    let t = format!("{}", n.max(0.0).round() as u64);
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn file_name(f: &str) -> String {
    Path::new(f).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The model card (README.md) written beside a WickBook job's files. `facts` are the source model's file facts
/// (lab_gguf inspect: params, activeB, experts); `rep` is the program's report. Names only, no folder paths.
pub fn model_card(name: &str, from: &str, facts: &Map<String, Value>, rep: &Value, values: &Map<String, Value>, recipe_version: &str) -> String {
    let params = facts.get("params").and_then(Value::as_f64).unwrap_or(0.0);
    let experts = facts.get("experts").and_then(Value::as_f64).unwrap_or(0.0);
    let active = facts.get("activeB").and_then(Value::as_f64).unwrap_or(0.0);
    let speed_first = values.get("speedFirst") == Some(&json!(true));
    let mut c = String::new();
    c.push_str("---\ntags:\n- gguf\n- wickbook\n- lightsmith-lab\n---\n\n");
    c.push_str(&format!("# {name}\n\nA WickBook file made in the Lightsmith Lab from {from}.\n\n## Size\n\n"));
    if params > 0.0 {
        let words = params_words(params);
        if experts > 0.0 && active > 0.0 {
            c.push_str(&format!("- Source model: **{words} parameters** ({} weights), {}B active per token.\n", commas(params), js::num_text(active)));
        } else {
            c.push_str(&format!("- Source model: **{words} parameters** ({} weights).\n", commas(params)));
        }
        c.push_str(&format!(
            "- Hugging Face's size field undercounts this file: it counts the packed index bytes of the WickBook file as if they were weights, so it shows far fewer parameters than the model has. The model has {words} parameters, counted from the source model's own tensors.\n"
        ));
    } else {
        c.push_str("- Source model: parameter count not read.\n");
    }
    let bits = rep.get("bits").map(|v| js::string(Some(v))).filter(|t| !t.is_empty() && t != "undefined" && t != "null").or_else(|| values.get("bits").map(|v| js::string(Some(v))));
    if let Some(bits) = bits {
        c.push_str(&format!("- Coded parts: {bits} bits a weight, code books and row scales counted.\n"));
    }
    if let Some(gb) = rep.get("realSizeGB").filter(|v| v.is_number()) {
        c.push_str(&format!("- WickBook file: {} GB.\n", js::num_text(gb.as_f64().unwrap_or(0.0))));
    }
    c.push_str("\n## How it was made\n\n");
    c.push_str("- Method: WickBook, the Models project's code-book squeeze: a small learned code book per part and a width picked for every 128-row tile under one exact size.\n");
    for (k, label) in [("plan", "Width picked"), ("parts", "Parts coded"), ("base", "Type for the rest")] {
        if let Some(v) = values.get(k) {
            c.push_str(&format!("- {label}: {}\n", js::string(Some(v))));
        }
    }
    c.push_str(&format!("- Speed first: {}\n", if speed_first { "on (only the 2-bit and 4-bit widths the fast kernel runs, shared signs)" } else { "off" }));
    if !recipe_version.is_empty() {
        c.push_str(&format!("- Recipe version: {recipe_version}\n"));
    }
    c.push_str("\n## Files\n\n");
    let wb = js::string_or_empty(rep.get("wickbookFile"));
    if !wb.is_empty() {
        c.push_str(&format!("- `{}`: the packed WickBook file. It runs only on an engine with the WickBook kernel (Lamplight).\n", file_name(&wb)));
    }
    if rep.get("preview") == Some(&json!(true)) {
        let f = js::string_or_empty(rep.get("file"));
        c.push_str(&format!("- `{}`: the preview, the same codes decoded back to BF16. Full size; runs on any llama.cpp.\n", file_name(&f)));
    }
    c.push_str("\nQuality and speed: not measured with this card; unproven in our lab, as we have yet to test.\n");
    c
}

fn go(b: &Brain, id: &str, p: BookPlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let log_fn = dir_log(p.work.clone());
    let log: Log = &log_fn;
    let res = (|| -> Result<(), String> {
        std::fs::create_dir_all(&p.work).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&p.folder).map_err(|e| e.to_string())?;
        let report_file = p.work.join("wickbook-report.json");
        let _ = std::fs::remove_file(&report_file);
        lab.tell(b, &cfg, id, |r| {
            r["steps"][0]["state"] = json!("running");
            r["step"] = r["steps"][0]["id"].clone();
            r["stepLabel"] = r["steps"][0]["label"].clone();
        });
        let (exe, pre) = p.exe.clone().ok_or("The WickBook recipe names no program.")?;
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
        let file = js::string_or_empty(rep.get("file"));
        let file = if file.is_empty() { js::ps(&p.out) } else { file };
        if !js::exists(Path::new(&file)) {
            return Err(format!("WickBook ended without writing its file ({file})."));
        }
        let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        let size_gb = crate::lab_gguf::round1(bytes as f64 / GB);
        let version = p.spec.as_ref().map(|s| s.version.clone()).unwrap_or_default();
        let card = p.folder.join("README.md");
        std::fs::write(&card, model_card(&p.name, &js::string_or_empty(p.brain.get("name")), &p.facts, &rep, &p.values, &version)).map_err(|e| e.to_string())?;
        let report = json!({
            "wickbook": rep, "file": file, "folder": js::ps(&p.folder), "card": js::ps(&card), "sizeGB": js::num(size_gb), "fromGB": js::num(p.size_gb),
            "params": p.facts.get("params").cloned().unwrap_or(Value::Null), "settings": p.values, "at": js::num(js::now_ms().floor()),
            "recipe": p.spec.as_ref().map(|s| json!({ "version": s.version, "source": s.source })).unwrap_or(Value::Null),
        });
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "gguf": file, "folder": js::ps(&p.folder), "card": js::ps(&card) });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_counts_in_words() {
        assert_eq!(params_words(4_020_000_000.0), "4B");
        assert_eq!(params_words(4_210_000_000.0), "4.2B");
        assert_eq!(params_words(35_100_000_000.0), "35B");
        assert_eq!(params_words(600_000_000.0), "600M");
        assert_eq!(commas(4_021_000_000.0), "4,021,000,000");
        assert_eq!(commas(999.0), "999");
    }

    #[test]
    fn the_model_card_states_the_real_size() {
        let facts = json!({ "params": 4_021_000_000.0, "experts": 0, "activeB": 4.0 }).as_object().cloned().unwrap();
        let rep = json!({ "bits": 2.0625, "preview": true, "file": "/x/y/qwen-wb.gguf", "wickbookFile": "/x/y/qwen-wb.gguf.wb.gguf", "realSizeGB": 1.3 });
        let values = json!({ "plan": "tile", "parts": "all", "base": "Q8_0", "speedFirst": true }).as_object().cloned().unwrap();
        let c = model_card("Qwen WickBook", "Qwen3.5 4B", &facts, &rep, &values, "2026-12-07");
        assert!(c.contains("**4B parameters** (4,021,000,000 weights)"), "{c}");
        assert!(c.contains("Hugging Face's size field undercounts"), "{c}");
        assert!(c.contains("packed index bytes"), "{c}");
        assert!(c.contains("Speed first: on"), "{c}");
        assert!(c.contains("`qwen-wb.gguf.wb.gguf`") && c.contains("`qwen-wb.gguf`"), "{c}");
        assert!(!c.contains("/x/y"), "no folder paths in a card: {c}");
        // A mixture of experts says how many are active.
        let moe = json!({ "params": 35_100_000_000.0, "experts": 256, "activeB": 3.2 }).as_object().cloned().unwrap();
        assert!(model_card("M", "Big", &moe, &json!({}), &Map::new(), "").contains("**35B parameters** (35,100,000,000 weights), 3.2B active"));
    }
}
