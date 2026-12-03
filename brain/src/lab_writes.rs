// The Lab's file-only POST jobs (lab-routes.js): the Simple/Pro switch, the recheck switch, and saving or skipping
// steps of a pipeline (lab.js setLabMode and setRecheck, lab-pipelines.js savePipeline, lab-step-run.js pipelineSkip).
// Nothing here runs, rents or reads a key. Everything a Lab route throws answers 400 with its words, as labRoute's catch
// does; another device gets 403 before any of these runs.

use crate::config::Settings;
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// lab-pipelines.js PREV and MAX_STEPS.
const PREV: &str = "@prev";
const MAX_STEPS: usize = 40;

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn not_local() -> Reply {
    Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.")
}

/// POST /api/lab/mode: lab.js setLabMode, `String(b.mode || '')`, Pro only for "pro".
pub fn mode(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let pro = js::string_or_empty(get(&body(c), "mode")) == "pro";
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&json!({ "labPro": pro })) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "mode": if pro { "pro" } else { "simple" } }))
}

/// POST /api/lab/recheck: lab.js setRecheck, `b.on === true`; answers the switch and the last check (lab-recheck.js
/// readRecheck, <dataDir>/lab/recheck.json).
pub fn recheck(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let on = get(&body(c), "on") == Some(&Value::Bool(true));
    let mut s = Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&json!({ "labRecheck": on })) {
        return Reply::err(400, &e.to_string());
    }
    let cfg = &s.cfg;
    let last = js::read_json(&lab_dir(cfg).join("recheck.json")).and_then(|r| r.get("last").cloned()).filter(|v| truthy(Some(v))).unwrap_or(Value::Null);
    Reply::ok(json!({ "on": cfg.get("labRecheck") == Some(&json!(true)), "last": last }))
}

/// lab-pipelines.js slugOfName: lower case, runs of anything but a-z0-9 become one dash, no dash at either end, 48 long.
fn slug_of_name(name: &str) -> String {
    static RUNS: OnceLock<Regex> = OnceLock::new();
    let low = name.to_lowercase();
    let dashed = RUNS.get_or_init(|| Regex::new("[^a-z0-9]+").unwrap()).replace_all(&low, "-");
    js::slice(dashed.trim_matches('-'), 48)
}

/// lab-runs.js dropSecrets on a step's form: key-named fields left out, key-shaped words replaced.
fn drop_secrets(form: Map<String, Value>) -> Map<String, Value> {
    static NAME: OnceLock<Regex> = OnceLock::new();
    static SHAPE: OnceLock<Regex> = OnceLock::new();
    let name = NAME.get_or_init(|| Regex::new("(?i)(key|token|secret|pass(word|code)?|auth|cookie|credential)").unwrap());
    let shape = SHAPE.get_or_init(|| Regex::new(r"^(hf_[A-Za-z0-9]{20,}|sk-[A-Za-z0-9_-]{16,}|rpa_[A-Za-z0-9]{16,}|bobsecret\d*:.+|[A-Za-z0-9_-]{40,})$").unwrap());
    form.into_iter()
        .filter(|(k, _)| !name.is_match(k))
        .map(|(k, v)| match &v {
            Value::String(s) if shape.is_match(js::trim(s)) => (k, json!("(left out)")),
            _ => (k, v),
        })
        .collect()
}

/// lab-pipelines.js cleanPipeline: a short name, known steps only, forms of plain strings, numbers and switches.
fn clean_pipeline(p: &Value) -> (Value, Vec<String>) {
    static KEY: OnceLock<Regex> = OnceLock::new();
    let key = KEY.get_or_init(|| Regex::new("^[a-z][a-zA-Z0-9]{0,30}$").unwrap());
    let mut problems = vec![];
    let name = js::slice(js::trim(&js::string_or_empty(get(p, "name"))), 60);
    let slug = slug_of_name(&name);
    if slug.is_empty() {
        problems.push("Give the pipeline a name.".to_string());
    }
    let raw = get(p, "steps").and_then(Value::as_array).cloned().unwrap_or_default();
    if raw.is_empty() {
        problems.push("Pick at least one step.".into());
    }
    if raw.len() > MAX_STEPS {
        problems.push(format!("A pipeline holds at most {MAX_STEPS} steps."));
    }
    let table = &crate::voice::tables()["lab"]["steps"];
    let mut steps = vec![];
    for x in raw.iter().take(MAX_STEPS) {
        let id = js::string_or_empty(get(x, "id"));
        let Some(s) = table.as_array().and_then(|l| l.iter().find(|s| s["id"] == id.as_str())) else {
            let shown = if id.is_empty() { "(blank)".to_string() } else { id };
            problems.push(format!("There's no step called {}.", js::slice(&shown, 40)));
            continue;
        };
        let mut form = Map::new();
        if let Some(Value::Object(f)) = get(x, "form") {
            for (k, v) in f {
                if !key.is_match(k) {
                    continue;
                }
                match v {
                    Value::String(t) => {
                        form.insert(k.clone(), json!(js::slice(t, 200)));
                    }
                    Value::Number(_) | Value::Bool(_) => {
                        form.insert(k.clone(), v.clone());
                    }
                    _ => {}
                }
            }
        }
        steps.push(json!({ "id": s["id"], "form": drop_secrets(form) }));
    }
    if steps.first().is_some_and(|x| x["form"]["set"] == PREV) {
        problems.push("The first step has no step before it to take from.".into());
    }
    let notes = js::slice(&js::string_or_empty(get(p, "notes")), 500);
    (json!({ "name": name, "slug": slug, "steps": steps, "notes": notes }), problems)
}

/// POST /api/lab/pipeline/save: lab-pipelines.js savePipeline into <lab>/pipelines/<slug>.json, keeping when it was
/// first made.
pub fn pipeline_save(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let p = get(&bd, "pipeline").filter(|v| truthy(Some(v))).cloned().unwrap_or_else(|| json!({}));
    let (mut pipeline, problems) = clean_pipeline(&p);
    if !problems.is_empty() {
        return Reply::ok(json!({ "problems": problems }));
    }
    let slug = js::string(pipeline.get("slug"));
    let f = lab_dir(&b.cfg()).join("pipelines").join(format!("{slug}.json"));
    let now = js::iso_time(js::now_ms());
    let made = js::read_json(&f).and_then(|o| o.get("made").cloned()).filter(|v| truthy(Some(v))).unwrap_or_else(|| json!(now));
    pipeline["made"] = made;
    pipeline["changed"] = json!(now);
    if let Err(e) = crate::saving::save_json(&f, &pipeline, 2) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "problems": [], "slug": slug }))
}

/// `p.steps[i]` for a whole number i: an array's item, a text's letter (UTF-16), an object's field. None is the
/// TypeError Node throws for steps that are null or missing.
fn step_at(steps: Option<&Value>, i: f64) -> Option<bool> {
    let key = js::num_text(i);
    match steps {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(i >= 0.0 && a.get(i as usize).is_some_and(|x| truthy(Some(x)))),
        Some(Value::String(s)) => Some(i >= 0.0 && (i as usize) < js::len16(s)),
        Some(Value::Object(o)) => Some(truthy(o.get(&key))),
        Some(_) => Some(false),
    }
}

/// POST /api/lab/pipeline/skip: lab-step-run.js pipelineSkip. The file keeps the skipped steps sorted; the answer
/// lists them in the order they were added (Node's Set), unsorted.
pub fn pipeline_skip(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let slug = js::string_or_empty(get(&bd, "slug"));
    // Number(b.step): a missing step is NaN, true is 1, null is 0.
    let i = match get(&bd, "step") {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(t)) => f64::from(u8::from(*t)),
        v => js::number(v),
    };
    let skip = get(&bd, "skip") != Some(&Value::Bool(false));
    let lab = lab_dir(&b.cfg());
    let Some(mut p) = js::read_json(&lab.join("pipelines").join(format!("{}.json", slug_of_name(&slug)))).filter(|p| truthy(Some(p))) else {
        return Reply::err(400, "There's no such step in that pipeline.");
    };
    let whole = i.is_finite() && i.fract() == 0.0;
    if whole {
        match step_at(p.get("steps"), i) {
            None => {
                let what = if p.get("steps").is_some_and(Value::is_null) { "null" } else { "undefined" };
                return Reply::err(400, &format!("Cannot read properties of {what} (reading '{}')", js::num_text(i)));
            }
            Some(false) => return Reply::err(400, "There's no such step in that pipeline."),
            Some(true) => {}
        }
    } else {
        return Reply::err(400, "There's no such step in that pipeline.");
    }
    // new Set(p.skipped || []): a list's items, a text's letters.
    let mut set: Vec<Value> = match p.get("skipped").filter(|v| truthy(Some(v))) {
        None => vec![],
        Some(Value::Array(a)) => a.clone(),
        Some(Value::String(s)) => s.chars().map(|ch| json!(ch.to_string())).collect(),
        Some(_) => return Reply::err(400, "p.skipped is not iterable"),
    };
    let mut seen: Vec<Value> = vec![];
    set.retain(|x| if seen.contains(x) { false } else { seen.push(x.clone()); true });
    let me = js::num(i);
    if skip {
        if !set.iter().any(|x| x.as_f64() == Some(i) && x.is_number()) {
            set.push(me);
        }
    } else {
        set.retain(|x| !(x.is_number() && x.as_f64() == Some(i)));
    }
    let mut sorted = set.clone();
    sorted.sort_by(|a, b| js::number(Some(a)).partial_cmp(&js::number(Some(b))).unwrap_or(std::cmp::Ordering::Equal));
    let file_slug = js::string(p.get("slug"));
    if let Value::Object(o) = &mut p {
        o.insert("skipped".into(), Value::Array(sorted));
    }
    // lab-step-run.js's writeJson spaces by one (lab-pipelines.js's by two).
    let f = lab.join("pipelines").join(format!("{file_slug}.json"));
    if let Err(e) = crate::saving::save_json(&f, &p, 1) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "skipped": set }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_secrets_as_node_makes_them() {
        assert_eq!(slug_of_name("  My Run! 2 "), "my-run-2");
        assert_eq!(slug_of_name("---"), "");
        let mut f = Map::new();
        f.insert("apiKey".into(), json!("x"));
        f.insert("set".into(), json!("hf_abcdefghijklmnopqrstuvwxyz"));
        f.insert("n".into(), json!(3));
        let out = drop_secrets(f);
        assert_eq!(Value::Object(out), json!({ "set": "(left out)", "n": 3 }));
    }

    #[test]
    fn a_pipeline_is_cleaned_before_it_is_kept() {
        let (p, problems) = clean_pipeline(&json!({ "name": "", "steps": [] }));
        assert_eq!(problems, vec!["Give the pipeline a name.", "Pick at least one step."]);
        assert_eq!(p["slug"], "");
        let (_, problems) = clean_pipeline(&json!({ "name": "A", "steps": [{ "id": "nope" }, {}] }));
        assert_eq!(problems, vec!["There's no step called nope.", "There's no step called (blank)."]);
    }

    #[test]
    fn a_step_reads_as_node_indexes() {
        assert_eq!(step_at(None, 0.0), None);
        assert_eq!(step_at(Some(&json!([{}])), 0.0), Some(true));
        assert_eq!(step_at(Some(&json!([null])), 0.0), Some(false));
        assert_eq!(step_at(Some(&json!("ab")), 1.0), Some(true));
        assert_eq!(step_at(Some(&json!([{}])), -1.0), Some(false));
    }
}
