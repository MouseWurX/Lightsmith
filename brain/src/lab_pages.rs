// The Lab's step pages that read only files: GET /api/lab/steps (lab-steps.js stepsView, lab-step-run.js) and GET
// /api/lab/protocol (lab-protocol.js protocolView). Both look for the Forge, the model-lab folder with forge/forge.mjs:
// config.json's forgeDir, else Bob's home, else beside Bob's own code (`Machine::app_dir`). The fixed lists come from
// Bob's source through brain/tools/rest-tables.mjs.

use crate::config::Machine;
use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lesson_sets};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn t() -> &'static Value {
    &crate::voice::tables()["lab"]
}

/// lab-forge.js forgeCandidates: where the Forge may be, in order.
pub fn forge_candidates(cfg: &Value, m: &Machine) -> Vec<String> {
    let set = js::trim(&js::string_or_empty(get(cfg, "forgeDir"))).to_string();
    if !set.is_empty() {
        return vec![set];
    }
    let home = Some(js::string_or_empty(get(cfg, "agentDir"))).filter(|h| !h.is_empty()).unwrap_or(".".into());
    let mut out: Vec<String> = vec![];
    for p in [Path::new(&home).join("model-lab"), Path::new(&home).join("bob-model-lab"), m.app_dir.join("model-lab")] {
        let p = js::ps(&p);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// lab-forge.js forgeDir: the first candidate holding forge/forge.mjs, or ''.
pub fn forge_dir(cfg: &Value, m: &Machine) -> String {
    forge_candidates(cfg, m).into_iter().find(|d| js::exists(&Path::new(d).join("forge").join("forge.mjs"))).unwrap_or_default()
}

/// lab-measure.js readJson: JSON.parse of the file, or None.
fn read_json(p: &Path) -> Option<Value> {
    js::read_json_strict(p)
}

/// A text file with Windows line ends made plain.
fn read_text(p: &Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).replace("\r\n", "\n"))
}

/// GET /api/lab/steps.
pub fn steps_view(cfg: &Value, m: &Machine) -> Value {
    let dir = forge_dir(cfg, m);
    let forms = &t()["stepForms"];
    let steps: Vec<Value> = t()["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let script = s.get("script").and_then(Value::as_str).unwrap_or("");
            let planned = truthy(s.get("planned"));
            let ready = if planned {
                false
            } else if !script.is_empty() {
                !dir.is_empty() && js::exists(&Path::new(&dir).join(script))
            } else {
                true
            };
            let why = if ready {
                String::new()
            } else if planned {
                "Planned, not built yet.".into()
            } else if !dir.is_empty() {
                format!("{script} isn't in this copy's model-lab folder yet.")
            } else {
                "Bob can't find the model-lab folder.".into()
            };
            // smokeReady: a step that runs elsewhere needs a smoke test that isn't a to-do.
            let smoke = s.get("smoke").filter(|x| truthy(Some(x)));
            let smoke_ready = !(s["where"] != "here" && smoke.is_none_or(|x| x["how"] == "todo"));
            let mut o = s.as_object().unwrap().clone();
            o.insert("ready".into(), json!(ready));
            o.insert("why".into(), json!(why));
            o.insert("smokeReady".into(), json!(smoke_ready));
            o.insert("form".into(), forms.get(s["id"].as_str().unwrap_or("")).map(|n| json!({ "needs": n })).unwrap_or(Value::Null));
            Value::Object(o)
        })
        .collect();
    let sets: Vec<Value> = lesson_sets(cfg).iter().map(|x| json!({ "id": x["id"], "name": x["name"], "count": x["count"] })).collect();
    let job = read_json(&lab_dir(cfg).join("protocol").join("step-job.json")).filter(|j| truthy(Some(j))).map(|j| {
        let mut o = Map::new();
        for k in ["step", "name", "state"] {
            if let Some(v) = j.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
        o.insert("message".into(), js::or(j.get("message"), &json!("")).clone());
        Value::Object(o)
    });
    json!({ "stages": t()["stages"], "steps": steps, "sets": sets, "job": job })
}

pub fn get_steps(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(steps_view(&b.cfg(), &b.machine))
}

/// The pairs folders with pairs or marked answers in them (lab-protocol.js protocolPairs).
fn protocol_pairs(root: &Path) -> Vec<Value> {
    let mut ds: Vec<String> = std::fs::read_dir(root).map(|r| r.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    ds.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    ds.into_iter()
        .filter_map(|id| {
            let i = read_json(&root.join(&id).join("pref-info.json")).unwrap_or(json!({}));
            let n = |k: &str| {
                let x = js::number(get(&i, k));
                if x.is_nan() {
                    0.0
                } else {
                    x
                }
            };
            let (pairs, marked) = (n("pairs"), n("marked"));
            (pairs != 0.0 || marked != 0.0).then(|| json!({ "id": id, "pairs": js::num(pairs), "marked": js::num(marked), "kind": js::or(get(&i, "kind"), &json!("bob")) }))
        })
        .collect()
}

/// GET /api/lab/protocol (from this computer; a remote call gets no folders and no log lines).
pub fn protocol_view(cfg: &Value, m: &Machine, local: bool) -> Value {
    let dir = forge_dir(cfg, m);
    let root = lab_dir(cfg).join("protocol");
    let job = read_json(&root.join("job.json")).filter(|j| truthy(Some(j)));
    let tail: Vec<String> = match job.as_ref().and_then(|j| j.get("log")).filter(|l| truthy(Some(l))) {
        Some(l) => read_text(Path::new(&js::string(Some(l)))).map(|t| t.split('\n').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>()).map(|v| v[v.len().saturating_sub(12)..].to_vec()).unwrap_or_default(),
        None => vec![],
    };
    let sweeps_dir = root.join("sweeps");
    let sweeps: Vec<Value> = match std::fs::read_dir(&sweeps_dir) {
        Ok(rd) => {
            let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.starts_with("expert-sweep-") && f.ends_with(".md")).collect();
            names.sort_by(|a, b| b.encode_utf16().cmp(a.encode_utf16()));
            // One read failing loses the whole list (a single try around it).
            let mut out = vec![];
            let mut ok = true;
            for f in names.into_iter().take(5) {
                match read_text(&sweeps_dir.join(&f)) {
                    Some(text) => out.push(json!({ "name": f, "text": js::slice(&text, 6000) })),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                out
            } else {
                vec![]
            }
        }
        Err(_) => vec![],
    };
    let tools: Map<String, Value> = t()["protocolTools"].as_object().unwrap().iter().map(|(k, f)| (k.clone(), json!(!dir.is_empty() && js::exists(&Path::new(&dir).join(f.as_str().unwrap()))))).collect();
    let sets: Vec<Value> = lesson_sets(cfg)
        .iter()
        .map(|x| {
            let changes_file = Path::new(x["file"].as_str().unwrap_or("")).parent().map(|p| p.join("CHANGES.md")).unwrap_or_else(|| PathBuf::from("CHANGES.md"));
            json!({ "id": x["id"], "name": x["name"], "count": x["count"], "cleaned": js::exists(&changes_file), "changes": read_text(&changes_file).map(|t| js::slice(&t, 4000)).unwrap_or_default() })
        })
        .collect();
    let looked: Vec<String> = if dir.is_empty() { forge_candidates(cfg, m) } else { vec![] };
    let job_view = job.map(|j| {
        let mut o = Map::new();
        for k in ["tool", "state", "at"] {
            if let Some(v) = j.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
        o.insert("message".into(), js::or(j.get("message"), &json!("")).clone());
        o.insert("tail".into(), if local { json!(tail) } else { json!([]) });
        Value::Object(o)
    });
    json!({
        "found": !dir.is_empty(),
        "looked": if local { json!(looked) } else { json!([]) },
        "tools": tools,
        "steps": t()["protocolSteps"],
        "sets": sets,
        "pairs": protocol_pairs(&root.join("pairs")),
        "sweeps": sweeps,
        "job": job_view,
    })
}

pub fn get_protocol(b: &Brain, c: &Call) -> Reply {
    Reply::ok(protocol_view(&b.cfg(), &b.machine, c.local))
}
