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

// ---------------------------------------------------------------- pipelines (lab-pipelines.js, lab-step-run.js)

/// lab-steps.js stepById.
pub(crate) fn step_by_id(id: Option<&Value>) -> Option<&'static Value> {
    let id = id.and_then(Value::as_str)?;
    t()["steps"].as_array()?.iter().find(|s| s["id"] == id)
}

/// lab-pipelines.js runsOn: a heavy step that can run either way goes on a rented card.
fn runs_on(s: &Value) -> &'static str {
    if s["where"] == "rented" || (s["where"] == "both" && truthy(s.get("heavy"))) {
        "rented"
    } else {
        "here"
    }
}

/// lab-pipelines.js listPipelines: <lab>/pipelines/*.json with a list of steps, last changed first.
fn list_pipelines(lab: &Path) -> Vec<Value> {
    let dir = lab.join("pipelines");
    let mut names: Vec<String> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json")).collect()).unwrap_or_default();
    names.sort();
    let mut list: Vec<Value> = names.iter().filter_map(|n| js::read_json(&dir.join(n))).filter(|p| truthy(Some(p)) && p.get("steps").is_some_and(Value::is_array)).collect();
    // String(b.changed).localeCompare(String(a.changed)): by code point here, the same for the ISO times Bob writes.
    list.sort_by_key(|p| std::cmp::Reverse(js::string(p.get("changed"))));
    list
}

/// `(p.skipped || []).includes(i)`: a list holds the number, a text holds its digits.
fn skipped_has(p: &Value, i: usize) -> bool {
    match p.get("skipped").filter(|v| truthy(Some(v))) {
        Some(Value::Array(a)) => a.iter().any(|x| x.as_f64() == Some(i as f64)),
        Some(Value::String(s)) => s.contains(&i.to_string()),
        _ => false,
    }
}

/// lab-pipelines.js pipelineProgress: each step's latest run in this pipeline; next is the first step not done. Err is
/// the TypeError Node stops on for a step that is null.
pub(crate) fn pipeline_progress(p: &Value, runs: &[Value]) -> Result<Value, String> {
    let slug = p.get("slug");
    let mine: Vec<&Value> = runs.iter().filter(|r| r.get("pipeline") == slug && js::is_integer(r.get("pipelineStep"))).collect();
    let mut steps = vec![];
    for (i, x) in p["steps"].as_array().into_iter().flatten().enumerate() {
        if x.is_null() {
            return Err("Cannot read properties of null (reading 'id')".into());
        }
        let id = x.get("id");
        let mut picks: Vec<&&Value> = mine.iter().filter(|m| m["pipelineStep"].as_f64() == Some(i as f64) && m.get("step") == id).collect();
        picks.sort_by_key(|m| std::cmp::Reverse(js::string(m.get("started"))));
        let r = picks.first().map(|r| **r);
        let s = step_by_id(id);
        let skipped = skipped_has(p, i) && r.and_then(|r| r.get("state")).and_then(Value::as_str) != Some("done");
        let mut o = Map::new();
        o.insert("i".into(), json!(i));
        if let Some(id) = id {
            o.insert("id".into(), id.clone());
        }
        let name = s.and_then(|s| s.get("name")).filter(|n| truthy(Some(n))).or(id);
        if let Some(n) = name {
            o.insert("name".into(), n.clone());
        }
        o.insert("on".into(), json!(s.map(runs_on).unwrap_or("here")));
        let state = if skipped {
            Some(json!("skipped"))
        } else if let Some(r) = r {
            r.get("state").cloned()
        } else {
            Some(json!("waiting"))
        };
        if let Some(st) = state {
            o.insert("state".into(), st);
        }
        o.insert("run".into(), r.and_then(|r| r.get("id")).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("")));
        o.insert("outputs".into(), r.and_then(|r| r.get("outputs")).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([])));
        o.insert("scores".into(), r.and_then(|r| r.get("scores")).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({})));
        let cost = r.and_then(|r| r.get("cost")).filter(|c| !c.is_null()).and_then(|c| c.get("usd")).filter(|u| !u.is_null()).cloned().unwrap_or(Value::Null);
        o.insert("cost".into(), cost);
        steps.push(Value::Object(o));
    }
    let st = |x: &Value| x.get("state").and_then(Value::as_str).map(str::to_string);
    let next = steps.iter().position(|x| !matches!(st(x).as_deref(), Some("done") | Some("skipped")));
    let running = steps.iter().any(|x| matches!(st(x).as_deref(), Some("running") | Some("smoke")));
    let total: f64 = steps.iter().map(|x| js::number(x.get("cost"))).map(|n| if n.is_nan() { 0.0 } else { n }).sum();
    let cost = js::round(total * 100.0) / 100.0;
    let state = if next.is_none() {
        "done"
    } else if running {
        "running"
    } else if steps.iter().any(|x| !matches!(st(x).as_deref(), Some("waiting") | Some("skipped"))) {
        "stopped part way"
    } else {
        "not started"
    };
    Ok(json!({ "steps": steps, "next": next.map(|n| n as i64).unwrap_or(-1), "running": running, "done": next.is_none(), "cost": js::num(cost), "state": state }))
}

/// lab-pipelines.js pipelineScores: a line per score, a point per step that has it.
fn pipeline_scores(progress: &Value) -> Value {
    let steps = progress["steps"].as_array().cloned().unwrap_or_default();
    let mut keys: Vec<String> = vec![];
    for x in &steps {
        for k in x["scores"].as_object().into_iter().flat_map(|o| o.keys()) {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
    }
    keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let lines: Vec<Value> = keys
        .iter()
        .map(|k| {
            let points: Vec<Value> = steps.iter().filter(|x| x["scores"].get(k).is_some_and(Value::is_number)).map(|x| {
                    let mut pt = Map::new();
                    pt.insert("i".into(), x["i"].clone());
                    if let Some(n) = x.get("name") {
                        pt.insert("name".into(), n.clone());
                    }
                    pt.insert("v".into(), x["scores"][k].clone());
                    Value::Object(pt)
                }).collect();
            json!({ "score": k, "points": points })
        })
        .filter(|l| !l["points"].as_array().is_some_and(Vec::is_empty))
        .collect();
    Value::Array(lines)
}

/// lab-pipelines.js packBlocks: rented steps in a row become one block (one rental).
pub(crate) fn pack_blocks(steps: &[Value]) -> Vec<(&'static str, Vec<usize>)> {
    let mut blocks: Vec<(&'static str, Vec<usize>)> = vec![];
    for (i, x) in steps.iter().enumerate() {
        let Some(s) = step_by_id(x.get("id")) else { continue };
        let on = runs_on(s);
        match blocks.last_mut() {
            Some(last) if on == "rented" && last.0 == "rented" => last.1.push(i),
            _ => blocks.push((on, vec![i])),
        }
    }
    blocks
}

/// lab-pipelines.js blockDraft: a rented block as a Forge plan draft, caps at 0.
pub(crate) fn block_draft(p: &Value, steps: &[usize]) -> Value {
    let ids: Vec<Value> = steps.iter().map(|i| p["steps"][i]["id"].clone()).collect();
    let mut keys: Vec<Value> = vec![];
    for id in &ids {
        if let Some(plan) = step_by_id(Some(id)).and_then(|s| s.get("plan")).filter(|v| truthy(Some(v))) {
            if !keys.contains(plan) {
                keys.push(plan.clone());
            }
        }
    }
    json!({
        "run": format!("{}-{}", js::string(p.get("slug")), steps[0] + 1),
        "steps": ids, "plan_keys": keys, "hours_max": 0, "dollars_max": 0,
        "note": "Caps start at 0. Nothing rents until you type them and press Start in the Forge."
    })
}

/// lab-step-run.js pipelinesView: the saved pipelines with their progress, score chart and blocks, and the whole
/// protocol as a ready-made start. Err is Node's error words (answered 400 by the Lab's route).
pub fn pipelines_view(cfg: &Value, m: &Machine) -> Result<Value, String> {
    let lab = lab_dir(cfg);
    let runs = crate::lab::list_runs_upto(cfg, 2000);
    let mut out = vec![];
    for p in list_pipelines(&lab) {
        let progress = pipeline_progress(&p, &runs)?;
        let steps = p["steps"].as_array().cloned().unwrap_or_default();
        let blocks: Vec<Value> = pack_blocks(&steps).into_iter().map(|(on, st)| json!({ "on": on, "steps": st, "draft": if on == "rented" { block_draft(&p, &st) } else { Value::Null } })).collect();
        let mut o = p.as_object().cloned().unwrap_or_default();
        o.insert("chart".into(), pipeline_scores(&progress));
        o.insert("progress".into(), progress);
        o.insert("blocks".into(), Value::Array(blocks));
        // The spread keeps the saved fields' order; progress, chart and blocks come after them.
        let mut ordered = Map::new();
        for (k, v) in p.as_object().into_iter().flatten() {
            if !["progress", "chart", "blocks"].contains(&k.as_str()) {
                ordered.insert(k.clone(), v.clone());
            }
        }
        for k in ["progress", "chart", "blocks"] {
            ordered.insert(k.into(), o.remove(k).unwrap_or(Value::Null));
        }
        out.push(Value::Object(ordered));
    }
    let view = steps_view(cfg, m);
    let whole: Vec<Value> = view["steps"].as_array().into_iter().flatten().filter(|s| s["ready"] != false && !truthy(s.get("planned"))).map(|s| json!({ "id": s["id"], "form": {} })).collect();
    Ok(json!({ "pipelines": out, "protocol": { "name": "The whole protocol", "steps": whole } }))
}

/// GET /api/lab/pipelines. Another device gets each step's outputs without their file paths.
pub fn get_pipelines(b: &Brain, c: &Call) -> Reply {
    let mut v = match pipelines_view(&b.cfg(), &b.machine) {
        Ok(v) => v,
        Err(e) => return Reply::err(400, &e),
    };
    if !c.local {
        for p in v["pipelines"].as_array_mut().into_iter().flatten() {
            for s in p["progress"]["steps"].as_array_mut().into_iter().flatten() {
                for o in s["outputs"].as_array_mut().into_iter().flatten() {
                    if let Some(o) = o.as_object_mut() {
                        o.shift_remove("path");
                    }
                }
            }
        }
    }
    Reply::ok(v)
}

// ---------------------------------------------------------------- the Playground's Diffusion page (lab-diffusion.js)

/// llama-tools.js findTool: the first folder holding one of the tool's names (the built-in engine's folder, then
/// Brain Engine's), as { found, path }.
pub fn find_tool(cfg: &Value, m: &Machine, id: &str) -> (bool, PathBuf) {
    let tool = &crate::voice::tables()["labTools"][id];
    let exe = |n: &str| if m.platform == "win32" { format!("{n}.exe") } else { n.to_string() };
    let agent = Some(js::string_or_empty(get(cfg, "agentDir"))).filter(|a| !a.is_empty()).unwrap_or_else(|| ".".into());
    let server = js::at(cfg, &["llamacpp", "exe"]).filter(|v| truthy(Some(v))).map(|v| PathBuf::from(js::string(Some(v)))).unwrap_or_else(|| Path::new(&agent).join("llama.cpp").join(exe("llama-server")));
    let mut dirs = vec![server.parent().map(Path::to_path_buf).unwrap_or_default()];
    let be = Path::new(&agent).join("brain-engine");
    if !dirs.contains(&be) {
        dirs.push(be);
    }
    let names: Vec<String> = tool["names"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    for d in &dirs {
        for n in &names {
            let p = d.join(exe(n));
            if js::exists(&p) {
                return (true, p);
            }
        }
    }
    (false, dirs[0].join(exe(names.first().map(String::as_str).unwrap_or(""))))
}

/// GET /api/lab/diffusion: the runner found or not, the brains that write a whole block at once, the step and length
/// picks. now (what is writing, or the last one written) is Node's memory: Rust gives nothing written yet.
pub fn get_diffusion(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    if !crate::lab::lab_on(&cfg) {
        return Reply::err(403, "The Computer Science Lab is off.");
    }
    let d = &crate::voice::tables()["diffusion"];
    let archs: Vec<&str> = d["archs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let (found, _) = find_tool(&cfg, &b.machine, "diffusion");
    let mut brains = vec![];
    for x in crate::lab::lab_brains(&cfg, &b.machine) {
        let g = PathBuf::from(js::string_or_empty(get(&x, "gguf")));
        let Some(info) = crate::engine::gguf::info(&g) else { continue };
        if !archs.contains(&info.arch.to_lowercase().as_str()) {
            continue;
        }
        let size = std::fs::metadata(&g).map(|m| js::num(js::round(m.len() as f64 / 1e8) / 10.0)).unwrap_or(Value::Null);
        brains.push(json!({ "id": x["id"], "name": x["name"], "arch": info.arch, "sizeGB": size }));
    }
    let why = if found { String::new() } else { js::string_or_empty(crate::voice::tables()["labTools"]["diffusion"].get("missing")) };
    Reply::ok(json!({ "tool": found, "toolWhy": why, "brains": brains, "steps": d["steps"], "lengths": d["lengths"], "now": null }))
}
