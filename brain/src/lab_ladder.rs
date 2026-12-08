// The Playground's ladder (lab-ladder-jobs.js startLadder, goLadder and startLadderAsk; lab-playground.js
// readPerplexity): a small full-size brain made into running files from Q8 down to Q2, each measured the same way
// (its size, the Lab test, and how surprised it is by plain English, from llama-perplexity), then the same question
// asked of every size.
//
// Group "lab-jobs", cut-over (POST /api/lab/ladder and /api/lab/ladder/ask). The small results go in
// <lab>/playground/<slug>/ladder.json, the running files in <Bob's models>/lab/playground/<slug>/ (Delete all takes
// them back). Every program a ladder starts is stopped when it ends, however it ends.

use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_plans::plan_ladder;
use crate::lab_quality::{bar_rows, drift, reference_label, save_reference, surprise, Drift};
use crate::lab_quiz::{run_quiz, tables, Asker, QuizOpts};
use crate::lab_run::{card_check, child_env, dir_log, fail, imatrix, new_run_id, plain_request, preflight, run_tool, start_server, Job, JobEnd, Log, Serve};
use crate::lab_view::{ladder_saw, ladder_table, run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn reply(r: Result<Value, String>) -> Reply {
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

/// readPerplexity: "Final estimate: PPL = 8.1234 +/- 0.05", or a bare "PPL = ...". None when it isn't there.
pub fn read_perplexity(text: &str) -> Option<f64> {
    let g = |src: &str, flags: &str| crate::agent::jsre::first(src, flags, text).and_then(|m| m.get(1).cloned().flatten()).map(|x| x.1);
    let n = g(r"Final estimate:\s*PPL\s*=\s*([0-9.]+)", "i").or_else(|| g(r"\bPPL\s*=\s*([0-9.]+)", ""))?;
    Some(js::str_number(&n))
}

/// POST /api/lab/ladder { from, types, unload }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    reply(start_ladder(b, get(&bd, "from"), get(&bd, "types"), get(&bd, "unload") == Some(&json!(true))))
}

fn start_ladder(b: &Brain, from: Option<&Value>, types: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_ladder(&cfg, &b.machine, from, types);
    if let Some(first) = p.problems.first() {
        return Err(first.clone());
    }
    b.lab.free_peek();
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let brain = p.brain.clone().unwrap_or(Value::Null);
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let bname = js::string(brain.get("name"));
    let mut steps = vec![json!({ "id": "measure", "label": "Measure which weights matter most", "state": "waiting" })];
    if tool(&cfg, &b.machine, "llama-perplexity").found {
        steps.push(json!({ "id": "reference", "label": "Save the full-size model's next-word odds", "state": "waiting" }));
    }
    steps.extend(p.steps.iter().map(|x| json!({ "id": x["type"], "label": format!("Make and test {}", js::string(x.get("label"))), "state": "waiting" })));
    let run = json!({ "id": id, "kind": "ladder", "name": format!("Ladder for {bname}"), "slug": p.slug, "from": brain["id"], "fromName": brain["name"], "state": "running", "at": js::num(now), "steps": steps, "progress": 0 });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "ladder".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    let name = js::string(run.get("name"));
    std::thread::Builder::new()
        .name("lab-ladder".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, &name, p, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// goLadder.
fn go(b: &Brain, id: &str, name: &str, p: crate::lab_plans::LadderPlan, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let dir = lab_dir(&cfg).join("playground").join(&p.slug);
    let log_fn = dir_log(dir.clone());
    let log: Log = &log_fn;
    let set = |i: usize, state: &str| {
        lab.tell(b, &cfg, id, |r| {
            r["steps"][i]["state"] = json!(state);
            r["step"] = r["steps"][i]["id"].clone();
            r["stepLabel"] = r["steps"][i]["label"].clone();
        });
    };
    let texts = &tables()["ladder"]["texts"];
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::create_dir_all(&p.out);
    let (tune, score) = (dir.join("tune.txt"), dir.join("score.txt"));
    let _ = std::fs::write(&tune, js::string(texts.get("tune")));
    let _ = std::fs::write(&score, js::string(texts.get("score")));
    let brain = p.brain.clone().unwrap_or(Value::Null);
    let facts = p.facts.clone().unwrap_or_default();
    let mut record = json!({
        "brain": { "name": brain["name"], "sizeGB": facts.get("sizeGB").cloned().unwrap_or(Value::Null), "quant": facts.get("fileType").cloned().unwrap_or(Value::Null) },
        "when": js::slice(&js::iso_time(js::now_ms().floor()), 10), "state": "running", "diskGB": js::num(p.disk_gb), "rungs": [], "notes": p.notes, "files": {},
    });
    let file = dir.join("ladder.json");
    // The reference odds are big (about half a GB for a 150,000-word vocabulary) and only this job reads them.
    let odds = p.out.join("reference-odds.kld");
    let _odds_gone = Gone(odds.clone());
    let keep = |r: &Value| {
        let _ = write_json(&file, r);
    };
    keep(&record);
    let gguf = js::string(brain.get("gguf"));
    let env = child_env(b);
    let res = (|| -> Result<(), String> {
        set(0, "running");
        let im = p.out.join("imatrix.gguf");
        imatrix(b, &gguf, &js::ps(&tune), &js::ps(&im), "20", stop, log)?;
        set(0, "done");
        let pt = tool(&cfg, &b.machine, "llama-perplexity");
        // The reference odds: the full-size file this ladder starts from, saved once, so every size reports KLD and
        // "same top word" beside its Surprise.
        let mut have_odds = false;
        let first = if pt.found { 2 } else { 1 };
        if pt.found {
            set(1, "running");
            match save_reference(&pt.path, Path::new(&gguf), &score, &odds, &env, stop, log) {
                Ok(base) => {
                    have_odds = base.is_some() || odds.is_file();
                    record["kldVs"] = json!(reference_label(&js::string_or_empty(facts.get("fileType"))));
                    record["basePpl"] = base.map(js::num).unwrap_or(Value::Null);
                }
                Err(e) if stop.aborted() => return Err(e),
                Err(e) => log(&format!("perplexity: {e}")),
            }
            keep(&record);
            set(1, "done");
        }
        let n = p.steps.len();
        for (i, x) in p.steps.iter().enumerate() {
            set(i + first, "running");
            let ty = js::string(x.get("type"));
            let out = p.out.join(format!("{}-{ty}.gguf", p.slug));
            let q = tool(&cfg, &b.machine, "llama-quantize").path;
            run_tool(&q, &["--imatrix".into(), js::ps(&im), gguf.clone(), js::ps(&out), ty.clone()], &env, stop, log)?;
            let mut d = Drift::default();
            if pt.found {
                let got = if have_odds { drift(&pt.path, &out, &score, &odds, &env, stop, log) } else { surprise(&pt.path, &out, &score, &env, stop, log).map(|ppl| Drift { ppl, ..Drift::default() }) };
                match got {
                    Ok(v) => d = v,
                    Err(e) if stop.aborted() => return Err(e),
                    Err(e) => log(&format!("perplexity: {e}")),
                }
                // An engine that saved the odds but can't read them back still gives a plain Surprise.
                if d.ppl.is_none() && have_odds {
                    match surprise(&pt.path, &out, &score, &env, stop, log) {
                        Ok(v) => d.ppl = v,
                        Err(e) if stop.aborted() => return Err(e),
                        Err(e) => log(&format!("perplexity: {e}")),
                    }
                }
            }
            let t = lab_test(b, &out, stop, log, &|dd| {
                lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * (i as f64 + 1.0 + dd) / (n as f64 + 1.0))));
            })?;
            let size = std::fs::metadata(&out).map(|m| js::round(m.len() as f64 / 1e9 * 10.0) / 10.0).unwrap_or(0.0);
            let tps = if truthy(t.get("tps")) { t["tps"].clone() } else { Value::Null };
            let num = |x: Option<f64>| x.map(js::num).unwrap_or(Value::Null);
            let mut rung = json!({ "type": ty, "sizeGB": js::num(size), "score": t.get("score").cloned().unwrap_or(Value::Null), "tps": tps, "ppl": num(d.ppl) });
            if have_odds {
                rung["kld"] = num(d.kld);
                rung["sameTop"] = num(d.same_top);
            }
            record["rungs"].as_array_mut().unwrap().push(rung);
            record["files"][ty.as_str()] = json!(js::ps(&out));
            keep(&record);
            set(i + first, "done");
        }
        record["state"] = json!("done");
        keep(&record);
        let mut rows = ladder_table(record["rungs"].as_array().map(Vec::as_slice).unwrap_or(&[]));
        bar_rows(&mut rows, record.get("basePpl").and_then(Value::as_f64));
        let report = json!({ "ladder": rows, "saw": ladder_saw(&rows), "id": p.slug, "kldVs": record.get("kldVs").cloned().unwrap_or(Value::Null) });
        lab.tell(b, &cfg, id, |r| {
            r["report"] = report;
            r["state"] = json!("done");
            r["step"] = json!("");
            r["stepLabel"] = json!("");
            r["progress"] = json!(100);
        });
        Ok(())
    })();
    match res {
        Ok(()) => {
            lab.end(id);
            lab.broadcast(b, json!({ "type": "lab-done", "name": name, "ok": true }));
        }
        Err(e) => {
            record["state"] = json!(if stop.aborted() { "stopped" } else { "failed" });
            keep(&record);
            fail(b, (id, name), &e, stop, "You stopped it. The sizes finished so far are kept; Delete all takes them back.", log);
        }
    }
}

/// A file deleted when the job ends, however it ends.
pub(crate) struct Gone(pub PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// lab.js defaultSteps test: the Lab test on a server of its own, with where it ran and which engine it was.
pub(crate) fn lab_test(b: &Brain, gguf: &Path, stop: &Signal, log: Log, progress: &dyn Fn(f64)) -> Result<Value, String> {
    let exe = tool(&b.cfg(), &b.machine, "llama-server").path;
    let srv = start_server(&exe, &js::ps(gguf), Serve::default(), &child_env(b), stop, log)?;
    let engine = match plain_request(srv.port, "GET", "/expert-mask", None, Duration::from_secs(3)) {
        Some((200..=299, _)) => "Brain Engine",
        _ => "llama.cpp",
    };
    let a = Asker { port: srv.port, stop, gen: None, repeat: 0 };
    let mut q = run_quiz(&a, QuizOpts { on_step: &mut |d, t| progress(d as f64 / t as f64), log: None })?;
    q["where"] = json!(srv.place);
    q["engine"] = json!(engine);
    Ok(q)
}

// ---------------------------------------------------------------- POST /api/lab/ladder/ask (startLadderAsk)

/// POST /api/lab/ladder/ask { id, question, unload }: the same question asked of every size, one after another.
pub fn ask(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    reply(start_ask(b, get(&bd, "id"), get(&bd, "question"), get(&bd, "unload") == Some(&json!(true))))
}

fn start_ask(b: &Brain, id: Option<&Value>, question: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    if !crate::lab::lab_on(&cfg) {
        return Err("The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.".into());
    }
    if b.lab.busy() {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    if cfg.get("session") == Some(&json!("light")) {
        return Err("Gaming is on, so the Lab waits. Switch the session to Normal to run it.".into());
    }
    b.lab.free_peek();
    let slug = slug_of(id);
    let q = js::slice(js::trim(&crate::agent::jsre::replace(r"\s+", "g", &js::string_or_empty(question), " ")), 500);
    let file = lab_dir(&cfg).join("playground").join(&slug).join("ladder.json");
    let rec = js::read_json_strict(&file).unwrap_or(Value::Null);
    if !truthy(get(&rec, "brain")) {
        return Err("There's no ladder by that name. Make one first.".into());
    }
    if truthy(get(&rec, "deleted")) {
        return Err("This ladder's files were deleted. Make it again to ask it questions.".into());
    }
    let have: Vec<(String, String, PathBuf)> = tables()["ladder"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let ty = js::string(x.get("type"));
            let f = js::at(&rec, &["files", &ty]).filter(|v| truthy(Some(v)))?;
            let p = PathBuf::from(js::string(Some(f)));
            js::exists(&p).then(|| (ty, js::string(x.get("label")), p))
        })
        .collect();
    if have.is_empty() {
        return Err("None of this ladder's files are here any more.".into());
    }
    if q.is_empty() {
        return Err("Type a question to ask every size.".into());
    }
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let now = js::now_ms().floor();
    let rid = new_run_id(now);
    let bname = js::string(js::at(&rec, &["brain", "name"]));
    let run = json!({
        "id": rid, "kind": "ladder-ask", "name": format!("Same question, every size: {bname}"), "from": slug, "fromName": rec["brain"]["name"], "state": "running", "at": js::num(now),
        "steps": have.iter().map(|(ty, label, _)| json!({ "id": ty, "label": format!("Ask {label}"), "state": "waiting" })).collect::<Vec<_>>(), "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: rid.clone(), kind: "ladder-ask".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let id2 = rid.clone();
    let name = js::string(run.get("name"));
    std::thread::Builder::new()
        .name("lab-ladder-ask".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), id2.clone());
            go_ask(&twin, &id2, &name, rec, file, have, q, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// The answer of one size: its own server (4,096 of room), one question at temperature 0, thinking off, streamed.
fn ask_one(b: &Brain, gguf: &Path, question: &str, stop: &Signal) -> Result<String, String> {
    let exe = tool(&b.cfg(), &b.machine, "llama-server").path;
    let srv = start_server(&exe, &js::ps(gguf), Serve { ctx: Some(4096), ..Serve::default() }, &child_env(b), stop, &|_| {})?;
    let a = Asker { port: srv.port, stop, gen: None, repeat: 0 };
    let got = a.ask(&[json!({ "role": "user", "content": question })], None, 300)?;
    // Only whole thinking is taken out here, as Node's ask step does.
    Ok(js::trim(&crate::agent::jsre::replace(r"<think>[\s\S]*?<\/think>", "g", &got.content, "")).to_string())
}

#[allow(clippy::too_many_arguments)]
fn go_ask(b: &Brain, id: &str, name: &str, mut rec: Value, file: PathBuf, have: Vec<(String, String, PathBuf)>, question: String, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let mut answers = vec![];
    let res = (|| -> Result<(), String> {
        for (i, (ty, label, gguf)) in have.iter().enumerate() {
            lab.tell(b, &cfg, id, |r| {
                r["steps"][i]["state"] = json!("running");
                r["stepLabel"] = r["steps"][i]["label"].clone();
            });
            let t0 = js::now_ms();
            let text = ask_one(b, gguf, &question, stop)?;
            if stop.aborted() {
                return Err(STOPPED.into());
            }
            answers.push(json!({ "type": ty, "label": label, "text": js::slice(&text, 4000), "seconds": js::num(js::round((js::now_ms() - t0) / 100.0) / 10.0) }));
            lab.tell(b, &cfg, id, |r| {
                r["steps"][i]["state"] = json!("done");
                r["progress"] = js::num(js::round(100.0 * (i + 1) as f64 / have.len() as f64));
            });
        }
        let asked = json!({ "question": question, "answers": answers, "when": js::slice(&js::iso_time(js::now_ms().floor()), 10) });
        rec["asked"] = asked.clone();
        write_json(&file, &rec).map_err(|e| e.to_string())?;
        lab.update(&cfg, id, |r| {
            r["report"] = json!({ "asked": asked });
            r["state"] = json!("done");
            r["stepLabel"] = json!("");
        });
        Ok(())
    })();
    if let Err(e) = res {
        lab.update(&cfg, id, |r| {
            r["state"] = json!(if stop.aborted() { "stopped" } else { "failed" });
            r["error"] = json!(if stop.aborted() { "You stopped it.".to_string() } else { e });
        });
    }
    // Node's finally: the job is let go of, then the run is told, and the page hears whether it was done.
    lab.end(id);
    let r = lab.tell(b, &cfg, id, |_| {});
    lab.broadcast(b, json!({ "type": "lab-done", "name": name, "ok": r["state"] == json!("done") }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perplexity_is_read_as_node() {
        assert_eq!(read_perplexity("[1]8.1,\nFinal estimate: PPL = 8.1234 +/- 0.05"), Some(8.1234));
        assert_eq!(read_perplexity("ppl: PPL = 12.5"), Some(12.5));
        assert_eq!(read_perplexity("nothing"), None);
    }
}
