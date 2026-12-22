// Run lineage and the lesson ledger (Lightsmith; the Models project's Lab gap list, Bob repo
// app/model-lab/tutorials/gaps.md items 10 and 18). Reads files only; group "lab".
//
// GET /api/lab/lineage answers two things:
// - `runs`: for each step run in <lab>/runs (the same records as GET /api/lab/runs), what made it: the parent model,
//   the lesson sets with the hash each had when the run started (and whether the set has changed since), the method
//   (the step, its protocol stage, and whether it trains or heals), the cost, and the runs that made its inputs
//   (from <lab>/index.json, followed back a few generations).
// - `sets`: the lesson ledger. Each lesson set's hash now, its deterministic training/heal split, the lesson filter's
//   passed, failed and not-yet-scored counts once the filter has scored it (<set>/filter.json, written by
//   lab_filter.rs), its never-train mark (the NEVER-TRAIN
//   file the Lab already writes), and how many runs used it to train, to heal, or otherwise.
//
// - `models`: each model the runs started from, with its provenance before it reached the Lab (lab_provenance.rs):
//   what its own file says, the model safety check, and the saved Hugging Face look-up, if one was made.
//
// No file paths leave this route: models and sets are named by file or folder name only.

use crate::js::{self, truthy};
use crate::lab::{lab_dir, lesson_sets, list_runs};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Input kinds that name the model a run started from.
const PARENT_KINDS: &[&str] = &["brain", "model", "gguf", "base", "parent"];
/// Settings that name the model a run started from, when no input does.
const PARENT_SETTINGS: &[&str] = &["brain", "model", "base", "from"];
/// How many generations "Made from" follows back through <lab>/index.json.
const CHAIN_DEPTH: usize = 6;

/// The rule the ledger splits lessons by, in words. Kept here so the page shows the rule the numbers came from.
pub const SPLIT_RULE: &str = "Each lesson goes to training or to healing by the SHA-256 of its line: the first 8 bytes as a number, remainder 0 when divided by 3 is training (about a third), else healing (about two-thirds). The same lesson always lands on the same side.";

fn steps_table() -> &'static Value {
    &crate::voice::tables()["lab"]["steps"]
}

fn step_of(id: &str) -> Option<&'static Value> {
    steps_table().as_array()?.iter().find(|s| s.get("id").and_then(Value::as_str) == Some(id))
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Whether a protocol stage teaches the model ("training"), heals it ("healing"), or neither.
pub fn role_of_stage(stage: &str) -> &'static str {
    match stage {
        "train" | "finish" | "targets" => "training",
        "heal" => "healing",
        _ => "",
    }
}

/// The last part of a path written with / or \ (a record made on Windows read here, or the other way round).
pub fn file_name(p: &str) -> String {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// Which side of the split one lesson line lands on: true for training.
pub fn is_training(line: &str) -> bool {
    let d = crate::hash::sha256(line.trim().as_bytes());
    let n = u64::from_be_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]);
    n % 3 == 0
}

/// (training, healing) counts of a lessons.jsonl's non-empty lines.
pub fn split_counts(text: &str) -> (usize, usize) {
    let mut t = 0;
    let mut h = 0;
    for l in text.split('\n').filter(|l| !l.trim().is_empty()) {
        if is_training(l) {
            t += 1;
        } else {
            h += 1;
        }
    }
    (t, h)
}

/// <lab>/index.json's items: every output a step made, with the run that made it and that run's inputs as parents.
fn index_items(lab: &Path) -> Vec<Value> {
    js::read_json(&lab.join("index.json")).and_then(|i| i.get("items").and_then(Value::as_array).cloned()).unwrap_or_default()
}

/// The runs that made `id`, newest generation first: each with the kind it made, the step and the run.
fn made_from(items: &[Value], id: &str) -> Vec<Value> {
    let mut out = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let mut wave = vec![id.to_string()];
    for _ in 0..CHAIN_DEPTH {
        let mut next = vec![];
        for want in wave {
            if !seen.insert(want.clone()) {
                continue;
            }
            // The newest record of this content wins (index.json keeps one per id and path; the last is the newest).
            let Some(it) = items.iter().rev().find(|x| s(x, "id") == want) else { continue };
            let step = s(it, "step");
            out.push(json!({
                "id": want, "kind": it["kind"], "step": step,
                "stepName": step_of(step).map(|x| x["name"].clone()).unwrap_or(json!(step)),
                "run": it["run"], "name": file_name(s(it, "path")),
            }));
            next.extend(it.get("parents").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        }
        if next.is_empty() {
            break;
        }
        wave = next;
    }
    out
}

/// A lesson set as the ledger and the lineage both need it: its name, hash now and never-train mark, by folder name.
struct SetNow {
    name: Value,
    hash: Option<String>,
    never: bool,
}

fn sets_now(cfg: &Value) -> (Vec<Value>, BTreeMap<String, SetNow>) {
    let sets = lesson_sets(cfg);
    let mut by = BTreeMap::new();
    for set in &sets {
        let folder = PathBuf::from(s(set, "file")).parent().map(Path::to_path_buf).unwrap_or_default();
        by.insert(
            s(set, "id").to_string(),
            SetNow { name: set["name"].clone(), hash: crate::lab_steps::content_id(&folder).ok(), never: folder.join("NEVER-TRAIN").exists() },
        );
    }
    (sets, by)
}

/// The path of the model a run started from, as its record wrote it: the first parent-kind input, else a setting.
pub fn parent_path(r: &Value) -> Option<String> {
    let inputs = r.get("inputs").and_then(Value::as_array);
    inputs
        .into_iter()
        .flatten()
        .find(|i| PARENT_KINDS.contains(&s(i, "kind")) && !s(i, "path").is_empty())
        .map(|i| s(i, "path").to_string())
        .or_else(|| {
            let settings = r.get("settings")?;
            PARENT_SETTINGS.iter().find_map(|k| settings.get(*k).and_then(Value::as_str).filter(|v| !v.is_empty())).map(str::to_string)
        })
}

/// One run's lineage.
fn run_lineage(r: &Value, sets: &BTreeMap<String, SetNow>, items: &[Value]) -> Value {
    let inputs = r.get("inputs").and_then(Value::as_array).cloned().unwrap_or_default();
    let settings = r.get("settings").cloned().unwrap_or(json!({}));
    let parent = inputs
        .iter()
        .find(|i| PARENT_KINDS.contains(&s(i, "kind")))
        .map(|i| json!({ "name": file_name(s(i, "path")), "id": i.get("id").cloned().unwrap_or(Value::Null) }))
        .or_else(|| PARENT_SETTINGS.iter().find_map(|k| settings.get(*k).and_then(Value::as_str).filter(|v| !v.is_empty())).map(|v| json!({ "name": file_name(v), "id": null })))
        .unwrap_or(Value::Null);
    let lessons: Vec<Value> = inputs
        .iter()
        .filter(|i| s(i, "kind") == "lessons")
        .map(|i| {
            let folder = file_name(s(i, "path"));
            let id = s(i, "id");
            let now = sets.get(&folder);
            json!({
                "set": folder,
                "name": now.map(|n| n.name.clone()).unwrap_or(json!(folder)),
                "id": i.get("id").cloned().unwrap_or(Value::Null),
                "changed": now.and_then(|n| n.hash.as_deref()).is_some_and(|h| !id.is_empty() && h != id),
                "gone": now.is_none(),
                "neverTrain": now.is_some_and(|n| n.never),
            })
        })
        .collect();
    let step = s(r, "step");
    let st = step_of(step);
    let stage = st.map(|x| s(x, "stage")).unwrap_or("");
    let how = ["method", "kind", "how"].iter().find_map(|k| settings.get(*k).and_then(Value::as_str).filter(|v| !v.is_empty())).unwrap_or("");
    let cost = &r["cost"];
    let cost = if cost.get("usd").is_some_and(Value::is_number) {
        json!({ "usd": cost["usd"], "card": cost.get("card").cloned().unwrap_or(Value::Null), "hours": cost.get("hours").cloned().unwrap_or(Value::Null) })
    } else if st.is_some_and(|x| s(x, "where") == "here") {
        json!({ "free": true })
    } else {
        Value::Null
    };
    let made_from: Vec<Value> = inputs.iter().filter_map(|i| i.get("id").and_then(Value::as_str)).flat_map(|id| made_from(items, id)).collect();
    json!({
        "parent": parent,
        "lessons": lessons,
        "method": { "step": step, "name": r.get("name").cloned().unwrap_or(json!(step)), "stage": stage, "role": role_of_stage(stage), "how": how, "pipeline": r.get("pipeline").cloned().unwrap_or(json!("")) },
        "cost": cost,
        "madeFrom": made_from,
    })
}

/// The lesson ledger: one row per lesson set.
fn ledger(sets: &[Value], now: &BTreeMap<String, SetNow>, runs: &[Value]) -> Vec<Value> {
    sets.iter()
        .map(|set| {
            let id = s(set, "id");
            let file = PathBuf::from(s(set, "file"));
            let (training, healing) = split_counts(&String::from_utf8_lossy(&std::fs::read(&file).unwrap_or_default()));
            let filter = file.parent().and_then(|d| js::read_json(&d.join("filter.json"))).filter(|f| truthy(Some(f)));
            let count = |k: &str| filter.as_ref().and_then(|f| f.get(k)).filter(|v| v.is_number()).cloned().unwrap_or(Value::Null);
            let mut used = Map::new();
            for role in ["training", "healing", "other"] {
                used.insert(role.into(), json!(0));
            }
            for r in runs {
                let uses = r.get("inputs").and_then(Value::as_array).into_iter().flatten().any(|i| s(i, "kind") == "lessons" && file_name(s(i, "path")) == id);
                if uses {
                    let role = step_of(s(r, "step")).map(|x| role_of_stage(s(x, "stage"))).filter(|x| !x.is_empty()).unwrap_or("other");
                    let n = used[role].as_u64().unwrap_or(0) + 1;
                    used.insert(role.into(), json!(n));
                }
            }
            let n = now.get(id);
            json!({
                "id": id, "name": set["name"], "count": set["count"],
                "hash": n.and_then(|n| n.hash.clone()),
                "split": { "training": training, "healing": healing },
                "scored": filter.is_some(), "passed": count("passed"), "failed": count("failed"), "unscored": count("unscored"),
                "neverTrain": n.is_some_and(|n| n.never),
                "runs": Value::Object(used),
            })
        })
        .collect()
}

/// Everything GET /api/lab/lineage answers, from the Lab's files.
pub fn lineage(cfg: &Value) -> Value {
    let lab = lab_dir(cfg);
    let runs = list_runs(cfg);
    let items = index_items(&lab);
    let (sets, now) = sets_now(cfg);
    let mut by_run = Map::new();
    for r in &runs {
        let id = s(r, "id");
        if !id.is_empty() {
            by_run.insert(id.into(), run_lineage(r, &now, &items));
        }
    }
    // Where each model the runs started from came from before it reached the Lab (lab_provenance.rs).
    let models = crate::lab_provenance::models(cfg, &runs);
    json!({ "runs": by_run, "sets": ledger(&sets, &now, &runs), "splitRule": SPLIT_RULE, "models": models })
}

/// GET /api/lab/lineage.
pub fn get_lineage(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(lineage(&b.cfg()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_from_either_slash() {
        assert_eq!(file_name("C:\\lab\\lessons\\coding\\"), "coding");
        assert_eq!(file_name("/home/x/lab/q4.gguf"), "q4.gguf");
        assert_eq!(file_name(""), "");
    }

    #[test]
    fn the_split_is_stable_and_near_a_third() {
        let lines: Vec<String> = (0..3000).map(|i| format!("{{\"q\":\"lesson {i}\"}}")).collect();
        let text = lines.join("\n");
        let (t, h) = split_counts(&text);
        assert_eq!(t + h, 3000);
        assert!((900..1100).contains(&t), "training {t}");
        assert_eq!(split_counts(&text), (t, h), "the same lessons split the same way");
        assert_eq!(is_training("  a  "), is_training("a"), "outer spaces don't move a lesson");
    }

    #[test]
    fn roles_by_stage() {
        assert_eq!(role_of_stage("train"), "training");
        assert_eq!(role_of_stage("heal"), "healing");
        assert_eq!(role_of_stage("cut"), "");
    }
}
