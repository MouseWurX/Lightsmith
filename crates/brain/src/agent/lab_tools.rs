// The Lab's tools for the assistant (Models project ask A2, gap list item 7): watch the Lab, check a filled Lab form,
// queue a free job, stop one, read a run's report, and write a Forge plan. Lightsmith's own; off unless "Lab tools in
// chat" (config.json `labChat`) is on. docs/lab-tools.md is the contract the Models project's lessons teach.
//
// Every tool goes through the Lab's own routes, the same ones the Lab screens use, through a `LabDoor`: the brain's
// route table in the app (only for the Lab groups Lightsmith runs here), a fake in tests. A tool can reach only the
// routes in `ROUTES` below. None of them rents a machine or spends money: starting a Forge run, the Forge start
// switch, the rented-machine routes and the protocol's step runs are left out on purpose, and a Forge plan is always
// written with its caps at 0, so only the owner's own press in the Lab can spend.
//
// A job is never started in the middle of a chat turn: the chat model is on the graphics card then. lab_start puts it
// in the Lab's queue (lab_queue.rs), which starts it once the assistant is done and the Lab is free, unloading the
// chat model as the queue always does.

use crate::js;
use crate::Reply;
use serde_json::{json, Value};
use std::sync::OnceLock;

/// The tools, in the order they are offered.
pub const NAMES: &[&str] = &["lab_status", "lab_form", "lab_start", "lab_stop", "lab_report", "forge_plan"];

/// The only routes a Lab tool may call (method, path). Nothing here spends money; a test keeps it that way.
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/lab"),
    ("GET", "/api/lab/runs"),
    ("POST", "/api/lab/plan"),
    ("POST", "/api/lab/estimate"),
    ("POST", "/api/lab/home/plan"),
    ("POST", "/api/lab/queue"),
    ("POST", "/api/lab/stop"),
    ("POST", "/api/lab/forge/plan"),
    ("POST", "/api/lab/forge/save"),
];

/// The job kinds the tools know, and the queue kind each goes in as.
const KINDS: &[&str] = &["make", "mix", "stack", "experts", "refusals", "challenge"];

/// How the tools reach the Lab.
pub trait LabDoor: Send + Sync {
    /// The route's answer. None when Lightsmith doesn't run that part of the Lab on this computer.
    fn call(&self, method: &str, path: &str, body: Value) -> Option<Reply>;
}

/// The app's way in: the brain's own Lab routes, for the groups bob-core runs here (Brain::groups). A Lab group that
/// is still Node's answers None, so a tool never starts a second Lab beside Node's.
pub struct BrainLab(pub crate::Brain);

impl LabDoor for BrainLab {
    fn call(&self, method: &str, path: &str, body: Value) -> Option<Reply> {
        let on = self.0.groups.lock().unwrap().clone();
        let r = crate::find(&on, method, path)?;
        let call = if method == "GET" { crate::Call::get(path) } else { crate::Call::post(path, body) };
        Some((r.handle)(&self.0, &call))
    }
}

/// The tools' schemas (lab_tools.json).
pub fn schemas() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(include_str!("lab_tools.json")).expect("lab_tools.json is valid JSON"))
}

pub fn schema(name: &str) -> Option<&'static Value> {
    schemas().get(name)
}

pub fn is_lab_tool(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Reads and changes nothing.
pub fn is_look(name: &str) -> bool {
    matches!(name, "lab_status" | "lab_form" | "lab_report")
}

/// The tool's line in the chat.
pub fn summary(name: &str, args: &Value) -> String {
    let s = |k: &str| js::string_or_empty(args.get(k));
    match name {
        "lab_status" => "Lab: status".into(),
        "lab_form" => format!("Lab: check a {} form", kind_word(&s("kind"))),
        "lab_start" => format!("Lab: queue a {} job", kind_word(&s("kind"))),
        "lab_stop" => if s("queued").is_empty() { "Lab: stop the running job".into() } else { format!("Lab: take {} out of the queue", s("queued")) },
        "lab_report" => if s("run").is_empty() { "Lab: newest report".into() } else { format!("Lab: report {}", s("run")) },
        "forge_plan" => if args.get("save") == Some(&json!(true)) { "Forge: write and save a plan".into() } else { "Forge: write a plan".into() },
        _ => name.into(),
    }
}

fn kind_word(k: &str) -> &str {
    match k {
        "make" => "make-smaller",
        "mix" => "mix",
        "stack" => "stack",
        "experts" => "experts-from-models",
        "refusals" => "fewer-refusals",
        "challenge" => "challenge",
        _ => "Lab",
    }
}

const NOT_HERE: &str = "The Lab isn't running in Lightsmith on this computer yet, so the Lab tools can't reach it. Open the Lab screen instead.";

/// Runs one Lab tool. Ok is the answer the model reads; Err a message the loop writes as "Error: ...".
pub fn run(door: &dyn LabDoor, name: &str, args: &Value) -> Result<String, String> {
    match name {
        "lab_status" => status(door),
        "lab_form" => form(door, args),
        "lab_start" => start(door, args),
        "lab_stop" => stop(door, args),
        "lab_report" => report(door, args),
        "forge_plan" => forge(door, args),
        _ => Err(format!("{name} is not a Lab tool.")),
    }
}

/// One route, through the door. Only `ROUTES`; a route that answers an error gives its words.
fn ask(door: &dyn LabDoor, method: &str, path: &str, body: Value) -> Result<Value, String> {
    if !ROUTES.contains(&(method, path)) {
        return Err(format!("The Lab tools can't use {method} {path}."));
    }
    let r = door.call(method, path, body).ok_or_else(|| NOT_HERE.to_string())?;
    if r.status != 200 {
        let why = js::string_or_empty(r.body.get("error"));
        return Err(if why.is_empty() { format!("The Lab answered {}.", r.status) } else { why });
    }
    Ok(r.body)
}

fn list(v: Option<&Value>) -> Vec<Value> {
    v.and_then(Value::as_array).cloned().unwrap_or_default()
}

fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(x) => x.to_string(),
    }
}

/// A value as short JSON, cut at `n` characters.
fn short(v: &Value, n: usize) -> String {
    let t = v.to_string();
    if t.chars().count() > n {
        format!("{}...", t.chars().take(n).collect::<String>())
    } else {
        t
    }
}

fn lines(head: &str, items: &[String]) -> String {
    if items.is_empty() {
        String::new()
    } else {
        format!("{head}:\n{}\n", items.iter().map(|x| format!("- {x}")).collect::<Vec<_>>().join("\n"))
    }
}

fn run_line(r: &Value) -> String {
    let mut s = format!("{} ({}, {}): {}", text(r.get("id")), text(r.get("kind")), text(r.get("name")), text(r.get("state")));
    let step = text(r.get("stepLabel"));
    if !step.is_empty() {
        s.push_str(&format!(", step {step}"));
    }
    if let Some(p) = r.get("progress").filter(|p| !p.is_null()) {
        s.push_str(&format!(", progress {}", short(p, 80)));
    }
    let err = text(r.get("error"));
    if !err.is_empty() {
        s.push_str(&format!(", error: {}", js::slice(&err, 200)));
    }
    s
}

fn status(door: &dyn LabDoor) -> Result<String, String> {
    let lab = ask(door, "GET", "/api/lab", Value::Null)?;
    let runs = list(lab.get("runs"));
    let running: Vec<String> = runs.iter().filter(|r| r.get("state") == Some(&json!("running"))).map(run_line).collect();
    let recent: Vec<String> = runs.iter().filter(|r| r.get("state") != Some(&json!("running"))).take(5).map(run_line).collect();
    let q = lab.get("queue").cloned().unwrap_or(Value::Null);
    let queued: Vec<String> = list(q.get("items")).iter().filter(|x| matches!(x.get("state").and_then(Value::as_str), Some("waiting" | "running"))).map(|x| format!("{} ({}, {}): {}", text(x.get("id")), text(x.get("kind")), text(x.get("label")), text(x.get("state")))).collect();
    let brains: Vec<String> = list(lab.get("brains")).iter().take(40).map(|x| {
        let size = x.get("sizeGB").filter(|v| !v.is_null()).map(|v| format!(", {} GB", text(Some(v)))).unwrap_or_default();
        format!("{} ({}{size})", text(x.get("id")), text(x.get("name")))
    }).collect();
    let sets: Vec<String> = list(lab.get("lessonSets")).iter().take(40).map(|x| format!("{} ({}, {} lessons)", text(x.get("id")), text(x.get("name")), text(x.get("count")))).collect();
    let mut out = String::new();
    let busy = lab.get("busy") == Some(&json!(true));
    out.push_str(if busy { "The Lab is busy.\n" } else { "The Lab is free.\n" });
    if q.get("paused") == Some(&json!(true)) {
        out.push_str("The queue is paused; nothing in it starts until the owner resumes it in the Lab.\n");
    }
    out.push_str(&lines("Running", &running));
    out.push_str(&lines("Queue", &queued));
    out.push_str(&lines("Recent runs (newest first)", &recent));
    out.push_str(&lines("Models the Lab can start from", &brains));
    out.push_str(&lines("Lesson sets", &sets));
    Ok(out.trim_end().to_string())
}

fn kind_of(args: &Value) -> Result<String, String> {
    let k = js::string_or_empty(args.get("kind"));
    if KINDS.contains(&k.as_str()) {
        Ok(k)
    } else {
        Err(format!("kind must be one of: {}.", KINDS.join(", ")))
    }
}

fn form_of(args: &Value) -> Result<Value, String> {
    match args.get("form") {
        Some(f @ Value::Object(_)) => Ok(f.clone()),
        _ => Err("form must be an object with the form's fields.".into()),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    list(v).iter().map(|x| text(Some(x))).filter(|s| !s.is_empty()).collect()
}

/// The checks a filled form gets: problems first (a job with any can't start), then what it would do.
fn checked(door: &dyn LabDoor, kind: &str, f: &Value) -> Result<(Vec<String>, String), String> {
    match kind {
        "make" => {
            let p = ask(door, "POST", "/api/lab/plan", json!({ "recipe": f }))?;
            let problems = strings(p.get("problems"));
            let steps: Vec<String> = list(p.get("steps")).iter().map(|s| text(s.get("label"))).collect();
            let mut out = lines("Steps", &steps) + &lines("Notes", &strings(p.get("notes")));
            if problems.is_empty() {
                if let Ok(e) = ask(door, "POST", "/api/lab/estimate", json!({ "recipe": f })) {
                    out.push_str(&lines("Estimate", &strings(e.get("words"))));
                }
            }
            Ok((problems, out))
        }
        "mix" | "stack" | "experts" | "refusals" => {
            let p = ask(door, "POST", "/api/lab/home/plan", json!({ "kind": kind, "form": f }))?;
            let mut out = lines("Notes", &strings(p.get("notes")));
            if let Some(d) = p.get("diskGB").filter(|d| !d.is_null()) {
                out.push_str(&format!("Disk needed: about {} GB\n", text(Some(d))));
            }
            Ok((strings(p.get("problems")), out))
        }
        _ => {
            // A challenge has no check of its own in the Lab; the model it scores must be one the Lab knows.
            let lab = ask(door, "GET", "/api/lab", Value::Null)?;
            let from = js::string_or_empty(f.get("from"));
            let known = list(lab.get("brains")).iter().any(|b| text(b.get("id")) == from);
            let problems = if known { vec![] } else { vec!["Pick a model to challenge: from must be a model id from lab_status.".to_string()] };
            let packs = strings(f.get("packs"));
            Ok((problems, if packs.is_empty() { "Packs: the Lab's default packs\n".into() } else { format!("Packs: {}\n", packs.join(", ")) }))
        }
    }
}

fn form(door: &dyn LabDoor, args: &Value) -> Result<String, String> {
    let kind = kind_of(args)?;
    let f = form_of(args)?;
    let (problems, out) = checked(door, &kind, &f)?;
    let head = if problems.is_empty() { "The form is ready. lab_start queues it.\n".to_string() } else { lines("Fix these before it can start", &problems) };
    Ok(format!("{head}{out}").trim_end().to_string())
}

/// The queue entry's body: the same request the Lab screen's Start button sends.
fn queue_body(kind: &str, f: &Value) -> (String, Value) {
    match kind {
        "make" => ("make".into(), json!({ "recipe": f })),
        "challenge" => ("challenge".into(), json!({ "challenge": f })),
        k => ("home".into(), json!({ "kind": k, "form": f })),
    }
}

fn start(door: &dyn LabDoor, args: &Value) -> Result<String, String> {
    let kind = kind_of(args)?;
    let f = form_of(args)?;
    let (problems, _) = checked(door, &kind, &f)?;
    if !problems.is_empty() {
        return Err(format!("Not queued. Fix these first: {}", problems.join(" ")));
    }
    let (qkind, body) = queue_body(&kind, &f);
    let given = js::string_or_empty(args.get("label"));
    let label = if given.trim().is_empty() { format!("{} {}", kind_word(&kind), js::string_or_empty(f.get("name").or(f.get("from")))).trim().to_string() } else { given };
    let before: Vec<String> = queue_ids(door)?;
    ask(door, "POST", "/api/lab/queue", json!({ "add": { "kind": qkind, "body": body, "label": label } }))?;
    // The answer is the queue as it was before its look; ask again for the entry just added.
    let after = ask(door, "POST", "/api/lab/queue", json!({}))?;
    let added = list(after.pointer("/queue/items")).into_iter().find(|x| !before.contains(&text(x.get("id"))));
    let paused = after.pointer("/queue/paused") == Some(&json!(true));
    let id = added.as_ref().map(|x| text(x.get("id"))).unwrap_or_default();
    let mut out = format!("Queued as {id} ({label}). It starts on this computer once this reply is finished and the Lab is free; the chat model is unloaded while it runs. Watch it with lab_status.");
    if paused {
        out.push_str(" The queue is paused, so it waits until the owner resumes the queue in the Lab.");
    }
    Ok(out)
}

fn queue_ids(door: &dyn LabDoor) -> Result<Vec<String>, String> {
    let q = ask(door, "POST", "/api/lab/queue", json!({}))?;
    Ok(list(q.pointer("/queue/items")).iter().map(|x| text(x.get("id"))).collect())
}

fn stop(door: &dyn LabDoor, args: &Value) -> Result<String, String> {
    let queued = js::string_or_empty(args.get("queued"));
    if !queued.is_empty() {
        let before = queue_ids(door)?;
        if !before.contains(&queued) {
            return Err(format!("There is no queue entry {queued}. lab_status lists them."));
        }
        let q = ask(door, "POST", "/api/lab/queue", json!({ "remove": queued }))?;
        let still = list(q.pointer("/queue/items")).iter().any(|x| text(x.get("id")) == queued);
        return Ok(if still { format!("{queued} is running, so it stays in the queue. Call lab_stop with no queued id to stop it.") } else { format!("Took {queued} out of the queue.") });
    }
    let r = ask(door, "POST", "/api/lab/stop", json!({}))?;
    Ok(if r.get("stopped") == Some(&json!(true)) { "Stopping the running Lab job. Its report says how far it got.".into() } else { "No Lab job is running.".into() })
}

fn report(door: &dyn LabDoor, args: &Value) -> Result<String, String> {
    let want = js::string_or_empty(args.get("run"));
    let lab = ask(door, "GET", "/api/lab", Value::Null)?;
    let mut runs = list(lab.get("runs"));
    let found = |runs: &[Value]| -> Option<Value> {
        if want.is_empty() {
            runs.first().cloned()
        } else {
            runs.iter().find(|r| text(r.get("id")) == want).cloned()
        }
    };
    let mut hit = found(&runs);
    if hit.is_none() && !want.is_empty() {
        // The Forge's and the protocol's runs keep their records apart (runs/<id>/run.json).
        runs = list(ask(door, "GET", "/api/lab/runs", Value::Null)?.get("runs"));
        hit = found(&runs);
    }
    let Some(r) = hit else {
        return Err(if want.is_empty() { "The Lab has no runs yet.".into() } else { format!("There is no run {want}. lab_status lists the recent ones.") });
    };
    let mut out = run_line(&r) + "\n";
    let steps: Vec<String> = list(r.get("steps")).iter().map(|s| format!("{}: {}", text(s.get("label")).trim(), text(s.get("state")))).collect();
    out.push_str(&lines("Steps", &steps));
    out.push_str(&lines("Notes", &strings(r.get("notes"))));
    if let Some(rep) = r.get("report").filter(|v| !v.is_null()) {
        out.push_str(&format!("Report: {}\n", short(rep, 6000)));
    }
    for k in ["outputs", "sizeGB"] {
        if let Some(v) = r.get(k).filter(|v| !v.is_null()) {
            out.push_str(&format!("{k}: {}\n", short(v, 1500)));
        }
    }
    Ok(out.trim_end().to_string())
}

/// The form with its caps at 0: the owner sets them in the Forge tab before a run.
fn capped(mut f: Value) -> Value {
    if let Some(o) = f.as_object_mut() {
        o.insert("hours_max".into(), json!(0));
        o.insert("dollars_max".into(), json!(0));
    }
    f
}

fn forge(door: &dyn LabDoor, args: &Value) -> Result<String, String> {
    let f = capped(form_of(args)?);
    let p = ask(door, "POST", "/api/lab/forge/plan", json!({ "form": f }))?;
    let problems = strings(p.get("problems"));
    // The caps note is the owner's to act on, not the model's.
    let notes: Vec<String> = strings(p.get("notes")).into_iter().filter(|n| !n.starts_with("The caps are 0")).collect();
    let mut out = String::new();
    out.push_str(&lines("Problems", &problems));
    out.push_str(&lines("Notes", &notes));
    if let Some(h) = p.get("hours").filter(|h| !h.is_null()) {
        out.push_str(&format!("Training time: about {} hours on a rented machine.\n", text(Some(h))));
    }
    let save = args.get("save") == Some(&json!(true));
    if save && problems.is_empty() {
        let s = ask(door, "POST", "/api/lab/forge/save", json!({ "form": f }))?;
        out.push_str(&format!("Saved as {}. It is in the Lab's Forge tab with its time and spending caps at 0; the owner sets the caps and presses Start there. Nothing rents until then.\n", text(s.get("file"))));
    } else if save {
        out.push_str("Not saved: fix the problems first.\n");
    } else {
        let plan = p.get("text").map(|t| text(Some(t))).unwrap_or_default();
        if !plan.is_empty() {
            out.push_str(&format!("Plan:\n{}\n", js::slice(&plan, 6000)));
        }
        out.push_str("Not saved. Call again with save true to save it for the owner.\n");
    }
    Ok(out.trim_end().to_string())
}

/// What a Lab tool may never reach: a route that rents or spends, or that switches spending on.
pub fn spends(method: &str, path: &str) -> bool {
    method == "POST" && (path.starts_with("/api/rent/") || matches!(path, "/api/lab/forge/allow" | "/api/lab/step/run" | "/api/lab/protocol/run" | "/api/lab/pipeline/go"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A Lab in memory: answers what each route would, and records every call.
    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<(String, String, Value)>>,
        queue: Mutex<Vec<Value>>,
        running: Mutex<bool>,
        here: bool,
    }

    impl Fake {
        fn new() -> Fake {
            Fake { here: true, ..Default::default() }
        }
        fn paths(&self) -> Vec<String> {
            self.calls.lock().unwrap().iter().map(|c| format!("{} {}", c.0, c.1)).collect()
        }
        fn last_body(&self, path: &str) -> Value {
            self.calls.lock().unwrap().iter().rev().find(|c| c.1 == path).map(|c| c.2.clone()).unwrap()
        }
    }

    impl LabDoor for Fake {
        fn call(&self, method: &str, path: &str, body: Value) -> Option<Reply> {
            if !self.here {
                return None;
            }
            self.calls.lock().unwrap().push((method.into(), path.into(), body.clone()));
            let ok = |v| Some(Reply::json(200, v));
            match path {
                "/api/lab" => ok(json!({
                    "busy": *self.running.lock().unwrap(),
                    "runs": [
                        { "id": "r2", "kind": "make", "name": "Small", "state": "running", "stepLabel": "Cut", "progress": { "done": 3, "of": 10 } },
                        { "id": "r1", "kind": "make", "name": "Older", "state": "done", "steps": [{ "id": "cut", "label": "Cut", "state": "done" }], "notes": ["Kept 96 experts."], "report": { "surprise": 1.02 } }
                    ],
                    "brains": [{ "id": "qwen-a3b", "name": "Qwen A3B", "sizeGB": 17 }],
                    "lessonSets": [{ "id": "bob-jobs", "name": "Bob jobs", "count": 65 }],
                    "queue": { "paused": false, "items": self.queue.lock().unwrap().clone() }
                })),
                "/api/lab/runs" => ok(json!({ "runs": [{ "id": "run-forge-1", "kind": "forge", "name": "Heal", "state": "done" }] })),
                "/api/lab/plan" => {
                    let named = body.pointer("/recipe/name").is_some_and(|n| n != "");
                    ok(json!({ "problems": if named { json!([]) } else { json!(["Give it a name."]) }, "notes": [], "steps": [{ "id": "cut", "label": "Cut experts" }, { "id": "test", "label": "Test" }] }))
                }
                "/api/lab/estimate" => ok(json!({ "words": ["Here: about 20 to 30 minutes on this computer, free."] })),
                "/api/lab/home/plan" => ok(json!({ "problems": [], "notes": ["Both are the same family."], "diskGB": 18 })),
                "/api/lab/queue" => {
                    let mut q = self.queue.lock().unwrap();
                    let before = json!({ "paused": false, "items": q.clone() });
                    if let Some(a) = body.get("add") {
                        let n = q.len() + 1;
                        q.push(json!({ "id": format!("q-{n}"), "kind": a["kind"], "label": a["label"], "state": "waiting" }));
                    } else if let Some(id) = body.get("remove") {
                        q.retain(|x| &x["id"] != id || x["state"] == "running");
                    }
                    let now = json!({ "paused": false, "items": q.clone() });
                    ok(json!({ "queue": if body.get("add").is_some() { before } else { now } }))
                }
                "/api/lab/stop" => {
                    let mut r = self.running.lock().unwrap();
                    let was = *r;
                    *r = false;
                    ok(json!({ "stopped": was }))
                }
                "/api/lab/forge/plan" => ok(json!({ "problems": [], "notes": ["The caps are 0, so this plan can be saved and read but never started."], "hours": 6, "text": "{ \"run\": \"heal\" }" })),
                "/api/lab/forge/save" => ok(json!({ "file": "heal.json" })),
                _ => Some(Reply::err(404, "no such route")),
            }
        }
    }

    #[test]
    fn every_tool_has_a_schema_and_the_schemas_name_themselves() {
        for n in NAMES {
            let s = schema(n).unwrap_or_else(|| panic!("{n} has no schema"));
            assert_eq!(s["function"]["name"], json!(n));
            assert!(s["function"]["description"].as_str().unwrap().len() > 30);
        }
        assert_eq!(schemas().as_object().unwrap().len(), NAMES.len());
    }

    #[test]
    fn no_tool_route_spends_money_and_every_route_exists() {
        for (m, p) in ROUTES {
            assert!(!spends(m, p), "{m} {p} spends");
            assert!(crate::ROUTES.iter().any(|r| r.method == *m && r.path == *p), "{m} {p} isn't a brain route");
            let group = crate::ROUTES.iter().find(|r| r.method == *m && r.path == *p).unwrap().group;
            assert!(!group.starts_with("rent"), "{m} {p} is in {group}");
        }
        // The routes that do spend are known to `spends`, and the tools refuse anything outside ROUTES.
        for p in ["/api/rent/add", "/api/lab/forge/allow", "/api/lab/step/run", "/api/lab/pipeline/go", "/api/lab/protocol/run"] {
            assert!(spends("POST", p));
            let f = Fake::new();
            assert!(ask(&f, "POST", p, json!({})).unwrap_err().contains("can't use"));
            assert!(f.paths().is_empty(), "nothing went through");
        }
    }

    #[test]
    fn status_shows_the_running_job_the_queue_models_and_sets() {
        let f = Fake::new();
        *f.running.lock().unwrap() = true;
        let t = run(&f, "lab_status", &json!({})).unwrap();
        assert!(t.starts_with("The Lab is busy."));
        assert!(t.contains("r2 (make, Small): running, step Cut, progress {\"done\":3,\"of\":10}"), "{t}");
        assert!(t.contains("r1 (make, Older): done"));
        assert!(t.contains("qwen-a3b (Qwen A3B, 17 GB)"));
        assert!(t.contains("bob-jobs (Bob jobs, 65 lessons)"));
    }

    #[test]
    fn a_form_with_problems_names_them_and_does_not_queue() {
        let f = Fake::new();
        let t = run(&f, "lab_form", &json!({ "kind": "make", "form": { "from": "qwen-a3b" } })).unwrap();
        assert!(t.starts_with("Fix these before it can start:\n- Give it a name."), "{t}");
        assert!(!f.paths().contains(&"POST /api/lab/estimate".to_string()), "no estimate while it has problems");
        let e = run(&f, "lab_start", &json!({ "kind": "make", "form": { "from": "qwen-a3b" } })).unwrap_err();
        assert!(e.starts_with("Not queued."));
        assert!(f.queue.lock().unwrap().is_empty());
        assert!(run(&f, "lab_form", &json!({ "kind": "bake", "form": {} })).unwrap_err().starts_with("kind must be"));
        assert!(run(&f, "lab_form", &json!({ "kind": "make", "form": "x" })).unwrap_err().starts_with("form must be"));
    }

    #[test]
    fn a_ready_form_gets_its_steps_and_estimate() {
        let f = Fake::new();
        let t = run(&f, "lab_form", &json!({ "kind": "make", "form": { "name": "Small", "from": "qwen-a3b" } })).unwrap();
        assert!(t.starts_with("The form is ready."));
        assert!(t.contains("- Cut experts") && t.contains("Here: about 20 to 30 minutes"), "{t}");
        let t = run(&f, "lab_form", &json!({ "kind": "mix", "form": { "name": "Blend", "a": "x", "b": "y" } })).unwrap();
        assert!(t.contains("Disk needed: about 18 GB"));
        assert_eq!(f.last_body("/api/lab/home/plan"), json!({ "kind": "mix", "form": { "name": "Blend", "a": "x", "b": "y" } }));
        let t = run(&f, "lab_form", &json!({ "kind": "challenge", "form": { "from": "nope" } })).unwrap();
        assert!(t.contains("Pick a model to challenge"));
    }

    #[test]
    fn start_queues_the_same_request_the_lab_screen_sends() {
        let f = Fake::new();
        let t = run(&f, "lab_start", &json!({ "kind": "make", "form": { "name": "Small", "from": "qwen-a3b" } })).unwrap();
        assert!(t.starts_with("Queued as q-1 (make-smaller Small)."), "{t}");
        assert_eq!(f.last_body("/api/lab/queue"), json!({}));
        let add = f.calls.lock().unwrap().iter().find(|c| c.2.get("add").is_some()).unwrap().2.clone();
        assert_eq!(add, json!({ "add": { "kind": "make", "body": { "recipe": { "name": "Small", "from": "qwen-a3b" } }, "label": "make-smaller Small" } }));
        run(&f, "lab_start", &json!({ "kind": "refusals", "form": { "name": "Calm", "from": "qwen-a3b" }, "label": "Calm" })).unwrap();
        run(&f, "lab_start", &json!({ "kind": "challenge", "form": { "from": "qwen-a3b" } })).unwrap();
        let q = f.queue.lock().unwrap().clone();
        assert_eq!(q.iter().map(|x| x["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["make", "home", "challenge"]);
        assert!(!f.paths().iter().any(|p| p == "POST /api/lab/start"), "never started mid-turn");
    }

    #[test]
    fn stop_stops_the_job_or_takes_an_entry_out() {
        let f = Fake::new();
        assert_eq!(run(&f, "lab_stop", &json!({})).unwrap(), "No Lab job is running.");
        *f.running.lock().unwrap() = true;
        assert!(run(&f, "lab_stop", &json!({})).unwrap().starts_with("Stopping"));
        f.queue.lock().unwrap().push(json!({ "id": "q-9", "kind": "ladder", "label": "x", "state": "waiting" }));
        assert_eq!(run(&f, "lab_stop", &json!({ "queued": "q-9" })).unwrap(), "Took q-9 out of the queue.");
        assert!(run(&f, "lab_stop", &json!({ "queued": "q-9" })).unwrap_err().contains("no queue entry"));
    }

    #[test]
    fn report_reads_a_run_from_either_list() {
        let f = Fake::new();
        let t = run(&f, "lab_report", &json!({ "run": "r1" })).unwrap();
        assert!(t.contains("- Cut: done") && t.contains("- Kept 96 experts.") && t.contains("Report: {\"surprise\":1.02}"), "{t}");
        assert!(run(&f, "lab_report", &json!({})).unwrap().starts_with("r2 "));
        assert!(run(&f, "lab_report", &json!({ "run": "run-forge-1" })).unwrap().starts_with("run-forge-1 (forge, Heal): done"));
        assert!(run(&f, "lab_report", &json!({ "run": "zz" })).unwrap_err().starts_with("There is no run zz"));
    }

    #[test]
    fn a_forge_plan_is_always_written_with_its_caps_at_zero() {
        let f = Fake::new();
        let t = run(&f, "forge_plan", &json!({ "form": { "run": "heal", "hours_max": 40, "dollars_max": 300 } })).unwrap();
        assert_eq!(f.last_body("/api/lab/forge/plan"), json!({ "form": { "run": "heal", "hours_max": 0, "dollars_max": 0 } }));
        assert!(t.contains("Not saved.") && !t.contains("The caps are 0"), "{t}");
        let t = run(&f, "forge_plan", &json!({ "form": { "run": "heal", "dollars_max": 300 }, "save": true })).unwrap();
        assert_eq!(f.last_body("/api/lab/forge/save")["form"]["dollars_max"], json!(0));
        assert!(t.contains("Saved as heal.json") && t.contains("presses Start"), "{t}");
    }

    #[test]
    fn without_the_lab_here_every_tool_says_so() {
        let f = Fake { here: false, ..Default::default() };
        for n in NAMES {
            let args = json!({ "kind": "make", "form": { "name": "x" } });
            assert_eq!(run(&f, n, &args).unwrap_err(), NOT_HERE, "{n}");
        }
    }

    fn brain_home(tag: &str) -> (std::path::PathBuf, crate::Brain) {
        let root = std::env::temp_dir().join(format!("ls-lab-tools-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("inn").join("bob")).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        let b = crate::Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), crate::Machine::test());
        (root, b)
    }

    #[test]
    fn through_the_real_brain_only_the_groups_run_here_answer() {
        let (root, b) = brain_home("groups");
        let door = BrainLab(b.twin());
        // No Lab group runs in Rust: the tools say the Lab isn't here, and nothing is written.
        assert_eq!(run(&door, "lab_status", &json!({})).unwrap_err(), NOT_HERE);
        // With the Lab's groups on, they reach the brain's own routes.
        b.start_groups(&["lab-live".into(), "lab-plans".into(), "lab-jobs".into(), "forge-writes".into()]);
        let t = run(&door, "lab_status", &json!({})).unwrap();
        assert!(t.starts_with("The Lab is free."), "{t}");
        let t = run(&door, "lab_form", &json!({ "kind": "make", "form": {} })).unwrap();
        assert!(t.contains("Pick a brain to start from."), "{t}");
        assert!(run(&door, "lab_start", &json!({ "kind": "make", "form": {} })).unwrap_err().starts_with("Not queued."));
        assert_eq!(run(&door, "lab_stop", &json!({})).unwrap(), "No Lab job is running.");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_queue_takes_make_and_home_jobs() {
        let (root, b) = brain_home("queue");
        b.start_groups(&["lab-jobs".into()]);
        let door = BrainLab(b.twin());
        // Straight into the queue (the form checks need a model on disk; the queue itself is what is shown here).
        for (kind, body) in [("make", json!({ "recipe": { "name": "Small" } })), ("home", json!({ "kind": "mix", "form": { "name": "Blend" } }))] {
            let r = ask(&door, "POST", "/api/lab/queue", json!({ "add": { "kind": kind, "body": body, "label": kind } })).unwrap();
            assert!(r.get("queue").is_some());
        }
        let q = ask(&door, "POST", "/api/lab/queue", json!({})).unwrap();
        let kinds: Vec<String> = list(q.pointer("/queue/items")).iter().map(|x| text(x.get("kind"))).collect();
        assert_eq!(kinds, ["make", "home"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn summaries_and_kinds() {
        assert_eq!(summary("lab_start", &json!({ "kind": "make" })), "Lab: queue a make-smaller job");
        assert_eq!(summary("forge_plan", &json!({ "save": true })), "Forge: write and save a plan");
        assert!(is_look("lab_status") && is_look("lab_form") && is_look("lab_report"));
        assert!(!is_look("lab_start") && !is_look("lab_stop") && !is_look("forge_plan"));
    }
}
