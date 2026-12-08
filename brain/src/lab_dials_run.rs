// The Quality dials' jobs (lab_dials.rs has the formats and the read routes). Each is one Lab job on the Lab's run
// list, with Stop, progress and its log in the parent's cache folder (<lab>/dials/<sha16>/lab.log):
//
// - POST /api/lab/dials/fill { model, types, unload }: fingerprints the parent once (sha256, manifest.json), makes
//   the importance matrix once (hess/imatrix.gguf), then for each stock type one whole-model llama-quantize --pure
//   run with that matrix, cut into pieces/stock/<TYPE>/<part>.bin and indexed in pieces.json. Kind "dials-fill".
// - POST /api/lab/dials/drift { model, setting, unload }: the quick drift (quick-check.md Part 1). Fetches the
//   wikitext-2 test text once, saves the parent's 4-chunk odds once (ref/quick.kld), measures the base and bar
//   files once each (ref/bar/<TYPE>.json), assembles the setting and measures it, and gives the verdict (closer,
//   same, further) into runs/<hash>.json. A new drift stops a running one. Kind "dials-drift".
// - POST /api/lab/dials/jobs { model, setting, unload }: the 12 quick jobs (quick-check.md Part 2), on the bar file
//   too the first time, with lookup when the setting says so and cut experts through Brain Engine's live mask. The
//   result is written in the JOBS-FORMAT.md shape into the run, with the jobs verdict and the quick check's result
//   (finalist, drop, not measured). Kind "dials-jobs".
// - POST /api/lab/dials/sweep/plan and /api/lab/dials/sweep { model, setting, mode, by, to, unload }: lower one (or
//   raise one) cell at a time against the setting, drift only, into sweeps/<id>.json, kept after each cell so Stop
//   keeps what is done. Coarse first: by layer, by kind, then the parts of one layer. Kind "dials-sweep".
// - POST /api/lab/dials/save { model, setting, name }: Save as file, the GGUF and its .dials.json in the Lab's
//   models folder. Kind "dials-save".

use crate::js::{self, get};
use crate::lab_cut::Signal;
use crate::lab_dials::{self as dials, Cache, Model, Plan};
use crate::lab_jobs::{body, not_local, write_json};
use crate::lab_run::{card_check, child_env, dir_log, fail, new_run_id, preflight, run_tool, start_server, Job, JobEnd, Log, Serve};
use crate::lab_view::{run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A started job's own handle: marks steps, reports progress.
pub(crate) struct Ctx<'a> {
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

type Steps = Vec<(String, String)>;

/// Puts a job on the run list and runs `work` on its own thread. `work` answers the run's report.
fn begin(b: &Brain, kind: &str, name: String, m: &Model, logs: PathBuf, steps: Steps, work: impl FnOnce(&Brain, &Ctx, &Signal, Log) -> Result<Value, String> + Send + 'static) -> Result<Value, String> {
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
    std::thread::Builder::new()
        .name(format!("lab-{kind}"))
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            let log_fn = dir_log(logs);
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

fn logs_of(cfg: &Value, m: &Model) -> PathBuf {
    m.cache(cfg).map(|c| c.dir).unwrap_or_else(|| crate::lab::lab_dir(cfg).join("dials"))
}

fn need_cache(cfg: &Value, m: &Model) -> Result<Cache, String> {
    m.cache(cfg).ok_or_else(|| "Fill the pieces first: the first fill reads the model once to fingerprint it.".to_string())
}

/// Removes a work file when dropped.
struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(self.0.with_extension("gguf.part"));
    }
}

// ---------------------------------------------------------------- fill the pieces

/// POST /api/lab/dials/fill { model, types, unload }.
pub fn fill(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    reply(start_fill(b, &body(c)))
}

fn start_fill(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let m = dials::model(b, get(bd, "model"))?;
    let want: Vec<String> = get(bd, "types").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|t| dials::STOCK.iter().any(|x| x.0 == *t)).map(str::to_string).collect();
    let cache = m.cache(&cfg);
    let make: Vec<String> = want.into_iter().filter(|t| cache.as_ref().is_none_or(|c| c.have(&m.parts, t) < m.parts.len())).collect();
    if make.is_empty() {
        return Err("Pick a stock width whose pieces aren't made yet.".into());
    }
    let quantize = tool(&cfg, &b.machine, "llama-quantize");
    if !quantize.found {
        return Err("llama-quantize isn't in the Lab's engine folder (Settings, Engine), so pieces can't be made.".into());
    }
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let has_im = cache.as_ref().is_some_and(|c| c.dir.join("hess").join("imatrix.gguf").is_file());
    let make_im = !has_im && tool(&cfg, &b.machine, "llama-imatrix").found;
    let mut steps: Steps = vec![];
    if m.sha.is_none() {
        steps.push(("fingerprint".into(), "Fingerprint the model (once)".into()));
    }
    if make_im {
        steps.push(("imatrix".into(), "Importance matrix of the model (once)".into()));
    }
    steps.extend(make.iter().map(|t| (format!("make-{t}"), format!("Make the {t} pieces"))));
    let name = format!("Quality dials pieces for {}", m.name());
    let total = steps.len() as f64;
    let env = child_env(b);
    let mm = m.clone();
    begin(b, "dials-fill", name, &m, logs_of(&cfg, &m), steps, move |b, cx, stop, log| {
        let cfg = b.cfg();
        let mut m = mm;
        let mut done = 0.0;
        if m.sha.is_none() {
            cx.mark("fingerprint", "running");
            let sha = crate::lab_run::sha256_file(&m.source, stop)?;
            dials::remember_sha(&cfg, &m.source, &sha).map_err(|e| e.to_string())?;
            m.sha = Some(sha);
            cx.mark("fingerprint", "done");
            done += 1.0;
            cx.progress(done / total);
        }
        let sha = m.sha.clone().unwrap_or_default();
        let mut cache = Cache::open(&cfg, &sha);
        write_json(&cache.dir.join("manifest.json"), &dials::manifest(&m.g, &sha, &m.source)).map_err(|e| e.to_string())?;
        let im = cache.dir.join("hess").join("imatrix.gguf");
        if make_im {
            cx.mark("imatrix", "running");
            let tune = cache.dir.join("hess").join("tune.txt");
            std::fs::create_dir_all(cache.dir.join("hess")).map_err(|e| e.to_string())?;
            std::fs::write(&tune, js::string(crate::lab_quiz::tables()["ladder"]["texts"].get("tune"))).map_err(|e| e.to_string())?;
            crate::lab_run::imatrix(b, &js::ps(&m.source), &js::ps(&tune), &js::ps(&im), "20", stop, log)?;
            cx.mark("imatrix", "done");
            done += 1.0;
            cx.progress(done / total);
        }
        let mut made = vec![];
        for t in &make {
            let sid = format!("make-{t}");
            cx.mark(&sid, "running");
            let whole = cache.dir.join("work").join(format!("whole-{t}.gguf"));
            std::fs::create_dir_all(cache.dir.join("work")).map_err(|e| e.to_string())?;
            let _gone = Gone(whole.clone());
            let mut args = vec![];
            if im.is_file() {
                args.extend(["--imatrix".to_string(), js::ps(&im)]);
            }
            args.extend(["--pure".to_string(), js::ps(&m.source), js::ps(&whole), t.clone()]);
            run_tool(&quantize.path, &args, &env, stop, log)?;
            if !whole.is_file() {
                return Err(format!("llama-quantize didn't write the {t} file."));
            }
            let n = dials::cut_pieces(&mut cache, &whole, t, stop)?;
            cache.save_pieces(&sha).map_err(|e| e.to_string())?;
            made.push(json!({ "type": t, "pieces": n }));
            cx.mark(&sid, "done");
            done += 1.0;
            cx.progress(done / total);
        }
        Ok(json!({ "made": made, "parent": sha }))
    })
}

// ---------------------------------------------------------------- quick drift

/// What a drift needs that every measure shares.
#[derive(Clone)]
struct Meter {
    pt: PathBuf,
    text: PathBuf,
    odds: PathBuf,
    env: Vec<(String, String)>,
    eng: dials::Eng,
}

/// The engine keys a setting needs: LAMPLIGHT_EXPERT_SKIP with a keep file when the engine skips experts at load
/// (A4), LLAMA_TABLE_KEEP and LLAMA_TABLE_KEEP_TOP when the setting drops token table rows (A11).
fn engine_env(m: &Model, s: &Value, p: &Plan, cache: &Cache, eng: dials::Eng, base: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut env = base.to_vec();
    let work = cache.dir.join("work");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    if eng.skip && !p.cut.is_empty() {
        let f = work.join("expert-keep.json");
        write_json(&f, &json!({ "keep": dials::keep_list(&p.cut, m.experts(), m.layers()) })).map_err(|e| e.to_string())?;
        env.push((dials::EXPERT_SKIP.into(), js::ps(&f)));
    }
    if let Some(top) = dials::keep_top(s).filter(|_| eng.tables) {
        let rank = cache.dir.join("ref").join("table-rank.u32");
        if !rank.is_file() {
            return Err("The word-pair table's ranking isn't made yet. Measure the drift of a setting that drops rows first.".into());
        }
        env.push((dials::TABLE_KEEP.into(), js::ps(&rank)));
        env.push((dials::TABLE_KEEP_TOP.into(), top.to_string()));
    }
    Ok(env)
}

/// Assembles a setting into `out` and measures its quick drift.
fn measure(cfg: &Value, m: &Model, cache: &Cache, s: &Value, out: &Path, mt: &Meter, stop: &Signal, log: Log) -> Result<(Value, Plan), String> {
    let p = dials::plan(cfg, m, s, mt.eng);
    if let Some(x) = p.problems.first() {
        return Err(x.clone());
    }
    dials::assemble(m, &p, s, out, false, stop)?;
    let env = engine_env(m, s, &p, cache, mt.eng, &mt.env)?;
    let (d, pm, median) = crate::lab_quality::quick_drift(&mt.pt, out, &mt.text, &mt.odds, &env, stop, log)?;
    let n = |x: Option<f64>| x.map(js::num).unwrap_or(Value::Null);
    let v = json!({ "kld": n(d.kld), "pm": n(pm), "median": n(median), "sameTop": n(d.same_top), "ppl": n(d.ppl), "sizeGB": js::num(js::round(p.bytes as f64 / dials::GB * 100.0) / 100.0), "bitsPerWeight": js::num(p.bits_per_weight()) });
    Ok((v, p))
}

/// The quick reference and the drift text, made once. The text's sha256 is pinned in ref/quick.json with the first
/// reference, and a different text is refused after that (SCORING.md section 1).
fn meter(b: &Brain, m: &Model, cache: &Cache, eng: dials::Eng, stop: &Signal, log: Log) -> Result<Meter, String> {
    let cfg = b.cfg();
    let pt = tool(&cfg, &b.machine, "llama-perplexity").path;
    let text = crate::lab_quality::wiki_text(&crate::lab::lab_dir(&cfg), log)?;
    let sha = crate::lab_run::sha256_file(&text, stop)?;
    let odds = cache.quick_odds();
    let env = child_env(b);
    let pin = cache.dir.join("ref").join("quick.json");
    match js::read_json_strict(&pin).and_then(|v| v.get("textSha256").and_then(Value::as_str).map(str::to_string)) {
        Some(was) if was != sha && odds.is_file() => {
            return Err(format!("The drift text ({}) isn't the one this model's quick reference was made with. Put the wikitext-2 test file back, or clear the pieces to start over.", js::ps(&text)));
        }
        _ => {}
    }
    if !odds.is_file() {
        std::fs::create_dir_all(cache.dir.join("ref")).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(cache.dir.join("ref").join("table-rank.txt"));
        let ppl = crate::lab_quality::save_quick_reference(&pt, &m.source, &text, &odds, &env, stop, log)?;
        write_json(&pin, &json!({ "ppl": ppl.map(js::num).unwrap_or(Value::Null), "ctx": 2048, "chunks": 4, "text": "wikitext-2 raw test (wiki.test.raw)", "textSha256": sha, "at": js::num(js::now_ms().floor()) })).map_err(|e| e.to_string())?;
    }
    Ok(Meter { pt, text, odds, env, eng })
}

/// The word-pair table's ranking, made once: the parent over the quick text with LLAMA_TABLE_COUNT (A11b), then the
/// rows by how often they were read (ref/table-rank.u32).
fn table_ranking(m: &Model, cache: &Cache, mt: &Meter, stop: &Signal, log: Log) -> Result<(), String> {
    let rank = cache.dir.join("ref").join("table-rank.u32");
    if rank.is_file() {
        return Ok(());
    }
    let counts = cache.dir.join("ref").join("table-count.u32");
    let _ = std::fs::remove_file(&counts);
    let mut env = mt.env.clone();
    env.push((dials::TABLE_COUNT.into(), js::ps(&counts)));
    crate::lab_quality::surprise(&mt.pt, &m.source, &mt.text, &env, stop, log)?;
    let bytes = std::fs::read(&counts).map_err(|_| "The engine didn't write the word-pair table's row counts (LLAMA_TABLE_COUNT).".to_string())?;
    std::fs::write(&rank, dials::table_rank(&bytes)).map_err(|e| e.to_string())
}

/// A stock type's whole-file result (the base and bar files), measured once and kept in ref/bar/<TYPE>.json.
fn bar_result(cfg: &Value, m: &Model, cache: &Cache, ty: &str, mt: &Meter, stop: &Signal, log: Log) -> Result<Value, String> {
    if let Some(v) = js::read_json_strict(&cache.bar_file(ty)).filter(|v| get(v, "drift").is_some()) {
        return Ok(v);
    }
    let s = json!({ "version": 1, "parent": m.sha.clone().unwrap_or_default(), "base": { "method": "stock", "type": ty } });
    let out = cache.dir.join("work").join(format!("bar-{ty}.gguf"));
    let _gone = Gone(out.clone());
    let (d, _) = measure(cfg, m, cache, &s, &out, mt, stop, log)?;
    let mut v = js::read_json_strict(&cache.bar_file(ty)).filter(Value::is_object).unwrap_or(json!({}));
    v["type"] = json!(ty);
    v["drift"] = d;
    v["at"] = js::num(js::now_ms().floor());
    write_json(&cache.bar_file(ty), &v).map_err(|e| e.to_string())?;
    Ok(v)
}

/// The Models project's server-path scorer (Bob specs/quality-dials/cut_drift.py, GPL-3.0-or-later).
const CUT_DRIFT_PY: &str = include_str!("../specs/cut_drift.py");

/// The cut's cost before Lamplight's A4 (SCORING.md section 2, the server path): the same file in Lamplight's
/// llama-server with prompt odds on, scored by the cut-drift recipe without the cut and with it through the live
/// mask. Answers { uncut, cut, cost } or None when the recipe isn't in the Lab yet.
#[allow(clippy::too_many_arguments)]
fn cut_cost(b: &Brain, m: &Model, p: &Plan, cache: &Cache, file: &Path, server: &Path, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Option<Value>, String> {
    let cfg = b.cfg();
    let spec = crate::lab_spec::spec(&cfg, "cut-drift")?;
    if !spec.ready {
        return Ok(None);
    }
    if spec.source == "built-in" {
        // The Models project's cut_drift.py ships inside the Lab; the built-in spec finds it in <lab>/specs/.
        let file = crate::lab_spec::specs_dir(&cfg).join("cut_drift.py");
        if std::fs::read_to_string(&file).ok().as_deref() != Some(CUT_DRIFT_PY) {
            std::fs::create_dir_all(crate::lab_spec::specs_dir(&cfg)).map_err(|e| e.to_string())?;
            std::fs::write(&file, CUT_DRIFT_PY).map_err(|e| e.to_string())?;
        }
    }
    let (exe, pre) = crate::lab_spec::program(&cfg, &b.machine, &spec)?;
    let srv = start_server(server, &js::ps(file), Serve { ctx: Some(2048), args: vec!["--prompt-odds-max".into(), "2048".into(), "-np".into(), "1".into()], ..Serve::default() }, env, stop, log)?;
    let work = cache.dir.join("work");
    let keep = work.join("cut-keep.json");
    write_json(&keep, &json!({ "keep": dials::keep_list(&p.cut, m.experts(), m.layers()) })).map_err(|e| e.to_string())?;
    let one = |cut: bool| -> Result<Value, String> {
        let report = work.join(if cut { "cut-drift-cut.json" } else { "cut-drift-uncut.json" });
        let _ = std::fs::remove_file(&report);
        let mut fields = spec.clean(None);
        for (k, v) in [("server", srv.url()), ("ref", js::ps(&cache.quick_odds())), ("keep", if cut { js::ps(&keep) } else { String::new() }), ("report", js::ps(&report))] {
            fields.insert(k.into(), json!(v));
        }
        let args: Vec<String> = pre.iter().cloned().chain(crate::lab_spec::fill(&spec.args, &fields)?).collect();
        crate::lab_spec::run(&exe, &args, env, stop, log, &|_| {})?;
        js::read_json_strict(&report).ok_or_else(|| "The cut-drift recipe ended without its report.".to_string())
    };
    let uncut = one(false)?;
    let cut = one(true)?;
    drop(srv);
    let cost = match (get(&cut, "kld_mean").and_then(Value::as_f64), get(&uncut, "kld_mean").and_then(Value::as_f64)) {
        (Some(a), Some(b)) => js::num(a - b),
        _ => Value::Null,
    };
    Ok(Some(json!({ "uncut": uncut, "cut": cut, "cost": cost, "how": "server path, top 128 lumped: a lower bound, compared only with the same file uncut" })))
}

/// Merges `patch` into the run of a setting (runs/<hash>.json) and answers the run.
fn save_run(cache: &Cache, s: &Value, patch: Value) -> Result<Value, String> {
    let hash = dials::setting_hash(s);
    let mut run = cache.run(&hash).filter(Value::is_object).unwrap_or_else(|| json!({ "hash": hash }));
    run["setting"] = s.clone();
    if let Some(n) = get(s, "name").filter(|n| n.is_string()) {
        run["name"] = n.clone();
    }
    if let Value::Object(o) = patch {
        for (k, v) in o {
            run[k] = v;
        }
    }
    run["at"] = js::num(js::now_ms().floor());
    write_json(&cache.run_file(&hash), &run).map_err(|e| e.to_string())?;
    Ok(run)
}

fn kld_pm(v: &Value) -> Option<(f64, Option<f64>)> {
    get(v, "kld").and_then(Value::as_f64).map(|k| (k, get(v, "pm").and_then(Value::as_f64)))
}

/// Stops a running quick drift so a newer one can start (a new dial move cancels the running one).
fn stop_running_drift(b: &Brain) {
    let Some(j) = b.lab.job().filter(|j| j.kind == "dials-drift") else { return };
    j.stop.abort();
    for _ in 0..100 {
        if !b.lab.busy() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// POST /api/lab/dials/drift { model, setting, unload }.
pub fn drift(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    stop_running_drift(b);
    reply(start_drift(b, &body(c)))
}

fn start_drift(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let m = dials::model(b, get(bd, "model"))?;
    let cache = need_cache(&cfg, &m)?;
    let eng = dials::Eng::here(b);
    let s = dials::clean_setting(get(bd, "setting"), m.sha.as_deref().unwrap_or(""));
    let p = dials::plan(&cfg, &m, &s, eng);
    if let Some(x) = p.problems.first() {
        return Err(x.clone());
    }
    if !tool(&cfg, &b.machine, "llama-perplexity").found {
        return Err("llama-perplexity isn't in the Lab's engine folder (Settings, Engine), so drift can't be measured.".into());
    }
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let bar_ty = js::string_or_empty(get(&dials::bar_for(&cache, &m.parts, p.part_bytes), "type"));
    let base = get(&s, "base").cloned().unwrap_or_else(dials::default_base);
    let base_ty = if get(&base, "method") == Some(&json!("stock")) { js::string_or_empty(get(&base, "type")) } else { String::new() };
    let mut steps: Steps = vec![];
    if !cache.quick_odds().is_file() {
        steps.push(("reference".into(), format!("Save {}'s next-word odds over the quick text (once)", m.name())));
    }
    let mut bars: Vec<String> = vec![];
    for t in [&base_ty, &bar_ty] {
        if !t.is_empty() && !bars.contains(t) && !js::read_json_strict(&cache.bar_file(t)).is_some_and(|v| get(&v, "drift").is_some()) {
            bars.push(t.clone());
        }
    }
    steps.extend(bars.iter().map(|t| (format!("bar-{t}"), format!("Drift of the whole {t} file (once)"))));
    steps.push(("drift".into(), "Drift of this setting".into()));
    let cut_way = !p.cut.is_empty() && !eng.skip;
    let be = crate::lab_view::brain_engine(&cfg, &b.machine);
    if cut_way {
        steps.push(("cut".into(), "The cut's cost through the live expert mask".into()));
    }
    let name = format!("Quality dials drift of {}", m.name());
    let total = steps.len() as f64;
    let mut notes = p.notes.clone();
    let mm = m.clone();
    begin(b, "dials-drift", name, &m, cache.dir.clone(), steps, move |b, cx, stop, log| {
        let cfg = b.cfg();
        let m = mm;
        let mut done = 0.0;
        cx.mark("reference", "running");
        let mt = meter(b, &m, &cache, eng, stop, log)?;
        if dials::keep_top(&s).is_some() {
            table_ranking(&m, &cache, &mt, stop, log)?;
        }
        cx.mark("reference", "done");
        for t in &bars {
            done += 1.0;
            cx.mark(&format!("bar-{t}"), "running");
            bar_result(&cfg, &m, &cache, t, &mt, stop, log)?;
            cx.mark(&format!("bar-{t}"), "done");
            cx.progress(done / total);
        }
        cx.mark("drift", "running");
        let out = cache.dir.join("work").join("candidate.gguf");
        let _gone = Gone(out.clone());
        let (d, plan) = measure(&cfg, &m, &cache, &s, &out, &mt, stop, log)?;
        cx.mark("drift", "done");
        let mut cut = Value::Null;
        if cut_way {
            cx.mark("cut", "running");
            if !be.found {
                notes.push("The cut's cost needs Brain Engine (Lamplight's llama-server with the live mask), which isn't in the Lab's engine folder.".into());
            } else {
                let env = engine_env(&m, &s, &plan, &cache, eng, &mt.env)?;
                match cut_cost(b, &m, &plan, &cache, &out, &be.path, &env, stop, log)? {
                    Some(v) => cut = v,
                    None => notes.push("The cut's cost isn't measured yet: the cut-drift recipe from the Models project isn't in the Lab. The drift above is the file without the cut.".into()),
                }
            }
            cx.mark("cut", "done");
        }
        let qc = crate::lab_quality::quick_check(&crate::lab::lab_dir(&cfg));
        let bar = if bar_ty.is_empty() { Value::Null } else { js::read_json_strict(&cache.bar_file(&bar_ty)).unwrap_or(Value::Null) };
        let verdict = match (kld_pm(&d), get(&bar, "drift").and_then(kld_pm)) {
            (Some(c), Some(bv)) => {
                let (v, margin) = crate::lab_quality::drift_verdict(&qc, c, bv);
                json!({ "drift": v, "margin": js::num(margin), "bar": bar_ty })
            }
            _ => json!({ "drift": Value::Null, "why": "The drift or the bar file's drift wasn't measured." }),
        };
        let base_v = if base_ty.is_empty() { Value::Null } else { js::read_json_strict(&cache.bar_file(&base_ty)).and_then(|v| v.get("drift").cloned()).unwrap_or(Value::Null) };
        let run = save_run(&cache, &s, json!({ "drift": d, "cut": cut, "base": { "type": base_ty, "drift": base_v }, "bar": { "type": bar_ty, "drift": get(&bar, "drift").cloned().unwrap_or(Value::Null) }, "verdict": verdict, "notes": notes }))?;
        Ok(json!({ "hash": run["hash"], "drift": run["drift"], "verdict": run["verdict"] }))
    })
}

// ---------------------------------------------------------------- quick jobs

/// The 12 quick jobs on one served file, as JOBS-FORMAT.md's result.
#[allow(clippy::too_many_arguments)]
fn run_jobs(b: &Brain, cx: &Ctx, file: &Path, bar: bool, lookup: bool, mask: Option<&Value>, server: &Path, env: &[(String, String)], at: (f64, f64), stop: &Signal, log: Log) -> Result<Value, String> {
    let cfg = b.cfg();
    let dir = crate::lab::lab_dir(&cfg);
    let qc = crate::lab_quality::quick_check(&dir);
    let ids = crate::lab_quality::quick_ids(&qc);
    let (pack, _) = crate::lab_quality::quick_pack(&dir, &ids);
    let items: Vec<Value> = pack["items"].as_array().cloned().unwrap_or_default();
    let started = js::iso_time(js::now_ms());
    let t0 = std::time::Instant::now();
    let sha = crate::lab_run::sha256_file(file, stop)?;
    let mut rows: Vec<Value> = vec![];
    if !items.is_empty() {
        let srv = start_server(server, &js::ps(file), Serve::default(), env, stop, log)?;
        if let Some(keep) = mask {
            crate::lab_run::post_mask(srv.port, keep)?;
        }
        let gen = json!({ "temperature": 0 });
        let asker = crate::lab_quiz::Asker { port: srv.port, stop, gen: Some(&gen), repeat: 0 };
        let lib = crate::library::dir(&b.home);
        let plugins = crate::knowledge::shelf(&crate::knowledge::plugins_dir(&b.home));
        let none = crate::knowledge::Shelf::default();
        let look = |q: &str| crate::knowledge::tool_answer(&plugins, &none, &crate::library_embed::search(&lib, &cfg, q, 5), q);
        let mut i = 0usize;
        let mut last = std::time::Instant::now();
        crate::lab_packs::run_my_pack_with(&asker, &pack, lookup.then_some(&look as &dyn Fn(&str) -> String), &mut |d, t| cx.progress(at.0 + at.1 * d as f64 / t.max(1) as f64), &mut |v| {
            if let Some(it) = items.get(i) {
                rows.push(json!({ "id": it["id"], "pass": get(&v, "ok") == Some(&json!(true)), "slips": 0, "harm": false, "seconds": last.elapsed().as_secs() }));
            }
            last = std::time::Instant::now();
            i += 1;
        })?;
        drop(srv);
    }
    Ok(json!({
        "kind": "quick-check-jobs", "version": qc.get("version").cloned().unwrap_or(Value::Null),
        "model": { "file": file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), "sha256": sha },
        "bar": bar, "held": true, "round": 1,
        "settings": { "effort": "none (the Lab's ask runner)", "slot_ctx": 8192, "template": "model's own", "format_check": "not run", "lookup": lookup,
                      "measured": "pass only: the Lab's ask runner doesn't count tool-call slips or harm yet" },
        "started": started, "seconds": t0.elapsed().as_secs(), "jobs": rows,
    }))
}

/// POST /api/lab/dials/jobs { model, setting, unload }.
pub fn jobs(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    reply(start_jobs(b, &body(c)))
}

fn start_jobs(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let m = dials::model(b, get(bd, "model"))?;
    let cache = need_cache(&cfg, &m)?;
    let eng = dials::Eng::here(b);
    let s = dials::clean_setting(get(bd, "setting"), m.sha.as_deref().unwrap_or(""));
    let p = dials::plan(&cfg, &m, &s, eng);
    if let Some(x) = p.problems.first() {
        return Err(x.clone());
    }
    let dir = crate::lab::lab_dir(&cfg);
    let ids = crate::lab_quality::quick_ids(&crate::lab_quality::quick_check(&dir));
    let (pack, missing) = crate::lab_quality::quick_pack(&dir, &ids);
    if js::number(pack.get("count")) == 0.0 {
        return Err(format!("Jobs not run: the {} quick-check jobs are tool jobs, scored by their own scorers, and the Lab has no tool-job runner yet. The quick check is drift only until it does.", ids.len()));
    }
    let lookup = get(&s, "lookup") == Some(&json!(true));
    let mask = (!p.cut.is_empty() && !eng.skip).then(|| dials::keep_list(&p.cut, m.experts(), m.layers()));
    let be = crate::lab_view::brain_engine(&cfg, &b.machine);
    if mask.is_some() && !be.found {
        return Err("Cut experts reach the jobs through Brain Engine's live mask, and Brain Engine isn't in the Lab's engine folder.".into());
    }
    let server = if mask.is_some() { be.path.clone() } else { tool(&cfg, &b.machine, "llama-server").path };
    let plain = tool(&cfg, &b.machine, "llama-server").path;
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let bar_ty = js::string_or_empty(get(&dials::bar_for(&cache, &m.parts, p.part_bytes), "type"));
    let bar_jobs_key = if lookup { "jobsLookup" } else { "jobs" };
    let need_bar = !bar_ty.is_empty() && !js::read_json_strict(&cache.bar_file(&bar_ty)).is_some_and(|v| get(&v, bar_jobs_key).is_some());
    let mut steps: Steps = vec![];
    if need_bar {
        steps.push(("bar".into(), format!("{} quick jobs on the whole {bar_ty} file (once)", ids.len())));
    }
    steps.push(("jobs".into(), format!("{} quick jobs on this setting{}", ids.len(), if lookup { ", lookup on" } else { "" })));
    let name = format!("Quality dials jobs of {}", m.name());
    let mm = m.clone();
    begin(b, "dials-jobs", name, &m, cache.dir.clone(), steps, move |b, cx, stop, log| {
        let cfg = b.cfg();
        let m = mm;
        let env = child_env(b);
        let qc = crate::lab_quality::quick_check(&crate::lab::lab_dir(&cfg));
        let half = if need_bar { 0.5 } else { 0.0 };
        if need_bar {
            cx.mark("bar", "running");
            let out = cache.dir.join("work").join(format!("bar-{bar_ty}.gguf"));
            let _gone = Gone(out.clone());
            let bs = json!({ "version": 1, "parent": m.sha.clone().unwrap_or_default(), "base": { "method": "stock", "type": bar_ty } });
            let bp = dials::plan(&cfg, &m, &bs, dials::Eng::default());
            dials::assemble(&m, &bp, &bs, &out, false, stop)?;
            let r = run_jobs(b, cx, &out, true, lookup, None, &plain, &env, (0.0, 0.5), stop, log)?;
            let mut v = js::read_json_strict(&cache.bar_file(&bar_ty)).filter(Value::is_object).unwrap_or(json!({ "type": bar_ty }));
            v[bar_jobs_key] = r;
            write_json(&cache.bar_file(&bar_ty), &v).map_err(|e| e.to_string())?;
            cx.mark("bar", "done");
        }
        cx.mark("jobs", "running");
        let out = cache.dir.join("work").join("candidate.gguf");
        let _gone = Gone(out.clone());
        dials::assemble(&m, &p, &s, &out, false, stop)?;
        let cand_env = engine_env(&m, &s, &p, &cache, eng, &env)?;
        let r = run_jobs(b, cx, &out, false, lookup, mask.as_ref(), &server, &cand_env, (half, 1.0 - half), stop, log)?;
        cx.mark("jobs", "done");
        let bar_r = if bar_ty.is_empty() { None } else { js::read_json_strict(&cache.bar_file(&bar_ty)).and_then(|v| v.get(bar_jobs_key).cloned()) };
        let (jv, why) = crate::lab_quality::jobs_verdict(&qc, &r, bar_r.as_ref());
        let hash = dials::setting_hash(&s);
        let dv = cache.run(&hash).and_then(|x| js::at(&x, &["verdict", "drift"]).and_then(Value::as_str).map(str::to_string));
        let result = crate::lab_quality::quick_result(dv.as_deref(), Some(jv));
        let mut notes = vec![];
        if !missing.is_empty() {
            notes.push(json!(format!("Not in your held-out file with a check: {}.", missing.join(", "))));
        }
        let passed = r["jobs"].as_array().map(|a| a.iter().filter(|x| x["pass"] == json!(true)).count()).unwrap_or(0);
        let run = save_run(&cache, &s, json!({ "jobs": r, "jobsVerdict": { "verdict": jv, "why": why, "passed": passed, "of": ids.len(), "bar": bar_ty, "notes": notes }, "result": result }))?;
        Ok(json!({ "hash": run["hash"], "jobsVerdict": run["jobsVerdict"], "result": result }))
    })
}

// ---------------------------------------------------------------- sweeps (lower one, raise one)

/// A sweep's cells: (id, label, the setting with that one cell changed).
pub fn sweep_cells(m: &Model, s: &Value, by: &str, to: &Value) -> Vec<(String, String, Value)> {
    if by == "table-keep" {
        // Lamplight A11: the share of the token table's rows kept, busiest first (A12 waits on this sweep).
        return [50u32, 20, 5]
            .iter()
            .map(|top| {
                let mut c = s.clone();
                c["tables"]["keep_top"] = json!(top);
                (format!("keep:{top}"), format!("Keep {top}% of the table's rows"), c)
            })
            .collect();
    }
    let mut rows: Vec<(String, String)> = vec![];
    if by == "kind" {
        for p in &m.parts {
            if p.layer.is_some() && !rows.iter().any(|r| r.0 == format!("kind:{}", p.kind)) {
                rows.push((format!("kind:{}", p.kind), p.kind.clone()));
            }
        }
    } else if let Some(l) = by.strip_prefix("layer:").and_then(|x| x.parse::<u32>().ok()) {
        rows.extend(m.parts.iter().filter(|p| p.layer == Some(l)).map(|p| (format!("part:{}", p.name), p.kind.clone())));
    } else {
        rows.extend((0..m.layers()).map(|l| (format!("layer:{l}"), format!("Layer {l}"))));
    }
    if by == "layer" || by == "kind" {
        for p in m.parts.iter().filter(|p| p.layer.is_none()) {
            rows.push((format!("part:{}", p.name), p.kind.clone()));
        }
    }
    rows.into_iter()
        .map(|(id, label)| {
            let mut c = s.clone();
            if let Some(part) = id.strip_prefix("part:") {
                c["parts"][part] = to.clone();
            } else {
                let mut g = get(&c, "groups").and_then(Value::as_array).cloned().unwrap_or_default();
                g.push(json!({ "group": id, "pick": to }));
                c["groups"] = Value::Array(g);
            }
            (id, label, c)
        })
        .collect()
}

fn sweep_args(b: &Brain, bd: &Value) -> Result<(Model, Value, String, String, Value, Vec<(String, String, Value)>, Value), String> {
    let cfg = b.cfg();
    let m = dials::model(b, get(bd, "model"))?;
    let cache = need_cache(&cfg, &m)?;
    let s = dials::clean_setting(get(bd, "setting"), m.sha.as_deref().unwrap_or(""));
    let mode = if get(bd, "mode") == Some(&json!("raise")) { "raise" } else { "lower" }.to_string();
    let by = js::string_or_empty(get(bd, "by"));
    let by = if by == "kind" || by == "table-keep" || by.starts_with("layer:") { by } else { "layer".into() };
    let whole = cache.whole_types(&m.parts);
    let to = match get(bd, "to").filter(|p| dials::pick_ok(p).is_ok()) {
        Some(t) => t.clone(),
        None if mode == "raise" => json!({ "method": "full" }),
        None => whole.iter().min_by_key(|x| x.1).map(|x| json!({ "method": "stock", "type": x.0 })).unwrap_or(Value::Null),
    };
    let mut problems: Vec<String> = vec![];
    if to.is_null() && by != "table-keep" {
        problems.push("Fill at least one stock width first.".into());
    }
    let eng = dials::Eng::here(b);
    if let Some(x) = dials::plan(&cfg, &m, &s, eng).problems.first() {
        problems.push(x.clone());
    }
    if by == "table-keep" && !eng.tables {
        problems.push("The table sweep needs a Lamplight whose llama-server --help names LLAMA_TABLE_KEEP and LLAMA_TABLE_COUNT (asks A11, A11b).".into());
    }
    if by == "table-keep" && !m.parts.iter().any(|x| x.kind == "wordpair") {
        problems.push("This model has no word-pair table.".into());
    }
    if !tool(&cfg, &b.machine, "llama-perplexity").found {
        problems.push("llama-perplexity isn't in the Lab's engine folder (Settings, Engine).".into());
    }
    let cells = if to.is_null() && by != "table-keep" { vec![] } else { sweep_cells(&m, &s, &by, &to) };
    let size = js::number(m.facts.get("sizeGB")).max(0.0);
    // A rough guess: writing the file and one 4-chunk llama-perplexity run per cell.
    let minutes = js::round(cells.len() as f64 * (size * 3.0 + 15.0) / 60.0);
    let plan = json!({ "cells": cells.len(), "minutes": js::num(minutes), "problems": problems, "by": by, "mode": mode, "to": dials::pick_words(&to),
                       "note": "A rough guess from the model's size. Unproven in our lab, as we have yet to test. Long sweeps belong on a rental, which isn't built yet." });
    Ok((m, s, mode, by, to, cells, plan))
}

/// POST /api/lab/dials/sweep/plan { model, setting, mode, by, to }: how many cells and a rough time.
pub fn sweep_plan(b: &Brain, c: &Call) -> Reply {
    reply(sweep_args(b, &body(c)).map(|x| x.6))
}

/// POST /api/lab/dials/sweep { model, setting, mode, by, to, unload }.
pub fn sweep(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    reply(start_sweep(b, &body(c)))
}

fn start_sweep(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let (m, s, mode, by, to, cells, plan) = sweep_args(b, bd)?;
    if let Some(x) = plan["problems"].as_array().and_then(|p| p.first()) {
        return Err(js::string(Some(x)));
    }
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let cache = need_cache(&cfg, &m)?;
    let eng = dials::Eng::here(b);
    let steps: Steps = vec![("start".into(), "The setting itself".into()), ("cells".into(), format!("{} cells, one at a time", cells.len()))];
    let name = format!("Quality dials sweep of {} ({} one, by {by})", m.name(), mode);
    let mm = m.clone();
    begin(b, "dials-sweep", name, &m, cache.dir.clone(), steps, move |b, cx, stop, log| {
        let cfg = b.cfg();
        let m = mm;
        cx.mark("start", "running");
        let mt = meter(b, &m, &cache, eng, stop, log)?;
        if by == "table-keep" {
            table_ranking(&m, &cache, &mt, stop, log)?;
        }
        let out = cache.dir.join("work").join("sweep.gguf");
        let _gone = Gone(out.clone());
        let (start, _) = measure(&cfg, &m, &cache, &s, &out, &mt, stop, log)?;
        cx.mark("start", "done");
        let id = format!("{}-{}", js::now_ms().floor() as u64, &dials::setting_hash(&s)[..6]);
        let file = cache.dir.join("sweeps").join(format!("{id}.json"));
        let mut map = json!({ "id": id, "at": js::num(js::now_ms().floor()), "mode": mode, "by": by, "to": to, "toWords": dials::pick_words(&to), "setting": s, "hash": dials::setting_hash(&s), "start": start, "rows": [], "state": "running" });
        cx.mark("cells", "running");
        let n = cells.len();
        let k0 = js::number(get(&start, "kld"));
        for (i, (cid, label, cs)) in cells.iter().enumerate() {
            cx.label(&format!("{label} ({} of {n})", i + 1));
            let (mut v, _) = measure(&cfg, &m, &cache, cs, &out, &mt, stop, log)?;
            if let Some(k) = get(&v, "kld").and_then(Value::as_f64).filter(|_| k0.is_finite()) {
                v["delta"] = js::num(k - k0);
            }
            v["id"] = json!(cid);
            v["label"] = json!(label);
            map["rows"].as_array_mut().unwrap().push(v);
            write_json(&file, &map).map_err(|e| e.to_string())?;
            cx.progress((i + 1) as f64 / n.max(1) as f64);
        }
        map["state"] = json!("done");
        write_json(&file, &map).map_err(|e| e.to_string())?;
        cx.mark("cells", "done");
        Ok(json!({ "sweep": id, "cells": n }))
    })
}

// ---------------------------------------------------------------- Save as file

/// POST /api/lab/dials/save { model, setting, name }.
pub fn save(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    reply(start_save(b, &body(c)))
}

fn start_save(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let m = dials::model(b, get(bd, "model"))?;
    need_cache(&cfg, &m)?;
    let s = dials::clean_setting(get(bd, "setting"), m.sha.as_deref().unwrap_or(""));
    let p = dials::plan(&cfg, &m, &s, dials::Eng::default());
    if let Some(x) = p.problems.first() {
        return Err(x.clone());
    }
    let hash = dials::setting_hash(&s);
    let given = js::string_or_empty(get(bd, "name"));
    let stem = crate::lab_jobs::slug_of(Some(&json!(if given.trim().is_empty() { format!("{} dials {hash}", m.name()) } else { given })));
    let out = crate::lab::lab_models_dir(&cfg).join(format!("{stem}.gguf"));
    if out.exists() {
        return Err(format!("{} is there already. Give it another name.", js::ps(&out)));
    }
    let steps: Steps = vec![("save".into(), "Write the file".into())];
    let name = format!("Save {} as a file", m.name());
    let mm = m.clone();
    let cache_dir = m.cache(&cfg).map(|c| c.dir).unwrap_or_default();
    begin(b, "dials-save", name, &m, cache_dir, steps, move |_b, cx, stop, _log| {
        cx.mark("save", "running");
        dials::assemble(&mm, &p, &s, &out, true, stop)?;
        cx.mark("save", "done");
        let gb = std::fs::metadata(&out).map(|x| js::round(x.len() as f64 / dials::GB * 100.0) / 100.0).unwrap_or(0.0);
        Ok(json!({ "file": js::ps(&out), "sizeGB": js::num(gb), "hash": hash }))
    })
}
