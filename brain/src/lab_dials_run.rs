// The Quality dials' jobs (lab_dials.rs has the dials themselves). Each is one Lab job on the Lab's run list, with
// Stop, progress and its log in <lab>/dials/<slug>/lab.log:
//
// - POST /api/lab/dials/ladder { model, rungs, heal, lessons }: makes the rungs not made yet (stock types with
//   llama-quantize --pure and the model's importance matrix, made once; WickBook and trellis widths through their
//   Models recipes), and heals the coded rungs when asked (the heal recipe). Run kind "dials-ladder".
// - POST /api/lab/dials/score { model, setting, unload }: the quick test of one setting. Assembles it, measures drift
//   against the full model's saved odds (saved once and kept for the dials), runs 12 held-out jobs (with lookup when
//   the setting says so), and adds the result to the history. Run kind "dials-score".
// - POST /api/lab/dials/sweep { model, by, unload } and POST /api/lab/dials/sweep/plan: one part at a time at each
//   made rung, everything else at the base rung, drift only, into the loss-per-part heatmap. Kept after each cell, so
//   Stop keeps what is done. Run kind "dials-sweep".

use crate::js::{self, get};
use crate::lab_cut::Signal;
use crate::lab_dials::{self as dials, Headers, Model, Setting};
use crate::lab_jobs::{body, not_local, write_json};
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, run_tool, start_server, Job, JobEnd, Log, Serve};
use crate::lab_view::{run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// How many held-out jobs the quick test runs.
pub const QUICK_JOBS: usize = 12;

/// A started job's own handle: marks steps, reports progress.
struct Ctx<'a> {
    b: &'a Brain,
    id: &'a str,
}

impl Ctx<'_> {
    fn mark(&self, step: &str, state: &str) {
        let cfg = self.b.cfg();
        self.b.lab.tell(self.b, &cfg, self.id, |r| {
            if let Some(i) = r["steps"].as_array().and_then(|s| s.iter().position(|x| x["id"] == json!(step))) {
                r["steps"][i]["state"] = json!(state);
                if state == "running" {
                    r["step"] = json!(step);
                    r["stepLabel"] = r["steps"][i]["label"].clone();
                }
            }
        });
    }
    fn progress(&self, x: f64) {
        let cfg = self.b.cfg();
        let r = self.b.lab.update(&cfg, self.id, |r| r["progress"] = js::num(js::round(100.0 * x.clamp(0.0, 1.0))));
        self.b.lab.broadcast(self.b, json!({ "type": "lab", "run": run_view(&r) }));
    }
    fn label(&self, words: &str) {
        let cfg = self.b.cfg();
        let r = self.b.lab.update(&cfg, self.id, |r| r["stepLabel"] = json!(words));
        self.b.lab.broadcast(self.b, json!({ "type": "lab", "run": run_view(&r) }));
    }
}

/// Puts a job on the run list and runs `work` on its own thread. `work` answers the run's report.
fn begin(b: &Brain, kind: &str, name: String, m: &Model, steps: Vec<(String, String)>, work: impl FnOnce(&Brain, &Ctx, &Signal, Log) -> Result<Value, String> + Send + 'static) -> Result<Value, String> {
    let cfg = b.cfg();
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let run = json!({
        "id": id, "kind": kind, "name": name, "from": m.brain["id"], "fromName": m.brain["name"], "state": "running", "at": js::num(now),
        "steps": steps.iter().map(|(sid, label)| json!({ "id": sid, "label": label, "state": "waiting" })).collect::<Vec<_>>(), "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: kind.into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    let notes = m.notes_dir.clone();
    std::thread::Builder::new()
        .name(format!("lab-{kind}"))
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            let log_fn = dir_log(notes);
            let log: Log = &log_fn;
            let cx = Ctx { b: &twin, id: &rid };
            match work(&twin, &cx, &stop, log) {
                Ok(report) => {
                    let cfg = twin.cfg();
                    twin.lab.tell(&twin, &cfg, &rid, |r| {
                        r["report"] = report;
                        r["state"] = json!("done");
                        r["step"] = json!("");
                        r["stepLabel"] = json!("");
                        r["progress"] = json!(100);
                    });
                    twin.lab.end(&rid);
                    twin.lab.broadcast(&twin, json!({ "type": "lab-done", "name": name, "ok": true }));
                }
                Err(e) => fail(&twin, (&rid, &name), &e, &stop, "You stopped it. What was finished is kept.", log),
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

fn reply(r: Result<Value, String>) -> Reply {
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn score_text(dir: &Path) -> Result<PathBuf, String> {
    let text = dir.join("score.txt");
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(&text, js::string(crate::lab_quiz::tables()["ladder"]["texts"].get("score"))).map_err(|e| e.to_string())?;
    Ok(text)
}

// ---------------------------------------------------------------- the ladder

/// POST /api/lab/dials/ladder { model, rungs, heal, lessons }.
pub fn ladder(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    reply(start_ladder(b, &body(c)))
}

fn start_ladder(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let m = dials::model(b, get(bd, "model"))?;
    let want: Vec<String> = get(bd, "rungs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let heal = get(bd, "heal") == Some(&json!(true));
    let make: Vec<dials::Rung> = m.rungs.iter().filter(|r| want.contains(&r.id) && !r.here && r.method != "source").cloned().collect();
    let heal_these: Vec<dials::Rung> = if heal { m.rungs.iter().filter(|r| (r.method == "wickbook" || r.method == "trellis") && !r.healed && (r.here || make.iter().any(|x| x.id == r.id)) && want.contains(&r.id)).cloned().collect() } else { vec![] };
    if make.is_empty() && heal_these.is_empty() {
        return Err("Every rung you picked is made already. Pick another, or tick Heal for WickBook or trellis rungs.".into());
    }
    let quantize = tool(&cfg, &b.machine, "llama-quantize");
    if make.iter().any(|r| r.method == "stock") && !quantize.found {
        return Err("llama-quantize isn't in the Lab's engine folder (Settings, Engine), so the stock rungs can't be made.".into());
    }
    let mut programs = vec![];
    for r in make.iter().filter(|r| r.method != "stock") {
        let s = crate::lab_spec::spec(&cfg, &r.method)?;
        if !s.ready {
            return Err(s.waiting.clone());
        }
        programs.push((r.id.clone(), crate::lab_spec::program(&cfg, &b.machine, &s)?, s));
    }
    let heal_spec = if heal_these.is_empty() {
        None
    } else {
        let s = crate::lab_spec::spec(&cfg, "heal")?;
        if !s.ready {
            return Err(s.waiting.clone());
        }
        let exe = crate::lab_spec::program(&cfg, &b.machine, &s)?;
        let lessons = js::string_or_empty(get(bd, "lessons"));
        let lesson_file = if s.lessons == "none" || (s.lessons == "optional" && lessons.is_empty()) { String::new() } else { js::ps(&crate::lab_spec::lesson_file(&cfg, &lessons, true)?) };
        Some((s, exe, lesson_file))
    };
    let im = m.big.join("imatrix.gguf");
    let make_im = !make.is_empty() && !js::exists(&im) && tool(&cfg, &b.machine, "llama-imatrix").found;
    let mut steps = vec![];
    if make_im {
        steps.push(("imatrix".to_string(), "Importance matrix of the model (once)".to_string()));
    }
    steps.extend(make.iter().map(|r| (format!("make-{}", r.id), format!("Make the {} rung", r.label))));
    steps.extend(heal_these.iter().map(|r| (format!("heal-{}", r.id), format!("Heal the {} rung", r.label))));
    let name = format!("Quality dials ladder for {}", js::string_or_empty(get(&m.brain, "name")));
    let total = steps.len() as f64;
    let env = child_env(b);
    let (source, big, notes) = (m.source.clone(), m.big.clone(), m.notes_dir.clone());
    begin(b, "dials-ladder", name, &m, steps, move |b, cx, stop, log| {
        let cfg = b.cfg();
        let mut done = 0.0;
        let mut made = vec![];
        std::fs::create_dir_all(big.join("rungs")).map_err(|e| e.to_string())?;
        if make_im {
            cx.mark("imatrix", "running");
            let tune = notes.join("tune.txt");
            std::fs::create_dir_all(&notes).map_err(|e| e.to_string())?;
            std::fs::write(&tune, js::string(crate::lab_quiz::tables()["ladder"]["texts"].get("tune"))).map_err(|e| e.to_string())?;
            crate::lab_run::imatrix(b, &js::ps(&source), &js::ps(&tune), &js::ps(&im), "20", stop, log)?;
            cx.mark("imatrix", "done");
            done += 1.0;
            cx.progress(done / total);
        }
        for r in &make {
            let sid = format!("make-{}", r.id);
            cx.mark(&sid, "running");
            let part = r.file.with_extension("gguf.part");
            let _ = std::fs::remove_file(&part);
            if r.method == "stock" {
                let ty = dials::STOCK.iter().find(|x| x.0 == r.id).map(|x| x.1).unwrap_or("Q8_0");
                let mut args = vec![];
                if js::exists(&im) {
                    args.extend(["--imatrix".to_string(), js::ps(&im)]);
                }
                args.extend(["--pure".to_string(), js::ps(&source), js::ps(&part), ty.to_string()]);
                if let Err(e) = run_tool(&quantize.path, &args, &env, stop, log) {
                    let _ = std::fs::remove_file(&part);
                    return Err(e);
                }
            } else {
                let (_, (exe, pre), spec) = programs.iter().find(|p| p.0 == r.id).ok_or("The recipe went missing.")?;
                let work = notes.join("work").join(&r.id);
                let report = work.join("report.json");
                let mut fields = spec.clean(None);
                for (k, v) in [("model", js::ps(&source)), ("bits", js::num_text(r.bits)), ("out", js::ps(&part)), ("report", js::ps(&report)), ("work", js::ps(&work)), ("imatrix", if js::exists(&im) { js::ps(&im) } else { String::new() })] {
                    fields.insert(k.into(), json!(v));
                }
                let args: Vec<String> = pre.iter().cloned().chain(crate::lab_spec::fill(&spec.args, &fields)?).collect();
                std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
                let label = r.label.clone();
                let res = crate::lab_spec::run(exe, &args, &env, stop, log, &|s| match s {
                    crate::lab_spec::Said::Progress(x) => cx.progress((done + x) / total),
                    crate::lab_spec::Said::Step(w) => cx.label(&format!("Make the {label} rung: {w}")),
                    crate::lab_spec::Said::Other => {}
                });
                if let Err(e) = res {
                    let _ = std::fs::remove_file(&part);
                    return Err(e);
                }
            }
            if !js::exists(&part) {
                return Err(format!("The {} rung wasn't written.", r.label));
            }
            std::fs::rename(&part, &r.file).map_err(|e| e.to_string())?;
            made.push(json!({ "id": r.id, "label": r.label, "sizeGB": js::num(std::fs::metadata(&r.file).map(|x| crate::lab_gguf::round1(x.len() as f64 / GB)).unwrap_or(0.0)) }));
            cx.mark(&sid, "done");
            done += 1.0;
            cx.progress(done / total);
        }
        let mut healed = vec![];
        if let Some((spec, (exe, pre), lessons)) = &heal_spec {
            for r in &heal_these {
                let sid = format!("heal-{}", r.id);
                cx.mark(&sid, "running");
                let work = notes.join("work").join(format!("heal-{}", r.id));
                let report = work.join("report.json");
                let out = r.healed_file();
                let mut fields = spec.clean(None);
                for (k, v) in [("squeezed", js::ps(&r.file)), ("full", js::ps(&source)), ("lessons", lessons.clone()), ("out", js::ps(&out)), ("report", js::ps(&report)), ("work", js::ps(&work)), ("name", format!("{} healed", r.label))] {
                    fields.insert(k.into(), json!(v));
                }
                let args: Vec<String> = pre.iter().cloned().chain(crate::lab_spec::fill(&spec.args, &fields)?).collect();
                std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
                crate::lab_spec::run(exe, &args, &env, stop, log, &|s| {
                    if let crate::lab_spec::Said::Progress(x) = s {
                        cx.progress((done + x) / total)
                    }
                })?;
                if !js::exists(&out) {
                    return Err(format!("The heal of the {} rung ended without writing its file.", r.label));
                }
                healed.push(json!(r.label));
                cx.mark(&sid, "done");
                done += 1.0;
                cx.progress(done / total);
            }
        }
        let _ = cfg;
        Ok(json!({ "made": made, "healed": healed }))
    })
}

// ---------------------------------------------------------------- the quick test

/// The keep-list files and environment keys a setting needs for the engine.
fn engine_env(m: &Model, a: &dials::Assembly, work: &Path, env: &mut Vec<(String, String)>) -> Result<(), String> {
    if a.cut_how == "skip" {
        let f = work.join("expert-keep.json");
        let keep = dials::keep_list(&a.cut, js::number(m.facts.get("experts")) as u32, js::number(m.facts.get("layers")) as u32);
        write_json(&f, &json!({ "keep": keep })).map_err(|e| e.to_string())?;
        env.push((dials::ENGINE[0].2.into(), js::ps(&f)));
    }
    if let Some(k) = &a.table_keep {
        let f = work.join("table-keep.json");
        write_json(&f, &json!({ "keep": k })).map_err(|e| e.to_string())?;
        env.push((dials::ENGINE[1].2.into(), js::ps(&f)));
    }
    Ok(())
}

/// The reference odds for the model's dials: saved once from the model itself and kept until the cache is cleared.
/// Answers the reference's own Surprise (from reference.json when it was saved before).
fn reference(b: &Brain, m: &Model, exe: &Path, text: &Path, stop: &Signal, log: Log) -> Result<Option<f64>, String> {
    let odds = m.notes_dir.join("reference-odds.kld");
    let saved = m.notes_dir.join("reference.json");
    if js::exists(&odds) {
        return Ok(js::read_json_strict(&saved).and_then(|v| v.get("ppl").and_then(Value::as_f64)));
    }
    let ppl = crate::lab_quality::save_reference(exe, &m.source, text, &odds, &child_env(b), stop, log)?;
    if !js::exists(&odds) {
        return Err("This engine's llama-perplexity can't save next-word odds, so drift can't be measured.".into());
    }
    write_json(&saved, &json!({ "ppl": ppl.map(js::num).unwrap_or(Value::Null), "at": js::num(js::now_ms().floor()) })).map_err(|e| e.to_string())?;
    Ok(ppl)
}

/// POST /api/lab/dials/score { model, setting, unload }.
pub fn score(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    reply(start_score(b, get(&bd, "model"), get(&bd, "setting"), get(&bd, "unload") == Some(&json!(true))))
}

fn start_score(b: &Brain, model: Option<&Value>, setting: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let m = dials::model(b, model)?;
    let s = Setting::from_json(setting);
    let features = dials::engine_features(dials::engine_help(b).as_deref());
    let a = dials::plan(&cfg, &m, &s, &features, &mut Headers::default());
    if let Some(p) = a.problems.first() {
        return Err(p.clone());
    }
    let pt = tool(&cfg, &b.machine, "llama-perplexity");
    if !pt.found {
        return Err("llama-perplexity isn't in the Lab's engine folder (Settings, Engine), so drift can't be measured.".into());
    }
    let held = crate::lab_quality::held_out_pack(&crate::lab::lab_dir(&cfg)).filter(|p| js::number(p.get("count")) > 0.0);
    // The cut reaches the jobs through Brain Engine's live mask when neither the engine nor the file can do it.
    let mask_jobs = !a.cut.is_empty() && a.cut_how == "jobs";
    let be = crate::lab_view::brain_engine(&cfg, &b.machine);
    let server = if mask_jobs && be.found { be.path.clone() } else { tool(&cfg, &b.machine, "llama-server").path };
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let mut steps = vec![("assemble".to_string(), "Assemble the setting from the rungs".to_string())];
    if !js::exists(&m.notes_dir.join("reference-odds.kld")) {
        steps.push(("reference".into(), format!("Save {}'s next-word odds (once)", js::string_or_empty(get(&m.brain, "name")))));
    }
    steps.push(("drift".into(), "Drift from the full model".into()));
    let jobs = held.as_ref().map(|p| (js::number(p.get("count")) as usize).min(QUICK_JOBS)).unwrap_or(0);
    if jobs > 0 {
        steps.push(("jobs".into(), format!("{jobs} held-out jobs{}", if s.lookup { ", lookup on" } else { "" })));
    }
    let name = format!("Quality dials test of {}", js::string_or_empty(get(&m.brain, "name")));
    let gb = crate::lab_gguf::round1(a.bytes / GB);
    let bpw = dials::bits_per_weight(&a);
    begin(b, "dials-score", name, &m.clone_light(), steps, move |b, cx, stop, log| {
        let mut notes = a.notes.clone();
        let out = m.big.join("last.gguf");
        cx.mark("assemble", "running");
        dials::assemble(&m, &a, &s.to_json(), &out, stop)?;
        cx.mark("assemble", "done");
        cx.progress(0.2);
        let text = score_text(&m.notes_dir)?;
        let mut env = child_env(b);
        engine_env(&m, &a, &m.notes_dir, &mut env)?;
        cx.mark("reference", "running");
        let base = reference(b, &m, &pt.path, &text, stop, log)?;
        cx.mark("reference", "done");
        cx.progress(0.4);
        cx.mark("drift", "running");
        let d = crate::lab_quality::drift(&pt.path, &out, &text, &m.notes_dir.join("reference-odds.kld"), &env, stop, log)?;
        let drift = crate::lab_quality::drift_json(&d, &crate::lab_quality::reference_label(&m.source_type), base);
        cx.mark("drift", "done");
        cx.progress(0.6);
        let mut jobs_v = Value::Null;
        if let Some(pack) = held.filter(|_| jobs > 0) {
            cx.mark("jobs", "running");
            let mut pack = pack;
            let items: Vec<Value> = pack["items"].as_array().cloned().unwrap_or_default().into_iter().take(QUICK_JOBS).collect();
            pack["items"] = Value::Array(items);
            let srv = start_server(&server, &js::ps(&out), Serve::default(), &env, stop, log)?;
            if mask_jobs {
                let keep = dials::keep_list(&a.cut, js::number(m.facts.get("experts")) as u32, js::number(m.facts.get("layers")) as u32);
                if crate::lab_run::post_mask(srv.port, &keep).is_err() {
                    notes.push("The engine didn't take the expert mask, so the jobs ran with every expert.".into());
                }
            }
            let gen = json!({ "temperature": 0 });
            let asker = crate::lab_quiz::Asker { port: srv.port, stop, gen: Some(&gen), repeat: 0 };
            let lib = crate::library::dir(&b.home);
            let cfg = b.cfg();
            let plugins = crate::knowledge::shelf(&crate::knowledge::plugins_dir(&b.home));
            let none = crate::knowledge::Shelf::default();
            let look = |q: &str| crate::knowledge::tool_answer(&plugins, &none, &crate::library_embed::search(&lib, &cfg, q, 5), q);
            let r = crate::lab_packs::run_my_pack_with(&asker, &pack, s.lookup.then_some(&look as &dyn Fn(&str) -> String), &mut |d, t| cx.progress(0.6 + 0.4 * d as f64 / t.max(1) as f64), &mut |_| {})?;
            drop(srv);
            jobs_v = json!({ "score": r.get("score").cloned().unwrap_or(Value::Null), "right": r.get("right").cloned().unwrap_or(Value::Null), "of": r.get("of").cloned().unwrap_or(Value::Null) });
            cx.mark("jobs", "done");
        } else {
            notes.push("No held-out jobs can be scored yet, so only drift was measured.".into());
        }
        let entry = json!({ "at": js::num(js::now_ms().floor()), "setting": s.to_json(), "sizeGB": js::num(gb), "bitsPerWeight": js::num(bpw), "drift": drift, "jobs": jobs_v, "notes": notes });
        dials::add_history(&m.notes_dir, &entry).map_err(|e| e.to_string())?;
        Ok(entry)
    })
}

// ---------------------------------------------------------------- the sweep

/// A sweep's cells: (row id, row label, rung id) for every row and every made rung below the base.
fn cells(m: &Model, by_layer: bool) -> Vec<(String, String, String)> {
    let base = dials::base_rung(&m.rungs).id.clone();
    let rungs: Vec<&dials::Rung> = m.rungs.iter().filter(|r| r.here && r.method != "source" && r.id != base).collect();
    let mut out = vec![];
    for (row, label) in dials::sweep_rows(&m.g, by_layer) {
        for r in &rungs {
            out.push((row.clone(), label.clone(), r.id.clone()));
        }
    }
    out
}

/// A rough guess of one cell's minutes: writing the file and one llama-perplexity run over the score text.
fn cell_minutes(size_gb: f64) -> f64 {
    (size_gb * 2.0 + 20.0 + size_gb * 3.0) / 60.0
}

fn sweep_plan_of(b: &Brain, bd: &Value) -> Result<(Model, bool, Vec<(String, String, String)>, Value), String> {
    let m = dials::model(b, get(bd, "model"))?;
    let by_layer = get(bd, "by") == Some(&json!("layer"));
    let cs = cells(&m, by_layer);
    let mut problems = vec![];
    if cs.is_empty() {
        problems.push("Make at least one rung below the base first (the ladder).".to_string());
    }
    if !tool(&b.cfg(), &b.machine, "llama-perplexity").found {
        problems.push("llama-perplexity isn't in the Lab's engine folder (Settings, Engine).".into());
    }
    let size = js::number(m.facts.get("sizeGB")).max(0.0);
    let minutes = js::round(cs.len() as f64 * cell_minutes(size));
    let v = json!({ "cells": cs.len(), "minutes": js::num(minutes), "problems": problems, "by": if by_layer { "layer" } else { "kind" },
                    "note": "A rough guess from the model's size. Unproven in our lab, as we have yet to test." });
    Ok((m, by_layer, cs, v))
}

/// POST /api/lab/dials/sweep/plan { model, by }: how many cells and a rough time.
pub fn sweep_plan(b: &Brain, c: &Call) -> Reply {
    reply(sweep_plan_of(b, &body(c)).map(|x| x.3))
}

/// POST /api/lab/dials/sweep { model, by, unload }.
pub fn sweep(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    reply(start_sweep(b, &body(c)))
}

fn start_sweep(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let (m, by_layer, cs, plan) = sweep_plan_of(b, bd)?;
    if let Some(p) = plan["problems"].as_array().and_then(|p| p.first()) {
        return Err(js::string(Some(p)));
    }
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let pt = tool(&cfg, &b.machine, "llama-perplexity").path;
    let mut steps = vec![];
    if !js::exists(&m.notes_dir.join("reference-odds.kld")) {
        steps.push(("reference".to_string(), "Save the full model's next-word odds (once)".to_string()));
    }
    steps.push(("base".into(), format!("Drift of the base ({})", dials::base_rung(&m.rungs).label)));
    steps.push(("cells".into(), format!("{} settings, one part at a time", cs.len())));
    let name = format!("Quality dials sweep of {}{}", js::string_or_empty(get(&m.brain, "name")), if by_layer { ", by layer" } else { "" });
    let features = dials::engine_features(dials::engine_help(b).as_deref());
    begin(b, "dials-sweep", name, &m.clone_light(), steps, move |b, cx, stop, log| {
        let cfg = b.cfg();
        let text = score_text(&m.notes_dir)?;
        let env = child_env(b);
        cx.mark("reference", "running");
        let base_ppl = reference(b, &m, &pt, &text, stop, log)?;
        cx.mark("reference", "done");
        let odds = m.notes_dir.join("reference-odds.kld");
        let vs = crate::lab_quality::reference_label(&m.source_type);
        let out = m.big.join("sweep.gguf");
        let _gone = crate::lab_ladder::Gone(out.clone());
        let mut heads = Headers::default();
        let measure = |s: &Setting, heads: &mut Headers| -> Result<Value, String> {
            let a = dials::plan(&cfg, &m, s, &features, heads);
            if let Some(p) = a.problems.first() {
                return Err(p.clone());
            }
            dials::assemble(&m, &a, &s.to_json(), &out, stop)?;
            let d = crate::lab_quality::drift(&pt, &out, &text, &odds, &env, stop, log)?;
            let mut v = crate::lab_quality::drift_json(&d, &vs, base_ppl);
            v["sizeGB"] = js::num(crate::lab_gguf::round1(a.bytes / GB));
            Ok(v)
        };
        cx.mark("base", "running");
        let base = measure(&Setting::default(), &mut heads)?;
        cx.mark("base", "done");
        let base_id = dials::base_rung(&m.rungs).id.clone();
        let rung_list: Vec<Value> = m.rungs.iter().filter(|r| r.here && r.method != "source" && r.id != base_id).map(|r| json!({ "id": r.id, "label": r.label })).collect();
        let mut map = json!({ "by": if by_layer { "layer" } else { "kind" }, "base": { "rung": base_id, "drift": base }, "rungs": rung_list, "rows": [], "state": "running", "at": js::num(js::now_ms().floor()) });
        let file = m.notes_dir.join("heatmap.json");
        cx.mark("cells", "running");
        let n = cs.len();
        for (i, (row, label, rung)) in cs.iter().enumerate() {
            cx.label(&format!("{label} at {rung} ({} of {n})", i + 1));
            let mut s = Setting::default();
            s.parts.insert(row.clone(), rung.clone());
            let v = measure(&s, &mut heads)?;
            let rows = map["rows"].as_array_mut().unwrap();
            let at = match rows.iter().position(|r| r["id"] == json!(row)) {
                Some(p) => p,
                None => {
                    rows.push(json!({ "id": row, "label": label, "cells": {} }));
                    rows.len() - 1
                }
            };
            rows[at]["cells"][rung] = v;
            write_json(&file, &map).map_err(|e| e.to_string())?;
            cx.progress((i + 1) as f64 / n as f64);
        }
        map["state"] = json!("done");
        write_json(&file, &map).map_err(|e| e.to_string())?;
        cx.mark("cells", "done");
        Ok(json!({ "cells": n, "by": map["by"] }))
    })
}

impl Model {
    /// The few fields a run needs to name itself (the run list keeps the model's id and name).
    fn clone_light(&self) -> Model {
        Model { brain: self.brain.clone(), slug: self.slug.clone(), source: self.source.clone(), source_type: self.source_type.clone(), g: self.g.clone(), facts: self.facts.clone(), rungs: self.rungs.clone(), big: self.big.clone(), notes_dir: self.notes_dir.clone() }
    }
}
