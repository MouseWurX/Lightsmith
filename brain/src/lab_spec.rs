// The plug-in point for Lab methods whose rules come from the Models project (heal, WickTrim, and later more squeeze
// methods). Lightsmith owns the screen, the job, Stop, progress and the report; the Models project owns the method.
//
// A method is a spec: a small JSON file that names the program to run, its arguments, the settings the form shows
// and the words to show while it is not ready. The built-in specs live in brain/specs/<id>.json and are compiled in.
// A spec file of the same name in the Lab folder's specs/ wins over the built-in one, so the Models project can try
// a recipe on a real machine before it ships. The contract a program keeps is in docs/lab-recipes.md.
//
// A program prints `progress <0..1>` and `step <words>` lines on its standard output while it works, and writes its
// report (JSON) to the {report} path it was given. Stop ends it. Nothing here ever starts the engine (Lamplight's
// llama-server): only a Lab tool program or a script, the same way the Lab runs llama-quantize.

use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_run::{command, pipe_into, Log};
use crate::Machine;
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The specs compiled in, by id.
const BUILT_IN: [(&str, &str); 6] = [
    ("heal", include_str!("../specs/heal.json")),
    ("wicktrim", include_str!("../specs/wicktrim.json")),
    ("wickbook", include_str!("../specs/wickbook.json")),
    ("trellis", include_str!("../specs/trellis.json")),
    ("dials-cache", include_str!("../specs/dials-cache.json")),
    ("cut-drift", include_str!("../specs/cut-drift.json")),
];

/// One setting a spec shows on its form.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub id: String,
    pub label: String,
    pub hint: String,
    /// "number", "share" (0 to 1, shown as a percentage), "choice" or "switch".
    pub kind: String,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub unit: String,
    pub default: Value,
    /// For a choice: (id, label).
    pub choices: Vec<(String, String)>,
}

/// A method's spec, read from its JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub id: String,
    /// False until the Models project's recipe is in: the form shows, Start does not.
    pub ready: bool,
    pub version: String,
    /// What the page says while the spec is not ready.
    pub waiting: String,
    /// The program: `{ "tool": "llama-xyz" }` (a program in the Lab's engine folder) or `{ "path": "...", "with":
    /// "python" }` (a file beside the spec, or a full path, started by `with` when given).
    pub program: Value,
    /// The arguments. A string is one argument; a list is a group that is left out whole when any of its {fields}
    /// is empty.
    pub args: Vec<Value>,
    pub settings: Vec<Setting>,
    /// Whether it needs the graphics card (the chat model is unloaded first, after asking).
    pub card: bool,
    /// The label of its step in the run.
    pub step_label: String,
    /// "required", "optional" or "none": whether it trains or measures on a Lab lesson set.
    pub lessons: String,
    pub notes: Vec<String>,
    /// Where it came from: "built-in" or the file's path.
    pub source: String,
}

fn text(v: &Value, k: &str) -> String {
    js::string_or_empty(get(v, k))
}

fn number(v: &Value, k: &str, d: f64) -> f64 {
    get(v, k).and_then(Value::as_f64).unwrap_or(d)
}

impl Spec {
    /// A spec from its JSON. Err names what is wrong with it.
    pub fn parse(id: &str, v: &Value, source: &str) -> Result<Spec, String> {
        if !v.is_object() {
            return Err(format!("The {id} spec is not a JSON object."));
        }
        let mut settings = vec![];
        for s in get(v, "settings").and_then(Value::as_array).into_iter().flatten() {
            let sid = text(s, "id");
            if sid.is_empty() || !sid.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(format!("A setting in the {id} spec has no plain id (letters and digits only)."));
            }
            let kind = match text(s, "kind").as_str() {
                "" | "number" => "number",
                "share" => "share",
                "choice" => "choice",
                "switch" => "switch",
                k => return Err(format!("The {id} spec's setting {sid} has a kind the Lab doesn't know: {k}.")),
            };
            let (min, max) = if kind == "share" { (number(s, "min", 0.0), number(s, "max", 1.0)) } else { (number(s, "min", f64::MIN), number(s, "max", f64::MAX)) };
            let choices: Vec<(String, String)> = get(s, "choices").and_then(Value::as_array).into_iter().flatten().map(|c| (text(c, "id"), text(c, "label"))).collect();
            if kind == "choice" && choices.is_empty() {
                return Err(format!("The {id} spec's setting {sid} is a choice with nothing to choose."));
            }
            let default = match kind {
                "switch" => json!(get(s, "default") == Some(&json!(true))),
                "choice" => get(s, "default").filter(|d| choices.iter().any(|c| json!(c.0) == **d)).cloned().unwrap_or_else(|| json!(choices[0].0)),
                _ => js::num(number(s, "default", if min > f64::MIN { min } else { 0.0 }).clamp(min, max)),
            };
            settings.push(Setting { id: sid, label: text(s, "label"), hint: text(s, "hint"), kind: kind.into(), min, max, step: number(s, "step", 0.0), unit: text(s, "unit"), default, choices });
        }
        let lessons = match text(v, "lessons").as_str() {
            "" | "none" => "none",
            "optional" => "optional",
            "required" => "required",
            k => return Err(format!("The {id} spec's lessons must be required, optional or none, not {k}.")),
        };
        Ok(Spec {
            id: id.into(),
            ready: get(v, "ready") == Some(&json!(true)),
            version: text(v, "version"),
            waiting: text(v, "waiting"),
            program: get(v, "program").cloned().unwrap_or(Value::Null),
            args: get(v, "args").and_then(Value::as_array).cloned().unwrap_or_default(),
            settings,
            card: get(v, "card") != Some(&json!(false)),
            step_label: text(v, "stepLabel"),
            lessons: lessons.into(),
            notes: get(v, "notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            source: source.into(),
        })
    }

    /// The form's settings, cleaned: every setting the spec has, each in its range or its default.
    pub fn clean(&self, given: Option<&Value>) -> Map<String, Value> {
        let mut out = Map::new();
        for s in &self.settings {
            let g = given.and_then(|g| g.get(&s.id));
            let v = match s.kind.as_str() {
                "switch" => match g {
                    Some(Value::Bool(b)) => json!(*b),
                    _ => s.default.clone(),
                },
                "choice" => g.filter(|x| s.choices.iter().any(|c| json!(c.0) == **x)).cloned().unwrap_or_else(|| s.default.clone()),
                _ => match g.and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok()))) {
                    Some(n) if n.is_finite() => js::num(n.clamp(s.min, s.max)),
                    _ => s.default.clone(),
                },
            };
            out.insert(s.id.clone(), v);
        }
        out
    }

    /// What the page needs to draw the form: the spec's words and settings, with the values given.
    pub fn view(&self, values: &Map<String, Value>) -> Value {
        let settings: Vec<Value> = self
            .settings
            .iter()
            .map(|s| {
                let mut o = json!({ "id": s.id, "label": s.label, "hint": s.hint, "kind": s.kind, "unit": s.unit, "value": values.get(&s.id).cloned().unwrap_or_else(|| s.default.clone()) });
                if s.min > f64::MIN {
                    o["min"] = js::num(s.min);
                }
                if s.max < f64::MAX {
                    o["max"] = js::num(s.max);
                }
                if s.step > 0.0 {
                    o["step"] = js::num(s.step);
                }
                if !s.choices.is_empty() {
                    o["choices"] = Value::Array(s.choices.iter().map(|(i, l)| json!({ "id": i, "label": l })).collect());
                }
                o
            })
            .collect();
        json!({ "id": self.id, "ready": self.ready, "version": self.version, "waiting": self.waiting, "lessons": self.lessons, "card": self.card, "notes": self.notes, "settings": settings, "source": self.source })
    }
}

/// The folder in the Lab where a spec file wins over the built-in one.
pub fn specs_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("specs")
}

/// The spec for `id`: the Lab folder's file when there is one, else the built-in one. Err when neither reads.
pub fn spec(cfg: &Value, id: &str) -> Result<Spec, String> {
    let file = specs_dir(cfg).join(format!("{id}.json"));
    if js::exists(&file) {
        let v = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()).ok_or_else(|| format!("The {id} spec in {} is not valid JSON.", js::ps(&file)))?;
        return Spec::parse(id, &v, &js::ps(&file));
    }
    let (_, t) = BUILT_IN.iter().find(|(k, _)| *k == id).ok_or_else(|| format!("There is no {id} spec."))?;
    let v: Value = serde_json::from_str(t).map_err(|e| format!("The built-in {id} spec is not valid JSON: {e}"))?;
    Spec::parse(id, &v, "built-in")
}

/// GET /api/lab/specs: every method's spec as the page draws it (defaults filled in).
pub fn get_specs(b: &crate::Brain, _c: &crate::Call) -> crate::Reply {
    let cfg = b.cfg();
    let mut o = Map::new();
    for (id, _) in BUILT_IN {
        o.insert(
            id.into(),
            match spec(&cfg, id) {
                Ok(s) => s.view(&s.clean(None)),
                Err(e) => json!({ "id": id, "ready": false, "waiting": e, "settings": [] }),
            },
        );
    }
    crate::Reply::ok(json!({ "specs": o }))
}

/// A setting's value as one argument: numbers as JavaScript writes them, switches as true or false.
fn arg_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(n) => js::num_text(n.as_f64().unwrap_or(0.0)),
        other => js::string(Some(other)),
    }
}

/// Fills `{field}` in one argument. Err names a field the Lab doesn't give. `empty` is set when a field is empty.
fn fill_one(a: &str, fields: &Map<String, Value>, empty: &mut bool) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = a;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(j) = after.find('}') else {
            out.push_str(&rest[i..]);
            return Ok(out);
        };
        let key = &after[..j];
        let v = fields.get(key).ok_or_else(|| format!("The recipe asks for {{{key}}}, which the Lab doesn't give."))?;
        let t = arg_text(v);
        if t.is_empty() {
            *empty = true;
        }
        out.push_str(&t);
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The spec's arguments with every {field} filled. A group with an empty field is left out whole, and so is a group
/// holding `{switch?}` when that switch is off (when it is on, that word adds nothing and the rest is kept).
pub fn fill(args: &[Value], fields: &Map<String, Value>) -> Result<Vec<String>, String> {
    let mut out = vec![];
    for a in args {
        match a {
            Value::String(s) => {
                let mut empty = false;
                out.push(fill_one(s, fields, &mut empty)?);
            }
            Value::Array(group) => {
                let mut empty = false;
                let mut got = vec![];
                for g in group {
                    let t = js::string_or_empty(Some(g));
                    // "{switch?}" is the group's condition: on, it adds no word; off, the group is left out.
                    if let Some(k) = t.strip_prefix('{').and_then(|x| x.strip_suffix("?}")) {
                        match fields.get(k) {
                            Some(Value::Bool(on)) => empty |= !on,
                            _ => return Err(format!("The recipe asks if {{{k}?}} is on, and the Lab gives no such switch.")),
                        }
                        continue;
                    }
                    got.push(fill_one(&t, fields, &mut empty)?);
                }
                if !empty {
                    out.extend(got);
                }
            }
            _ => return Err("The recipe has an argument that is neither words nor a group.".into()),
        }
    }
    Ok(out)
}

/// The program a spec runs: (program, arguments that go before the spec's own). Err says why it can't be found.
pub fn program(cfg: &Value, m: &Machine, s: &Spec) -> Result<(PathBuf, Vec<String>), String> {
    let p = &s.program;
    let tool = text(p, "tool");
    if !tool.is_empty() {
        let t = crate::lab_view::tool(cfg, m, &tool);
        if !t.found {
            return Err(format!("{tool} is not in the Lab's engine folder. It comes with an engine build that has it; check Settings, Engine."));
        }
        return Ok((t.path, vec![]));
    }
    let path = text(p, "path");
    if path.is_empty() {
        return Err(format!("The {} spec names no program yet.", s.id));
    }
    let file = if js::is_abs(&path) {
        PathBuf::from(&path)
    } else if s.source == "built-in" {
        specs_dir(cfg).join(&path)
    } else {
        Path::new(&s.source).parent().map(|d| d.join(&path)).unwrap_or_else(|| PathBuf::from(&path))
    };
    if !js::exists(&file) {
        return Err(format!("The {} recipe's program is missing: {}.", s.id, js::ps(&file)));
    }
    let with = text(p, "with");
    if with.is_empty() {
        Ok((file, vec![]))
    } else {
        Ok((PathBuf::from(with), vec![js::ps(&file)]))
    }
}

/// What a program said on one line of its output.
#[derive(Debug, PartialEq)]
pub enum Said {
    Progress(f64),
    Step(String),
    Other,
}

/// Reads one output line: `progress 0.42` (or `progress 42%`) and `step <words>`.
pub fn said(line: &str) -> Said {
    let l = line.trim();
    if let Some(r) = l.strip_prefix("progress ") {
        let r = r.trim();
        let n = match r.strip_suffix('%') {
            Some(p) => p.trim().parse::<f64>().ok().map(|x| x / 100.0),
            None => r.parse::<f64>().ok(),
        };
        if let Some(n) = n.filter(|x| x.is_finite()) {
            return Said::Progress(n.clamp(0.0, 1.0));
        }
    }
    if let Some(r) = l.strip_prefix("step ") {
        let r = r.trim();
        if !r.is_empty() {
            return Said::Step(js::slice(r, 120));
        }
    }
    Said::Other
}

/// Runs a spec's program to its end: progress and step lines go to `heard`, the rest to the log. Stop ends it.
pub fn run(exe: &Path, args: &[String], env: &[(String, String)], stop: &Signal, log: Log, heard: &dyn Fn(Said)) -> Result<(), String> {
    log(&format!("{} {}", crate::lab_run::base(exe), args.join(" ")));
    let mut c = command(exe, args, env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start {}: {}", crate::lab_run::program_name(exe), crate::runner::spawn_words(&js::ps(exe), &e)))?;
    let tail = Arc::new(Mutex::new(String::new()));
    let err = pipe_into(c.stderr.take(), tail.clone(), 3000);
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let out = c.stdout.take().map(|o| {
        std::thread::spawn(move || {
            for line in BufReader::new(o).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        })
    });
    let mut last = vec![];
    let code = loop {
        while let Ok(line) = rx.try_recv() {
            match said(&line) {
                Said::Other => {
                    log(&line);
                    last.push(line);
                    if last.len() > 2 {
                        last.remove(0);
                    }
                }
                s => heard(s),
            }
        }
        if stop.aborted() {
            crate::lab_run::stop_child(&mut c, Duration::from_secs(3));
            break None;
        }
        match c.try_wait() {
            Ok(Some(st)) => break Some(st.code()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break Some(None),
        }
    };
    for h in [out, err].into_iter().flatten() {
        let _ = h.join();
    }
    while let Ok(line) = rx.try_recv() {
        match said(&line) {
            Said::Other => {
                log(&line);
                last.push(line);
            }
            s => heard(s),
        }
    }
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    match code {
        Some(Some(0)) => Ok(()),
        Some(code) => {
            let t = crate::runner::tail(&tail.lock().unwrap_or_else(|e| e.into_inner()), 3000);
            let mut lines: Vec<String> = t.split('\n').filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
            if lines.is_empty() {
                lines = last;
            }
            let said = lines[lines.len().saturating_sub(2)..].join(" | ");
            Err(format!("{} stopped (code {}): {said}", crate::lab_run::program_name(exe), code.map(|c| c.to_string()).unwrap_or_else(|| "null".into())))
        }
        None => Err(STOPPED.into()),
    }
}

/// The report a program wrote: `{ summary: [words], table: { head, rows }, files: [paths], ... }`. A missing or
/// unreadable report is an error, since the run can't say what it made without one.
pub fn read_report(file: &Path) -> Result<Value, String> {
    let v = js::read_json_strict(file).filter(|v| v.is_object()).ok_or_else(|| format!("The program ended without writing its report ({}).", js::ps(file)))?;
    Ok(v)
}

/// The lesson set a method trains or measures on: its lessons file, or the problem. A set marked never-train (a
/// NEVER-TRAIN file in its folder, whose text is the reason) is refused when `training`.
pub fn lesson_file(cfg: &Value, set: &str, training: bool) -> Result<PathBuf, String> {
    let set = set.trim();
    if set.is_empty() {
        return Err("Choose a lesson set.".into());
    }
    if set.contains(['/', '\\']) || set.starts_with('.') {
        return Err("That lesson set's name isn't one the Lab made.".into());
    }
    let dir = lab_dir(cfg).join("lessons").join(set);
    let file = dir.join("lessons.jsonl");
    if !js::exists(&file) {
        return Err(format!("There is no lesson set named {set}."));
    }
    let never = dir.join("NEVER-TRAIN");
    if training && js::exists(&never) {
        let why = std::fs::read_to_string(&never).map(|t| t.trim().to_string()).unwrap_or_default();
        return Err(format!("The lesson set {set} is marked never train{}.", if why.is_empty() { String::new() } else { format!(": {why}") }));
    }
    Ok(file)
}

/// `truthy` of a run field, for the plans.
pub fn has(v: &Value, k: &str) -> bool {
    truthy(get(v, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: Value) -> Spec {
        Spec::parse("t", &v, "built-in").unwrap()
    }

    #[test]
    fn the_built_in_specs_read() {
        for (id, t) in BUILT_IN {
            let v: Value = serde_json::from_str(t).unwrap();
            let sp = Spec::parse(id, &v, "built-in").unwrap();
            assert!(sp.ready || !sp.waiting.is_empty(), "{id} says what it waits for");
            assert!(!sp.step_label.is_empty(), "{id} has a step label");
        }
    }

    #[test]
    fn settings_are_cleaned_into_range() {
        let sp = s(json!({ "settings": [
            { "id": "wikiShare", "kind": "share", "default": 0.25, "max": 0.5 },
            { "id": "steps", "kind": "number", "min": 10, "max": 1000, "default": 200 },
            { "id": "ref", "kind": "choice", "choices": [{ "id": "bf16", "label": "BF16" }, { "id": "q8_0", "label": "Q8_0" }] },
            { "id": "cuts", "kind": "switch", "default": true }
        ] }));
        let c = sp.clean(Some(&json!({ "wikiShare": 0.9, "steps": "5", "ref": "q4", "cuts": false })));
        assert_eq!(c["wikiShare"], json!(0.5));
        assert_eq!(c["steps"], json!(10));
        assert_eq!(c["ref"], json!("bf16"));
        assert_eq!(c["cuts"], json!(false));
        let d = sp.clean(None);
        assert_eq!(d["wikiShare"], json!(0.25));
        assert_eq!(d["steps"], json!(200));
        assert_eq!(d["cuts"], json!(true));
    }

    #[test]
    fn a_bad_spec_says_what_is_wrong() {
        assert!(Spec::parse("t", &json!([]), "x").is_err());
        assert!(Spec::parse("t", &json!({ "settings": [{ "id": "a b" }] }), "x").unwrap_err().contains("plain id"));
        assert!(Spec::parse("t", &json!({ "settings": [{ "id": "a", "kind": "slider" }] }), "x").unwrap_err().contains("slider"));
        assert!(Spec::parse("t", &json!({ "settings": [{ "id": "a", "kind": "choice" }] }), "x").is_err());
        assert!(Spec::parse("t", &json!({ "lessons": "maybe" }), "x").is_err());
    }

    #[test]
    fn arguments_are_filled_and_empty_groups_left_out() {
        let mut f = Map::new();
        f.insert("model".into(), json!("/m/a.gguf"));
        f.insert("share".into(), json!(0.25));
        f.insert("lessons".into(), json!(""));
        f.insert("cuts".into(), json!(true));
        let a = fill(&[json!("--model"), json!("{model}"), json!("--wiki={share}"), json!(["--lessons", "{lessons}"]), json!(["--cuts", "{cuts}"])], &f).unwrap();
        assert_eq!(a, ["--model", "/m/a.gguf", "--wiki=0.25", "--cuts", "true"]);
        assert!(fill(&[json!("{nope}")], &f).unwrap_err().contains("{nope}"));
        assert_eq!(fill(&[json!("a{b")], &f).unwrap(), ["a{b"]);
        // A group with {switch?} is kept only while the switch is on, without the condition word.
        let g = [json!("x"), json!(["{fast?}", "--widths", "d4b8,d2b8", "--shared-signs", "true"])];
        f.insert("fast".into(), json!(false));
        assert_eq!(fill(&g, &f).unwrap(), ["x"]);
        f.insert("fast".into(), json!(true));
        assert_eq!(fill(&g, &f).unwrap(), ["x", "--widths", "d4b8,d2b8", "--shared-signs", "true"]);
        assert!(fill(&[json!(["{model?}", "a"])], &f).unwrap_err().contains("{model?}"));
    }

    #[test]
    fn output_lines_are_read() {
        assert_eq!(said("progress 0.5"), Said::Progress(0.5));
        assert_eq!(said("  progress 42% "), Said::Progress(0.42));
        assert_eq!(said("progress 7"), Said::Progress(1.0));
        assert_eq!(said("step Tuning scales"), Said::Step("Tuning scales".into()));
        assert_eq!(said("progress soon"), Said::Other);
        assert_eq!(said("step "), Said::Other);
        assert_eq!(said("loss 0.31"), Said::Other);
    }
}
