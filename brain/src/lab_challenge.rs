// The Challenges job (lab-challenge-jobs.js startChallenge and goChallenge; lab-challenges.js mergeScores and
// mergeWobble; lab-gen.js genLine, spread and rankable; lab-bench.js benchBrain; llama-tools.js runTool): the packs a
// person ticked, asked of one brain on a llama-server the Lab starts, then the standard speed test (llama-bench) when
// ticked, the scoreboard file, and the run's report.
//
// Group "lab-jobs", cut-over (POST /api/lab/challenge): the run goes on the Lab's run list as every Lab job does
// (lab_run.rs), every question and answer goes in <lab>/challenges/logs/<run>.jsonl, and the server and llama-bench
// are stopped when the job ends, however it ends.

use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_packs::{own_refusal_asks, read_my_packs, run_my_pack_with, run_pack, PackOpts};
use crate::lab_quiz::{clean_gen, tables, Asker};
use crate::lab_run::{card_check, child_env, dir_log, engine_name, fail, new_run_id, preflight, sha256_file, start_server, Job, Log, Serve};
use crate::lab_view::{run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn pack_ids() -> Vec<String> {
    tables()["challenges"]["packs"].as_array().into_iter().flatten().map(|p| js::string(p.get("id"))).collect()
}

/// PACK_VERSION: each pack's version (1 when it has none).
fn pack_version(id: &str) -> f64 {
    tables()["challenges"]["packs"].as_array().into_iter().flatten().find(|p| p["id"] == json!(id)).map(|p| if truthy(p.get("version")) { js::number(p.get("version")) } else { 1.0 }).unwrap_or(1.0)
}

/// lab-gen.js rankable: the settings every ranked score was made with (temperature 0, thinking off, 8,192 of room).
pub fn rankable(g: &Value) -> bool {
    let x = clean_gen(g);
    js::number(x.get("temperature")) == 0.0 && !truthy(x.get("think")) && js::number(x.get("ctx")) == 8192.0
}

/// lab-gen.js genLine: what a run was asked with.
pub fn gen_line(g: &Value) -> String {
    let x = clean_gen(g);
    let ctx = js::number(x.get("ctx")) as i64;
    let ctx_text = {
        let s = ctx.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    };
    let repeats = js::number(x.get("repeats"));
    let more = if repeats > 1.0 { format!(", {} runs (seed {} and up)", js::num_text(repeats), js::num_text(js::number(x.get("seed")))) } else { String::new() };
    format!("Temperature {}, thinking {}, {ctx_text} tokens of room{more}.", js::num_text(js::number(x.get("temperature"))), if truthy(x.get("think")) { "on" } else { "off" })
}

/// lab-gen.js spread: lowest, highest and the average of repeated scores (numbers only).
pub fn spread(scores: &[Value]) -> Option<Value> {
    let s: Vec<f64> = scores.iter().filter_map(Value::as_f64).collect();
    if s.is_empty() {
        return None;
    }
    let low = s.iter().copied().fold(f64::INFINITY, f64::min);
    let high = s.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some(json!({ "low": js::num(low), "high": js::num(high), "mean": js::num(js::round(s.iter().sum::<f64>() / s.len() as f64)), "runs": s.len() }))
}

/// lab-challenges.js wobbleOf: half the gap between the lowest and highest, rounded up.
pub fn wobble_of(sp: &Value) -> Option<f64> {
    (js::number(sp.get("runs")) > 1.0).then(|| ((js::number(sp.get("high")) - js::number(sp.get("low"))) / 2.0).ceil())
}

fn put_if(o: &mut Map<String, Value>, k: &str, v: Option<&Value>) {
    if let Some(v) = v.filter(|v| truthy(Some(v))) {
        o.insert(k.into(), v.clone());
    }
}

/// What a run adds to a brain's scoreboard file.
pub struct Board<'a> {
    pub name: &'a Value,
    pub brain_id: &'a Value,
    pub sha256: &'a str,
    pub facts: &'a Map<String, Value>,
    pub made_here: bool,
    pub packs: &'a Map<String, Value>,
    pub tps: f64,
    pub prefill: f64,
    pub when: &'a str,
    pub engine: &'a str,
    pub place: &'a str,
    pub bench: Option<&'a Value>,
}

/// lab-challenges.js mergeScores: one row per brain, the newest result per pack kept.
pub fn merge_scores(old: &Value, n: Board) -> Value {
    let f = |k: &str| n.facts.get(k);
    let mut brain = get(old, "brain").and_then(Value::as_object).cloned().unwrap_or_default();
    brain.insert("name".into(), n.name.clone());
    put_if(&mut brain, "id", Some(n.brain_id));
    put_if(&mut brain, "sha256", Some(&json!(n.sha256)));
    put_if(&mut brain, "sizeGB", f("sizeGB"));
    put_if(&mut brain, "quant", f("fileType"));
    put_if(&mut brain, "paramsB", f("paramsB"));
    // activeB only for a brain of experts.
    if truthy(f("experts")) {
        put_if(&mut brain, "activeB", f("activeB"));
    }
    put_if(&mut brain, "experts", f("experts"));
    if n.made_here {
        brain.insert("madeHere".into(), json!(true));
    }
    let mut packs = get(old, "packs").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut out = Map::new();
    out.insert("brain".into(), Value::Object(brain));
    for (id, p) in n.packs {
        let mut e = Map::new();
        e.insert("score".into(), p.get("score").cloned().unwrap_or(Value::Null));
        e.insert("right".into(), p.get("right").cloned().unwrap_or(Value::Null));
        e.insert("of".into(), p.get("of").cloned().unwrap_or(Value::Null));
        e.insert("v".into(), js::num(pack_version(id)));
        put_if(&mut e, "skipped", p.get("skipped"));
        if p.get("seconds").is_some_and(|s| !s.is_null()) {
            e.insert("seconds".into(), p["seconds"].clone());
            e.insert("steps".into(), p.get("steps").cloned().unwrap_or(Value::Null));
        }
        let parts = if truthy(p.get("parts")) { p.get("parts") } else { p.get("quizParts") };
        if truthy(parts) {
            let m: Map<String, Value> = parts.and_then(Value::as_object).into_iter().flatten().map(|(k, x)| (k.clone(), json!({ "score": x.get("score").cloned().unwrap_or(Value::Null), "right": x.get("right").cloned().unwrap_or(Value::Null), "of": x.get("of").cloned().unwrap_or(Value::Null) }))).collect();
            e.insert("parts".into(), Value::Object(m));
        }
        e.insert("when".into(), json!(n.when));
        packs.insert(id.clone(), Value::Object(e));
    }
    out.insert("packs".into(), Value::Object(packs));
    out.insert("when".into(), json!(n.when));
    if !n.engine.is_empty() {
        out.insert("engine".into(), json!(n.engine));
    }
    if !n.place.is_empty() {
        out.insert("where".into(), json!(n.place));
    }
    let mut speed = get(old, "speed").and_then(Value::as_object).cloned().unwrap_or_default();
    if n.tps != 0.0 {
        speed.insert("tps".into(), js::num(n.tps));
    }
    if n.prefill != 0.0 {
        speed.insert("prefillTps".into(), js::num(n.prefill));
    }
    if let Some(b) = n.bench.filter(|b| !b["read"].is_null() || !b["write"].is_null()) {
        let mut s = json!({ "read": b["read"], "write": b["write"], "prompt": b["prompt"], "gen": b["gen"] });
        if truthy(b.get("build")) {
            s["build"] = b["build"].clone();
        }
        s["when"] = json!(n.when);
        speed.insert("bench".into(), s);
    }
    if !speed.is_empty() {
        out.insert("speed".into(), Value::Object(speed));
    }
    if let Some(w) = get(old, "wobble").filter(|w| truthy(Some(w))) {
        out.insert("wobble".into(), w.clone());
    }
    Value::Object(out)
}

/// lab-challenges.js mergeWobble: each pack's ± beside the brain's scores (a wobble run never changes a score).
pub fn merge_wobble(old: &Value, name: &Value, brain_id: &Value, packs: &Map<String, Value>, when: &str) -> Value {
    let mut out = match old {
        Value::Object(m) => m.clone(),
        _ => {
            let mut m = Map::new();
            m.insert("brain".into(), json!({ "name": name }));
            m.insert("packs".into(), json!({}));
            m
        }
    };
    let mut brain = out.get("brain").and_then(Value::as_object).cloned().unwrap_or_default();
    brain.insert("name".into(), name.clone());
    put_if(&mut brain, "id", Some(brain_id));
    out.insert("brain".into(), Value::Object(brain));
    if !out.get("packs").is_some_and(|p| truthy(Some(p))) {
        out.insert("packs".into(), json!({}));
    }
    let mut w = out.get("wobble").and_then(Value::as_object).cloned().unwrap_or_default();
    for (id, sp) in packs {
        if let Some(pm) = wobble_of(sp) {
            w.insert(id.clone(), json!({ "pm": js::num(pm), "runs": sp["runs"], "low": sp["low"], "high": sp["high"], "v": js::num(pack_version(id)), "when": when }));
        }
    }
    out.insert("wobble".into(), Value::Object(w));
    Value::Object(out)
}

// ---------------------------------------------------------------- the standard speed test (lab-bench.js)

/// Lines as llama-tools.js runTool hands them on: split on \r\n, \r or \n, the unfinished last one kept for later.
fn take_lines(part: &mut String) -> Vec<String> {
    let mut lines = vec![];
    let mut cur = String::new();
    let mut it = part.chars().peekable();
    while let Some(ch) = it.next() {
        match ch {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                lines.push(std::mem::take(&mut cur));
            }
            '\n' => lines.push(std::mem::take(&mut cur)),
            x => cur.push(x),
        }
    }
    *part = cur;
    lines
}

/// llama-tools.js runTool: a program to its end in its own folder, what it wrote kept (stdout and stderr apart),
/// each line that isn't blank handed to `on_line` as it comes. Stop ends it. Ok((code, out, err)).
pub fn run_tool_lines(exe: &Path, args: &[String], env: &[(String, String)], stop: &Signal, on_line: &dyn Fn(&str)) -> Result<(Option<i32>, String, String), String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args).env_clear().envs(env.iter().map(|(k, v)| (k, v))).current_dir(exe.parent().unwrap_or(Path::new("."))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::no_data_out::apply(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as Node's windowsHide
    }
    let mut c = cmd.spawn().map_err(|e| crate::runner::spawn_words(&js::ps(exe), &e))?;
    // Each stream on its own thread: (which, text) as it comes, then (which, None) at its end.
    let (tx, rx) = mpsc::channel::<(usize, Option<String>)>();
    let pipe = |r: Option<Box<dyn Read + Send>>, k: usize, tx: mpsc::Sender<(usize, Option<String>)>| {
        std::thread::spawn(move || {
            if let Some(mut r) = r {
                let mut buf = [0u8; 8192];
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let _ = tx.send((k, Some(String::from_utf8_lossy(&buf[..n]).into_owned())));
                }
            }
            let _ = tx.send((k, None));
        })
    };
    let ha = pipe(c.stdout.take().map(|x| Box::new(x) as Box<dyn Read + Send>), 0, tx.clone());
    let hb = pipe(c.stderr.take().map(|x| Box::new(x) as Box<dyn Read + Send>), 1, tx);
    let (mut text, mut part) = ([String::new(), String::new()], [String::new(), String::new()]);
    let caps = [4_000_000usize, 1_000_000];
    let mut open = 2;
    while open > 0 {
        if stop.aborted() {
            let _ = c.kill();
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((k, Some(s))) => {
                if text[k].len() < caps[k] {
                    text[k].push_str(&s);
                }
                part[k].push_str(&s);
                for l in take_lines(&mut part[k]).iter().filter(|l| !js::trim(l).is_empty()) {
                    on_line(l);
                }
            }
            Ok((_, None)) => open -= 1,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = c.wait();
    let _ = ha.join();
    let _ = hb.join();
    for p in &part {
        if !js::trim(p).is_empty() {
            on_line(p);
        }
    }
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    let [o, e] = text;
    Ok((status.ok().and_then(|s| s.code()), o, e))
}

/// lab-bench.js readBench: llama-bench's JSON rows read into { read, write, prompt, gen, build, backend }.
pub fn read_bench(text: &str) -> Option<Value> {
    let (i, j) = (text.find('[')?, text.rfind(']')?);
    if j < i {
        return None;
    }
    let rows: Value = serde_json::from_str(&text[i..=j]).ok()?;
    let rows = rows.as_array().filter(|r| !r.is_empty())?;
    let n = |r: &Value, k: &str| js::number(r.get(k));
    let pos = |x: f64| x > 0.0;
    let pp = rows.iter().find(|r| pos(n(r, "n_prompt")) && !(n(r, "n_gen") != 0.0 && !n(r, "n_gen").is_nan()));
    let tg = rows.iter().find(|r| pos(n(r, "n_gen")) && !(n(r, "n_prompt") != 0.0 && !n(r, "n_prompt").is_nan()));
    if pp.is_none() && tg.is_none() {
        return None;
    }
    let r1 = |x: f64| js::num(js::round(x * 10.0) / 10.0);
    let any = pp.or(tg).unwrap();
    let pick = |a: &str, b: &str, max: usize| {
        let v = if truthy(any.get(a)) { any.get(a) } else { any.get(b) };
        json!(js::slice(&js::string_or_empty(v), max))
    };
    Some(json!({
        "read": pp.map(|r| r1(n(r, "avg_ts"))).unwrap_or(Value::Null),
        "write": tg.map(|r| r1(n(r, "avg_ts"))).unwrap_or(Value::Null),
        "prompt": pp.map(|r| js::num(n(r, "n_prompt"))).unwrap_or(Value::Null),
        "gen": tg.map(|r| js::num(n(r, "n_gen"))).unwrap_or(Value::Null),
        "build": pick("build_number", "build_commit", 20),
        "backend": pick("backends", "backend", 40),
    }))
}

/// lab-bench.js benchLine: "Standard speed (llama-bench): reads 1,234 and writes 87.5 words a second (pp512 / tg128)".
pub fn bench_line(b: &Value) -> String {
    if b["read"].is_null() && b["write"].is_null() {
        return String::new();
    }
    let n = |x: &Value| {
        let f = js::number(Some(x));
        let whole = f.trunc() as i64;
        let s = whole.abs().to_string();
        let mut g = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                g.push(',');
            }
            g.push(c);
        }
        let frac = js::num_text(f).split_once('.').map(|(_, d)| format!(".{}", &d[..d.len().min(3)])).unwrap_or_default();
        format!("{}{g}{frac}", if f < 0.0 { "-" } else { "" })
    };
    let mut parts = vec![];
    if !b["read"].is_null() {
        parts.push(format!("reads {}", n(&b["read"])));
    }
    if !b["write"].is_null() {
        parts.push(format!("writes {}", n(&b["write"])));
    }
    let bench = &tables()["bench"];
    let mut tag = vec![];
    if !b["read"].is_null() {
        tag.push(format!("pp{}", js::string(Some(if truthy(b.get("prompt")) { &b["prompt"] } else { &bench["prompt"] }))));
    }
    if !b["write"].is_null() {
        tag.push(format!("tg{}", js::string(Some(if truthy(b.get("gen")) { &b["gen"] } else { &bench["gen"] }))));
    }
    format!("Standard speed (llama-bench): {} words a second ({})", parts.join(" and "), tag.join(" / "))
}

/// lab-bench.js benchBrain: llama-bench on one brain (the card, a 1 GB margin). { ok: true, ...readBench } or
/// { ok: false, error }.
pub fn bench_brain(exe: &Path, gguf: &str, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Value, String> {
    let b = &tables()["bench"];
    let s = |k: &str| js::string(b.get(k));
    let args: Vec<String> = ["-m", gguf, "-p", &s("prompt"), "-n", &s("gen"), "-r", &s("repeats"), "-o", "json", "-fitt", &s("marginMiB")].iter().map(|x| x.to_string()).collect();
    let on_line = |l: &str| {
        if crate::agent::jsre::test(r"benchmark \d+\/\d+", "", l) {
            log(&format!("bench: {}", js::slice(js::trim(l), 200)));
        }
    };
    let (code, out, err) = run_tool_lines(exe, &args, env, stop, &on_line)?;
    match read_bench(&out) {
        Some(mut r) if code == Some(0) => {
            let mut o = json!({ "ok": true });
            for (k, v) in r.as_object_mut().into_iter().flatten() {
                o[k.as_str()] = v.clone();
            }
            Ok(o)
        }
        _ => {
            let last = js::trim(&err).split(['\r', '\n']).rfind(|l| !l.is_empty()).unwrap_or("").to_string();
            let tail = if last.is_empty() { String::new() } else { format!(" ({})", js::slice(&last, 200)) };
            Ok(json!({ "ok": false, "error": format!("The speed test didn't finish{tail}.") }))
        }
    }
}

// ---------------------------------------------------------------- POST /api/lab/challenge

/// POST /api/lab/challenge { challenge, unload }: answers { started: <run> }, or { needUnload, names }.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let ch = get(&bd, "challenge").cloned().unwrap_or(Value::Null);
    match start_challenge(b, &ch, get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_challenge(b: &Brain, c: &Value, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    // `c = {}` stands in for undefined only; null has no fields.
    if c.is_null() {
        return Err("Cannot read properties of null (reading 'from')".into());
    }
    let from = if truthy(c.get("from")) { js::string(c.get("from")) } else { String::new() };
    let brain = crate::lab::lab_brains(&cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == from).ok_or("Pick a brain to challenge.")?;
    let mut mine = read_my_packs(&lab_dir(&cfg));
    // The held-out jobs run like your own packs, with their rounds of their own.
    let held = crate::lab_quality::held_out_pack(&lab_dir(&cfg));
    let wants_held = js::concat_list(c.get("packs").filter(|v| truthy(Some(v)))).iter().any(|x| x.as_str() == Some(crate::lab_quality::HELD_OUT));
    if wants_held {
        match &held {
            None => return Err("The held-out jobs aren't here yet. They come from the Models project; until they're imported, untick Held-out jobs.".into()),
            Some(h) if js::number(h.get("count")) == 0.0 => return Err("None of the held-out jobs can be scored yet: their checks come from the Models project. Untick Held-out jobs for now.".into()),
            Some(h) => mine.push(h.clone()),
        }
    }
    let known = pack_ids();
    let mut packs: Vec<String> = vec![];
    for id in js::concat_list(c.get("packs").filter(|v| truthy(Some(v)))) {
        // `.filter((id) => PACK_IDS.includes(id) || ...)`: strict, so only text ids count.
        let Some(id) = id.as_str() else { continue };
        if (known.iter().any(|k| k == id) || mine.iter().any(|m| m["id"] == json!(id))) && !packs.iter().any(|p| p == id) {
            packs.push(id.to_string());
        }
    }
    if packs.is_empty() {
        return Err("Tick at least one challenge.".into());
    }
    // Run with and without lookup (Lightsmith's own, library.rs): each of your own packs runs a second time with the
    // lookup tool, as "<id>+lookup". That pass is a knowledge system test, never the model's own score.
    let lookup_both = c.get("lookup") == Some(&json!("both"));
    if lookup_both {
        let mut with = Vec::new();
        for p in &packs {
            with.push(p.clone());
            if let Some(my) = mine.iter().find(|m| m["id"] == json!(p)).cloned() {
                let twin = format!("{p}+lookup");
                let mut t = my;
                t["id"] = json!(twin);
                t["title"] = json!(format!("{} (knowledge system test: lookup on)", js::string(t.get("title"))));
                t["lookup"] = json!(true);
                mine.push(t);
                with.push(twin);
            }
        }
        packs = with;
    }
    let mut gen = clean_gen(if truthy(c.get("gen")) { &c["gen"] } else { &Value::Null });
    let wobble = c.get("wobble") == Some(&json!(true));
    if wobble {
        let w = &tables()["wobble"];
        let mut g = gen.clone();
        g["repeats"] = js::num(js::number(w.get("runs")).max(js::number(gen.get("repeats"))));
        if !truthy(gen.get("temperature")) {
            g["temperature"] = w["temperature"].clone();
        }
        gen = clean_gen(&g);
    }
    let server = tool(&cfg, &b.machine, "llama-server");
    if !server.found {
        return Err(format!("{} isn't in Bob's engine folder. Settings, Engines, Bob's own engine has it.", crate::lab_plans::basename(&js::ps(&server.path))));
    }
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let bench = c.get("bench") == Some(&json!(true));
    let (bench_here, bench_exe) = crate::lab_pages::find_tool(&cfg, &b.machine, "bench");
    if bench && !bench_here {
        return Err("The standard speed test (llama-bench) isn't here. It comes with the built-in engine and with Brain Engine (Settings > Engines). Untick it, or get one of them again.".into());
    }
    let title = |id: &str| -> Value {
        tables()["challenges"]["packs"].as_array().into_iter().flatten().chain(mine.iter()).find(|p| p["id"] == json!(id)).map(|p| p["title"].clone()).unwrap_or(Value::Null)
    };
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let mut steps = vec![json!({ "id": "serve", "label": format!("Start {}", js::string(brain.get("name"))), "state": "waiting" })];
    steps.extend(packs.iter().map(|p| json!({ "id": p, "label": title(p), "state": "waiting" })));
    if bench {
        steps.push(json!({ "id": "bench", "label": "The standard speed test (llama-bench)", "state": "waiting" }));
    }
    let mut run = json!({
        "id": id, "kind": "challenge", "name": format!("Challenges for {}", js::string(brain.get("name"))), "from": brain["id"], "fromName": brain["name"],
        "packs": packs, "gen": gen, "bench": bench,
    });
    if wobble {
        run["wobble"] = json!(true);
    }
    if lookup_both {
        run["lookup"] = json!("both");
    }
    run["state"] = json!("running");
    run["at"] = js::num(now);
    run["steps"] = Value::Array(steps);
    run["progress"] = json!(0);
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "challenge".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    let name = js::string(run.get("name"));
    std::thread::Builder::new()
        .name("lab-challenge".into())
        .spawn(move || {
            let _end = crate::lab_run::JobEnd::new(twin.twin(), rid.clone());
            go(&twin, &rid, &name, brain, packs, gen, mine, bench.then_some(bench_exe), &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// goChallenge.
#[allow(clippy::too_many_arguments)]
fn go(b: &Brain, id: &str, name: &str, brain: Value, packs: Vec<String>, gen: Value, mine: Vec<Value>, bench_exe: Option<PathBuf>, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let dir = lab_dir(&cfg).join("challenges");
    let log_fn = dir_log(dir.clone());
    let log: Log = &log_fn;
    let set = |i: usize, state: &str| {
        lab.tell(b, &cfg, id, |r| {
            r["steps"][i]["state"] = json!(state);
            r["step"] = r["steps"][i]["id"].clone();
            r["stepLabel"] = r["steps"][i]["label"].clone();
        });
    };
    let mut srv: Option<crate::lab_run::Server> = None;
    let res = (|| -> Result<(), String> {
        set(0, "running");
        let gguf = js::string(brain.get("gguf"));
        let env = child_env(b);
        let exe = tool(&cfg, &b.machine, "llama-server").path;
        let ctx = js::number(gen.get("ctx")) as u64;
        srv = Some(start_server(&exe, &gguf, Serve { ctx: Some(ctx), ..Serve::default() }, &env, stop, log)?);
        let (port, place) = {
            let s = srv.as_ref().unwrap();
            (s.port, s.place)
        };
        set(0, "done");
        let hold_asks = if packs.iter().any(|p| p == "guard") {
            let dirs: Vec<PathBuf> = crate::lab::lesson_sets(&cfg).iter().map(|x| Path::new(&js::string(x.get("file"))).parent().map(Path::to_path_buf).unwrap_or_default()).collect();
            own_refusal_asks(&dirs)
        } else {
            vec![]
        };
        let log_file = dir.join("logs").join(format!("{id}.jsonl"));
        let _ = std::fs::create_dir_all(log_file.parent().unwrap_or(&dir)).and_then(|_| std::fs::write(&log_file, ""));
        let mut runs: Vec<(String, Vec<Value>)> = vec![];
        let mut last = Instant::now() - Duration::from_secs(10);
        let repeats = js::number(gen.get("repeats")) as usize;
        // The held-out jobs always run their own rounds (at least three), at the wobble's temperature when the run's
        // is 0, so the swing between rounds means something.
        let held = crate::lab_quality::HELD_OUT;
        let rounds_of = |pid: &str| if pid == held { repeats.max(crate::lab_quality::HELD_OUT_ROUNDS) } else { repeats };
        let held_gen = {
            let mut g = gen.clone();
            if !truthy(gen.get("temperature")) {
                g["temperature"] = tables()["wobble"]["temperature"].clone();
            }
            g
        };
        let most = packs.iter().map(|p| rounds_of(p)).max().unwrap_or(repeats);
        let total: f64 = packs.iter().map(|p| rounds_of(p) as f64).sum();
        let mut k = 0.0f64;
        for rep in 0..most {
            for (i, pid) in packs.iter().enumerate() {
                let rounds = rounds_of(pid);
                if rep >= rounds {
                    continue;
                }
                let kk = k;
                k += 1.0;
                set(i + 1, "running");
                if rounds > 1 {
                    lab.tell(b, &cfg, id, |r| r["stepLabel"] = json!(format!("{} (run {} of {rounds})", js::string(r["steps"][i + 1].get("label")), rep + 1)));
                }
                let mut item_log = |x: Value| {
                    let mut o = Map::new();
                    o.insert("pack".into(), json!(pid));
                    o.insert("run".into(), json!(rep + 1));
                    for (key, v) in x.as_object().into_iter().flatten() {
                        o.insert(key.clone(), v.clone());
                    }
                    o.insert("q".into(), json!(js::slice(&js::string_or_empty(x.get("q")), 4000)));
                    o.insert("answer".into(), json!(js::slice(&js::string_or_empty(x.get("answer")), 4000)));
                    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&log_file) {
                        let _ = writeln!(f, "{}", Value::Object(o));
                    }
                };
                let mut on_step = |d: usize, t: usize| {
                    let p = js::round(100.0 * (kk + d as f64 / t as f64) / total);
                    let r = lab.update(&cfg, id, |r| r["progress"] = js::num(p));
                    if last.elapsed() > Duration::from_secs(2) {
                        last = Instant::now();
                        lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
                    }
                };
                let a = Asker { port, stop, gen: Some(if pid == held { &held_gen } else { &gen }), repeat: rep as u64 };
                let lib = crate::library::dir(&b.home);
                let plugins = crate::knowledge::shelf(&crate::knowledge::plugins_dir(&b.home));
                let none = crate::knowledge::Shelf::default();
                // The library's packs that are ticked on, and plugin facts; never your chats.
                let look = |q: &str| crate::knowledge::tool_answer(&plugins, &none, &crate::library_embed::search(&lib, &cfg, q, 5), q);
                let res = match mine.iter().find(|m| m["id"] == json!(pid)) {
                    Some(my) => run_my_pack_with(&a, my, (my["lookup"] == json!(true)).then_some(&look as &dyn Fn(&str) -> String), &mut on_step, &mut item_log)?,
                    None => run_pack(&a, pid, PackOpts { on_step: &mut on_step, log: &mut item_log, hold_asks: &hold_asks })?,
                };
                match runs.iter_mut().find(|x| x.0 == *pid) {
                    Some(x) => x.1.push(res),
                    None => runs.push((pid.clone(), vec![res])),
                }
                set(i + 1, "done");
            }
        }
        // Straight facts: after any of its packs, the sourced lesson sets are ready for Teach it (written once, never
        // over the person's own).
        let facts_t = &tables()["facts"];
        if packs.iter().any(|p| facts_t["ids"].as_array().is_some_and(|l| l.contains(&json!(p)))) {
            for s in facts_t["sets"].as_array().into_iter().flatten() {
                let d = lab_dir(&cfg).join("lessons").join(js::string(s.get("set")));
                if !js::exists(&d.join("lessons.jsonl")) {
                    if let Err(e) = write_fact_lessons(&d, s) {
                        log(&format!("straight facts lessons: {e}"));
                        break;
                    }
                }
            }
        }
        let mut bench: Option<Value> = None;
        if let Some(exe) = &bench_exe {
            if let Some(s) = srv.as_mut() {
                s.stop();
            }
            let bi = lab.runs(&cfg).iter().find(|r| r["id"] == json!(id)).and_then(|r| r["steps"].as_array().and_then(|s| s.iter().position(|x| x["id"] == json!("bench")))).unwrap_or(0);
            set(bi, "running");
            let r = bench_brain(exe, &gguf, &env, stop, log)?;
            if stop.aborted() {
                return Err(STOPPED.into());
            }
            let ok = r["ok"] == json!(true);
            set(bi, if ok { "done" } else { "failed" });
            if !ok {
                log(&format!("bench: {}", js::string(r.get("error"))));
            }
            bench = Some(r);
        }
        let mut results: Vec<(String, Value)> = vec![];
        for pid in &packs {
            let all = &runs.iter().find(|x| x.0 == *pid).unwrap().1;
            let last_run = all.last().cloned().unwrap_or(Value::Null);
            let sp = if all.len() > 1 { spread(&all.iter().map(|x| x["score"].clone()).collect::<Vec<_>>()) } else { None };
            let r = match sp {
                Some(sp) => {
                    let mut r = last_run;
                    r["score"] = sp["mean"].clone();
                    r["spread"] = sp;
                    r
                }
                None => last_run,
            };
            results.push((pid.clone(), r));
        }
        let facts = crate::lab_view::inspect(&brain).ok().flatten().unwrap_or_default();
        // fingerprint(...).catch(() => ''): Stop here leaves the checksum empty and the job goes on.
        let sha = sha256_file(Path::new(&gguf), stop).unwrap_or_default();
        let speeds: Vec<f64> = results.iter().map(|x| js::number(x.1.get("tps"))).filter(|x| *x != 0.0 && !x.is_nan()).collect();
        let tps = if speeds.is_empty() { 0.0 } else { js::round(10.0 * speeds.iter().sum::<f64>() / speeds.len() as f64) / 10.0 };
        let reads: Vec<f64> = results.iter().map(|x| js::number(x.1.get("prefillTps"))).filter(|x| *x != 0.0 && !x.is_nan()).collect();
        let prefill = if reads.is_empty() { 0.0 } else { js::round(reads.iter().sum::<f64>() / reads.len() as f64) };
        let file = lab_dir(&cfg).join("scores").join(format!("{}.json", slug_of(brain.get("name"))));
        let ranked = rankable(&gen);
        let ids = pack_ids();
        let board: Map<String, Value> = results.iter().filter(|x| ids.contains(&x.0)).map(|x| (x.0.clone(), x.1.clone())).collect();
        let when = js::slice(&js::iso_time(js::now_ms().floor()), 10);
        let read_old = || js::read_json_strict(&file).unwrap_or(Value::Null);
        if ranked && !board.is_empty() {
            let engine = engine_name(&cfg, &b.machine);
            let good = bench.as_ref().filter(|x| x["ok"] == json!(true));
            let v = merge_scores(&read_old(), Board { name: &brain["name"], brain_id: &brain["id"], sha256: &sha, facts: &facts, made_here: truthy(brain.get("madeInLab")), packs: &board, tps, prefill, when: &when, engine, place, bench: good });
            write_json(&file, &v).map_err(|e| e.to_string())?;
        }
        let wobbled: Map<String, Value> = results.iter().filter(|x| ids.contains(&x.0) && js::number(js::at(&x.1, &["spread", "runs"])) > 1.0).map(|x| (x.0.clone(), x.1["spread"].clone())).collect();
        let is_wobble = lab.runs(&cfg).iter().find(|r| r["id"] == json!(id)).is_some_and(|r| truthy(r.get("wobble")));
        if !wobbled.is_empty() && is_wobble {
            let v = merge_wobble(&read_old(), &brain["name"], &brain["id"], &wobbled, &when);
            write_json(&file, &v).map_err(|e| e.to_string())?;
        }
        let title_of = |pid: &str| -> Value {
            tables()["challenges"]["packs"].as_array().into_iter().flatten().chain(mine.iter()).find(|p| p["id"] == json!(pid)).map(|p| p["title"].clone()).filter(|t| truthy(Some(t))).unwrap_or(json!(pid))
        };
        let challenges: Vec<Value> = results
            .iter()
            .map(|(pid, x)| {
                let mut o = json!({ "id": pid, "title": title_of(pid), "score": x.get("score").cloned().unwrap_or(Value::Null), "right": x.get("right").cloned().unwrap_or(Value::Null), "of": x.get("of").cloned().unwrap_or(Value::Null), "skipped": if truthy(x.get("skipped")) { x["skipped"].clone() } else { json!("") } });
                if truthy(x.get("parts")) {
                    o["parts"] = x["parts"].clone();
                }
                if truthy(x.get("groups")) {
                    o["groups"] = x["groups"].clone();
                }
                if truthy(x.get("spread")) {
                    o["spread"] = x["spread"].clone();
                    o["wobble"] = wobble_of(&x["spread"]).map(js::num).unwrap_or(Value::Null);
                }
                if truthy(x.get("note")) {
                    o["note"] = x["note"].clone();
                }
                if pid == crate::lab_quality::HELD_OUT {
                    let all = &runs.iter().find(|r| r.0 == *pid).unwrap().1;
                    let scores: Vec<f64> = all.iter().filter_map(|r| r["score"].as_f64()).collect();
                    o["swing"] = crate::lab_quality::swing(&scores).unwrap_or(Value::Null);
                }
                o
            })
            .collect();
        let mut report = json!({ "challenges": challenges, "tps": js::num(tps), "settings": gen_line(&gen), "ranked": ranked, "hasLog": js::exists(&log_file) });
        if let Some(bn) = &bench {
            report["bench"] = if bn["ok"] == json!(true) { json!({ "read": bn["read"], "write": bn["write"], "prompt": bn["prompt"], "gen": bn["gen"], "line": bench_line(bn) }) } else { json!({ "error": bn["error"] }) };
        }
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
            // The server goes first, so nothing it started outlives the job's last word.
            drop(srv.take());
            lab.end(id);
            lab.broadcast(b, json!({ "type": "lab-done", "name": name, "ok": true }));
        }
        Err(e) => {
            // The server is stopped before the page hears of it (Node's finally runs after its catch).
            drop(srv.take());
            fail(b, (id, name), &e, stop, "You stopped it. Nothing was added to the scoreboard.", log);
        }
    }
    drop(srv);
}

/// lab-facts.js writeFactLessons: a Straight facts lesson set, in the shape the lesson writer makes.
fn write_fact_lessons(dir: &Path, s: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let lines: Vec<String> = s["rows"].as_array().into_iter().flatten().map(Value::to_string).collect();
    std::fs::write(dir.join("lessons.jsonl"), lines.join("\n") + "\n")?;
    std::fs::write(dir.join("toolsets.json"), "{}")?;
    std::fs::write(dir.join("write.json"), json!({ "name": s["name"], "skills": ["straight facts"], "count": lines.len(), "done": true, "teacherName": "Bob", "builtIn": true }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gen_lines_and_spreads() {
        assert_eq!(gen_line(&json!({})), "Temperature 0, thinking off, 8,192 tokens of room.");
        assert_eq!(gen_line(&json!({ "temperature": 0.7, "repeats": 3, "ctx": 16384 })), "Temperature 0.7, thinking off, 16,384 tokens of room, 3 runs (seed 42 and up).");
        assert_eq!(spread(&[json!(50), json!(61), Value::Null, json!(70)]), Some(json!({ "low": 50, "high": 70, "mean": 60, "runs": 3 })));
        assert_eq!(wobble_of(&json!({ "low": 50, "high": 61, "runs": 2 })), Some(6.0));
        assert!(rankable(&json!({})) && !rankable(&json!({ "temperature": 0.7 })) && !rankable(&json!({ "ctx": 4096 })));
    }

    #[test]
    fn bench_rows_and_line() {
        let text = "noise\n[{\"n_prompt\":512,\"n_gen\":0,\"avg_ts\":1234.56,\"build_number\":5000,\"backends\":\"CUDA\"},{\"n_prompt\":0,\"n_gen\":128,\"avg_ts\":87.54}]\n";
        let b = read_bench(text).unwrap();
        assert_eq!(b, json!({ "read": 1234.6, "write": 87.5, "prompt": 512, "gen": 128, "build": "5000", "backend": "CUDA" }));
        assert_eq!(bench_line(&b), "Standard speed (llama-bench): reads 1,234.6 and writes 87.5 words a second (pp512 / tg128)");
        assert_eq!(read_bench("no rows"), None);
    }

    #[test]
    fn scores_merge_as_node() {
        let old = json!({ "brain": { "name": "Old", "extra": 1 }, "packs": { "sums": { "score": 10 } }, "wobble": { "sums": { "pm": 2 } }, "speed": { "tps": 5 } });
        let facts: Map<String, Value> = json!({ "sizeGB": 4.2, "fileType": "Q4_K_M", "paramsB": 7.6, "activeB": 7.6, "experts": 0 }).as_object().unwrap().clone();
        let packs: Map<String, Value> = json!({ "quiz": { "score": 80, "right": 8, "of": 10, "quizParts": { "general": { "score": 90, "right": 9, "of": 10, "x": 1 } } } }).as_object().unwrap().clone();
        let v = merge_scores(&old, Board { name: &json!("New"), brain_id: &json!("b1"), sha256: "", facts: &facts, made_here: false, packs: &packs, tps: 12.5, prefill: 0.0, when: "2026-12-03", engine: "llama.cpp", place: "card", bench: None });
        assert_eq!(
            v,
            json!({ "brain": { "name": "New", "extra": 1, "id": "b1", "sizeGB": 4.2, "quant": "Q4_K_M", "paramsB": 7.6 }, "packs": { "sums": { "score": 10 }, "quiz": { "score": 80, "right": 8, "of": 10, "v": 2, "parts": { "general": { "score": 90, "right": 9, "of": 10 } }, "when": "2026-12-03" } }, "when": "2026-12-03", "engine": "llama.cpp", "where": "card", "speed": { "tps": 12.5 }, "wobble": { "sums": { "pm": 2 } } })
        );
        let w = merge_wobble(&Value::Null, &json!("B"), &json!(""), json!({ "sums": { "low": 40, "high": 47, "runs": 3 } }).as_object().unwrap(), "2026-12-03");
        assert_eq!(w, json!({ "brain": { "name": "B" }, "packs": {}, "wobble": { "sums": { "pm": 4, "runs": 3, "low": 40, "high": 47, "v": 1, "when": "2026-12-03" } } }));
    }
}
