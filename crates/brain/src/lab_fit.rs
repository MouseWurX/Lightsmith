// Fit a big model (Bob's src/moe-fit.js, moe-fit-build.js, moe-fit-worker.js; handoffs issue 33): run a model made of
// experts that is too big for this computer.
//
// Where the experts go (lossless, the words don't change):
//   card      the whole model fits on the card
//   card+ram  the busiest experts on the card, the rest in memory
//   drive     neither is enough: cold experts are read straight from the drive when picked
// Rerouting (lossy) lets an expert that is already loaded stand in for one that isn't. In daily use it stays behind
// Turbo; the job here tests it off and on and shows the difference.
//
// The job, each step saved as it ends so Resume carries on from the step that was going:
//   A        rerouting off
//   B        rerouting on: speed, right answers, the same words as A
//   count    B again with the engine's log of who stood in for whom
//   capture  with llama-act-dump beside the engine: what each expert really reads (without it, made-up inputs)
//   heal     on the processor (lab_fit_heal.rs): the adapter, in <lab>/adapters/
//   C        rerouting on with the adapter
//   D        rerouting off with the adapter: does it change the model when nothing is rerouted?
// No answer has a length limit: a loop guard and a stall watch (no new word for 3 minutes) stop a stuck one.
//
// A model's adapter and its "read cold experts from the drive" pick are kept in <lab>/adapters.json, as Bob keeps them,
// and used when the model loads for chat (`launch`, called by engine/args.rs).
//
// Differences from Bob, on purpose: a job is a Lab run (Overview, Stop, one at a time); it asks before unloading the
// chat model; the adapter's strength is written into its file (lab_fit_heal::set_scale) because the engine's flag for
// it differs between builds and can't take a Windows path.
//
// GET /api/lab/fit; POST /api/lab/fit/{check,start,resume,adapter,stream}.

use crate::engine::extras::{card_gb, COND_CACHE_MIB};
use crate::js::{self, get};
use crate::lab::{lab_brains, lab_dir, lab_on};
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_fit_heal::{self as heal, Opts, Pairs};
use crate::lab_gguf::{read_gguf, round1};
use crate::lab_jobs::write_json;
use crate::lab_play::{run_job, stream_words, Ctx, Spec};
use crate::lab_run::{card_check, child_env, command, dir_log, pipe_into, start_server, stop_child, Log, Serve};
use crate::lab_view::{engine_name_of, tool};
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const CTX: u64 = 16384;
const STALL: Duration = Duration::from_secs(180);
const LOAD_SECS: u64 = 900;
/// Cold experts from the drive, with memory kept free so the system never runs short.
const STREAM_ENV: [(&str, &str); 2] = [("LLAMA_MOE_DRIVE", "1"), ("LLAMA_MOE_RAM_FLOOR_MIB", "512")];

/// (id, what it shows, rerouting, the adapter)
const ARMS: [(&str, &str, bool, bool); 4] = [("A", "Rerouting off", false, false), ("B", "Rerouting on", true, false), ("C", "Rerouting on, healed", true, true), ("D", "Rerouting off, healed", false, true)];
const STEPS: [(&str, &str); 7] = [("A", "Test with rerouting off"), ("B", "Test with rerouting on"), ("count", "Count the stand-ins"), ("capture", "Read what each expert sees"), ("heal", "Heal on the processor"), ("C", "Test healed, rerouting on"), ("D", "Test healed, rerouting off")];

/// Short jobs with one right answer: (id, the question, what a right answer matches). Nobody's chats go in.
const PROMPTS: [(&str, &str, &str); 8] = [
    ("sum", "What is 17 times 23? Answer with the number only.", r"\b391\b"),
    ("code", "Write a JavaScript function isPrime(n) that returns true when n is a prime number. Only the code, in one code block.", r"function\s+isPrime|isPrime\s*="),
    ("fact", "Which planet is closest to the Sun? One word.", "mercury"),
    ("json", "Give a JSON object with the keys \"name\" (the string \"Ada\") and \"legs\" (the number 2). Only the JSON.", r#""name"\s*:\s*"Ada"(?s:.*)"legs"\s*:\s*2|"legs"\s*:\s*2(?s:.*)"name"\s*:\s*"Ada""#),
    ("order", "Sort these words in alphabetical order, comma separated: pear, apple, fig, banana.", r"apple,\s*banana,\s*fig,\s*pear"),
    ("logic", "Tom is taller than Ann. Ann is taller than Sue. Who is the shortest? One word.", r"\bsue\b"),
    ("unit", "How many minutes are in 3.5 hours? Number only.", r"\b210\b"),
    ("explain", "In two sentences, explain what a hash map is.", "key"),
];

// ---------------------------------------------------------------- the plan

/// A split model's files (name-00001-of-00003.gguf), or the one file.
fn parts(gguf: &str) -> Vec<PathBuf> {
    let re = Regex::new(r"(?i)^(.*-)\d{5}-of-(\d{5})\.gguf$").unwrap();
    let Some(m) = re.captures(gguf) else { return vec![gguf.into()] };
    let n: usize = m[2].parse().unwrap_or(1);
    (1..=n).map(|i| PathBuf::from(format!("{}{i:05}-of-{}.gguf", &m[1], &m[2]))).filter(|p| p.exists()).collect()
}

/// What a model is, from its files.
#[derive(Clone, Debug, Default, PartialEq)]
struct Size {
    experts: f64,
    /// The bytes that must be loaded.
    body: f64,
    /// A look-up table over 2 GB that isn't experts (Qwen 4's phrase table): read from the drive as needed.
    table: f64,
}

fn size_of(files: &[PathBuf]) -> Result<Size, String> {
    let mut s = Size::default();
    for f in files {
        let g = read_gguf(f)?;
        if s.experts == 0.0 {
            let arch = js::string_or_empty(g.meta.get("general.architecture"));
            s.experts = Some(js::number(g.meta.get(&format!("{arch}.expert_count")))).filter(|n| n.is_finite()).unwrap_or(0.0);
        }
        for t in &g.tensors {
            if !t.name.contains("_exps.") && t.bytes > 2.0 * GIB { s.table += t.bytes } else { s.body += t.bytes }
        }
    }
    Ok(s)
}

/// Where the experts go on a computer with this card and memory (bytes). 15% of the memory, at least 4 GB, is kept for
/// everything else.
fn fit_plan(s: &Size, card: f64, ram: f64) -> Value {
    let room_card = 0.9 * card;
    let room = room_card + (ram - (0.15 * ram).max(4.0 * GIB)).max(0.0);
    let gb = |b: f64| js::num_text(round1(b / GIB));
    let (body, all) = (gb(s.body), gb(room));
    let (at, why) = if s.experts < 1.0 {
        ("none", "This model isn't made of experts, so there is nothing to stream or reroute.".to_string())
    } else if s.body <= room_card {
        ("card", format!("It fits on the card ({body} of {} GB), so every expert is already loaded.", gb(card)))
    } else if s.body <= room {
        ("card+ram", format!("It fits on the card and in memory together ({body} GB in {all} GB of room): the busiest experts sit on the card and the rest in memory. Nothing comes from the drive."))
    } else {
        ("drive", format!("It is bigger than the card and memory together ({body} GB, {all} GB of room): the busiest experts stay loaded and the rest are read from the drive when picked."))
    };
    json!({ "where": at, "why": why, "bodyGB": js::num(round1(s.body / GIB)), "roomGB": js::num(round1(room / GIB)), "tableGB": js::num(round1(s.table / GIB)), "ramGB": js::num(round1(ram / GIB)) })
}

fn minutes(at: &str) -> u64 {
    match at { "card" => 8, "drive" => 150, _ => 90 }
}

struct Look {
    brain: Value,
    plan: Value,
    problems: Vec<String>,
}

fn look(b: &Brain, cfg: &Value, bd: &Value) -> Look {
    let want = js::string_or_empty(get(bd, "brain"));
    let brain = lab_brains(cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == want).unwrap_or(Value::Null);
    let mut problems = vec![];
    let mut plan = Value::Null;
    let card = card_gb(cfg);
    let server = tool(cfg, &b.machine, "llama-server");
    if !server.found {
        problems.push("The Lab's engine (llama-server) isn't here. Get it in Settings, Engines.".into());
    } else if engine_name_of(cfg, server.path.parent().unwrap_or(Path::new(""))) != "Brain Engine" {
        problems.push("This needs Lamplight as the Lab's engine: llama.cpp has no expert cache or rerouting. Pick it in the Lab's settings.".into());
    }
    if card <= 0.0 {
        problems.push("This computer's graphics card isn't known yet. Set its memory in Settings, Models.".into());
    }
    let Some(ram) = b.machine.total_mem.filter(|m| *m > 0) else {
        problems.push("This computer's memory couldn't be read.".into());
        return Look { brain, plan, problems };
    };
    if brain.is_null() {
        problems.push(if want.is_empty() { "Pick a model.".into() } else { "That model isn't on this computer any more.".to_string() });
    } else {
        match size_of(&parts(&js::string_or_empty(brain.get("gguf")))) {
            Ok(s) => {
                plan = fit_plan(&s, card * GIB, ram as f64);
                if plan["where"] == "none" {
                    problems.push(js::string(plan.get("why")));
                }
            }
            Err(e) => problems.push(format!("{} couldn't be read: {e}", js::string(brain.get("name")))),
        }
    }
    Look { brain, plan, problems }
}

// ---------------------------------------------------------------- the adapter slot, and the drive pick

fn picks_file(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("adapters.json")
}
fn picks(cfg: &Value) -> Map<String, Value> {
    js::read_json(&picks_file(cfg)).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}
fn adapters_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("adapters")
}
fn streams(p: &Map<String, Value>, model: &str) -> bool {
    p.get(&format!("stream:{model}")) == Some(&json!(true))
}

/// A model's file name without its part number and ending, as adapters are named after it.
fn stem(gguf: &str) -> String {
    let n = crate::lab_plans::basename(gguf).to_lowercase();
    Regex::new(r"(-\d{5}-of-\d{5})?\.gguf$").unwrap().replace(&n, "").into_owned()
}

/// The adapters made for a model, newest first, the one in use, and whether its cold experts come from the drive.
fn slot(cfg: &Value, id: &str, gguf: &str) -> Value {
    let (p, start) = (picks(cfg), format!("{}.heal-", stem(gguf)));
    let mut list: Vec<(f64, Value)> = std::fs::read_dir(adapters_dir(cfg)).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let m = e.metadata().ok().filter(|_| name.starts_with(&start) && name.ends_with(".gguf"))?;
        let about = js::read_json(&e.path().with_extension("json")).unwrap_or(json!({}));
        let made = js::number(about.get("at"));
        Some((made, json!({ "file": js::ps(&e.path()), "name": name, "mb": js::num(round1(m.len() as f64 / 1048576.0)), "made": about["at"], "layers": about["layers"], "experts": about["experts"] })))
    }).collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    let used = p.get(id).filter(|a| js::exists(Path::new(&js::string_or_empty(a.get("file"))))).cloned().unwrap_or(Value::Null);
    json!({ "adapter": used, "adapters": list.into_iter().map(|x| x.1).collect::<Vec<_>>(), "stream": streams(&p, id) })
}

/// Puts an adapter in a model's slot at a strength of 0.05 to 2, or empties the slot.
fn set_adapter(cfg: &Value, brain: &Value, file: &str, scale: Option<&Value>) -> Result<(), String> {
    let (mut p, id) = (picks(cfg), js::string(brain.get("id")));
    if file.is_empty() {
        p.remove(&id);
    } else {
        let gguf = js::string_or_empty(brain.get("gguf"));
        if !slot(cfg, &id, &gguf)["adapters"].as_array().is_some_and(|l| l.iter().any(|a| a["file"] == file)) {
            return Err("Only an adapter the Lab made for this model can go in its slot.".into());
        }
        if file.contains(',') {
            return Err("The engine can't load an adapter from a folder with a comma in its name.".into());
        }
        let n = js::number(scale);
        let n = if n.is_finite() && n > 0.0 { js::round(n.clamp(0.05, 2.0) * 100.0) / 100.0 } else { 1.0 };
        heal::set_scale(Path::new(file), n)?;
        p.insert(id, json!({ "file": file, "scale": js::num(n) }));
    }
    write_json(&picks_file(cfg), &Value::Object(p)).map_err(|e| e.to_string())
}

/// The adapter picked for a model in the Lab, when its file is there.
pub fn adapter(cfg: &Value, model: &str) -> Option<String> {
    picks(cfg).get(model).map(|a| js::string_or_empty(a.get("file"))).filter(|f| !f.is_empty() && !f.contains(',') && js::exists(Path::new(f)))
}

/// What the engine is started with for a chat model: its adapter's flags and a line for the log, and the keys that
/// read cold experts from the drive (`cache`: the engine has an expert cache, which the drive tier needs).
pub fn launch(cfg: &Value, model: &str, args: &[String], cache: bool) -> (Vec<String>, Vec<(&'static str, &'static str)>, Vec<String>) {
    let p = picks(cfg);
    let (mut add, mut env, mut notes) = (vec![], vec![], vec![]);
    if !args.iter().any(|a| a.starts_with("--lora")) {
        // One adapter, never two: the one picked here, else the self-improvement checkpoint in use.
        if let Some(file) = adapter(cfg, model) {
            notes.push(format!("{model}: loads with its heal adapter ({}); the words change a little", crate::lab_plans::basename(&file)));
            add = vec!["--lora".into(), file];
        } else if let Some(file) = crate::improve_lora::file(cfg, model) {
            notes.push(format!("{model}: loads with its trained add-on from self-improvement"));
            add = vec!["--lora".into(), file];
        }
    }
    if cache && streams(&p, model) {
        env = STREAM_ENV.to_vec();
        notes.push(format!("{model}: cold experts are read straight from the drive"));
    }
    (add, env, notes)
}

// ---------------------------------------------------------------- reading a test

fn passes(check: &str, text: &str) -> bool {
    Regex::new(&format!("(?i){check}")).unwrap().is_match(&crate::lab_play::no_think(text))
}

/// The last 600 characters are one piece of 30 to 200 characters said 4 times over.
pub(crate) fn looping(text: &str) -> bool {
    let mut t: Vec<char> = text.chars().rev().take(600).collect();
    t.reverse();
    t.len() >= 240 && (30..=200).any(|n| {
        let Some(from) = t.len().checked_sub(4 * n) else { return false };
        let piece = &t[t.len() - n..];
        piece.iter().collect::<String>().trim().chars().count() > 8 && t[from..].chunks(n).all(|c| c == piece)
    })
}

/// The engine's own totals from its log. An engine stopped on Windows never prints them, so the lines it writes every
/// 64 words are added up instead.
fn totals(log: &str) -> Value {
    let n = |m: &regex::Captures, i: usize| m[i].parse::<f64>().unwrap_or(0.0);
    let (mut stood, mut words) = (0.0, 0.0);
    if let Some(m) = Regex::new(r"stood in \([a-z]+, at most \d+ a layer a word\): (\d+) stand-ins in \d+ of (\d+) words").unwrap().captures_iter(log).last() {
        (stood, words) = (n(&m, 1), n(&m, 2));
    } else {
        for m in Regex::new(r"stand-ins, words (\d+)-(\d+): (\d+),").unwrap().captures_iter(log) {
            stood += n(&m, 3);
            words += n(&m, 2) - n(&m, 1) + 1.0;
        }
    }
    let mut out = json!({});
    if words > 0.0 {
        out = json!({ "standins": js::num(stood), "perWord": js::num(stood / words) });
    }
    if log.contains("!!! LLAMA_MOE_STANDIN=") && log.contains("NOT USED") {
        out["notUsed"] = json!("The engine didn't take the rerouting setting. It needs Lamplight 32 or newer.");
    }
    if let Some(m) = Regex::new(r"(?i)failed to apply lora adapter|failed to load lora|lora[^\n]*incorrect shape[^\n]*").unwrap().find(log) {
        out["adapterError"] = json!(js::slice(m.as_str(), 200));
    }
    out
}

fn median(mut v: Vec<f64>) -> Value {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    if v.is_empty() { Value::Null } else { js::num(v[(v.len() - 1) / 2]) }
}

/// One test's line in the table, against the first test's answers.
fn summary(label: &str, rows: &[Value], first: Option<&Vec<Value>>) -> Value {
    let ok: Vec<&Value> = rows.iter().filter(|r| r["error"].is_null()).collect();
    let pairs: Vec<bool> = first.into_iter().flatten().filter(|f| f["error"].is_null()).filter_map(|f| ok.iter().find(|r| r["id"] == f["id"]).map(|r| r["text"] == f["text"])).collect();
    let speed = |k: &str| median(ok.iter().map(|r| js::number(r.get(k))).collect());
    json!({
        "arm": label, "of": rows.len(), "passed": rows.iter().filter(|r| r["pass"] == true).count(), "looped": rows.iter().filter(|r| r["looped"] == true).count(),
        "write": speed("write"), "read": speed("read"),
        "same": first.map(|_| pairs.iter().filter(|s| **s).count()), "compared": first.map(|_| pairs.len()),
        "errors": rows.iter().filter(|r| !r["error"].is_null()).take(4).map(|r| format!("{}: {}", js::string(r.get("id")), js::string(r.get("error")))).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------- the job

struct Job {
    dir: PathBuf,
    id: String,
    brain: Value,
    files: Vec<PathBuf>,
    at: String,
    opts: Opts,
    adapter: PathBuf,
}

impl Job {
    fn read(cfg: &Value, id: &str) -> Option<(Job, Value)> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return None;
        }
        let dir = lab_dir(cfg).join("fit").join(id);
        let j = js::read_json(&dir.join("job.json"))?;
        let brain = j["brain"].clone();
        let gguf = js::string_or_empty(brain.get("gguf"));
        let opts = Opts { rank: j["rank"].as_u64().unwrap_or(8) as usize, strength: j["strength"].as_f64().unwrap_or(0.25), ..Opts::default() };
        let adapter = adapters_dir(cfg).join(format!("{}.heal-{id}.gguf", stem(&gguf)));
        Some((Job { dir, id: id.into(), files: parts(&gguf), at: js::string(j["plan"].get("where")), brain, opts, adapter }, j))
    }
    fn steps(&self) -> &'static [(&'static str, &'static str)] {
        if self.at == "card" { &STEPS[..1] } else { &STEPS }
    }
    fn cache(&self) -> Vec<String> {
        if self.at == "card" { vec![] } else { ["--moe-cache-mib", &COND_CACHE_MIB.to_string(), "--moe-cache-cpu-share", "0"].map(String::from).to_vec() }
    }
    fn env(&self, b: &Brain, reroute: bool) -> Vec<(String, String)> {
        let mut add: Vec<(&str, &str)> = vec![("LLAMA_MOE_CACHE_LOG_EVERY", "64")];
        if self.at == "drive" {
            add.extend(STREAM_ENV);
        }
        match (reroute, self.at == "drive") {
            (true, true) => add.push(("LLAMA_MOE_STANDIN", "drive")),
            (true, false) => add.extend([("LLAMA_MOE_STANDIN", "rank"), ("LLAMA_MOE_STANDIN_MAX", "2")]),
            _ => {}
        }
        let mut env = child_env(b);
        env.retain(|(k, _)| !k.starts_with("LLAMA_MOE_STANDIN") && !add.iter().any(|a| a.0 == k));
        env.extend(add.into_iter().map(|(k, v)| (k.to_string(), v.to_string())));
        env
    }
}

/// What an engine writes while it runs: its last 200,000 characters, or the stand-ins counted as they come.
#[derive(Default)]
struct Heard {
    text: String,
    pairs: Option<Pairs>,
}

impl Heard {
    fn take(&mut self, s: &str) {
        self.text.push_str(s);
        if let Some(p) = &mut self.pairs {
            if let Some(i) = self.text.rfind('\n') {
                p.read(&self.text[..i]);
                self.text.drain(..=i);
            }
        } else if self.text.len() > 400_000 {
            self.text = crate::runner::tail(&self.text, 200_000);
        }
    }
}

/// One answer: `{ id, text, pass, looped, write, read }`, or `{ id, error }`.
fn ask(port: u16, p: &(&str, &str, &str), stop: &Signal) -> Result<Value, String> {
    let halt = Signal::default();
    let over = Signal::default();
    let state = Arc::new(Mutex::new((Instant::now(), String::new(), "")));
    let watch = {
        let (stop, halt, over, state) = (stop.clone(), halt.clone(), over.clone(), state.clone());
        std::thread::spawn(move || {
            while !over.aborted() {
                if stop.aborted() {
                    halt.abort();
                } else if state.lock().unwrap().0.elapsed() > STALL {
                    state.lock().unwrap().2 = "stalled";
                    halt.abort();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };
    let body = json!({ "messages": [{ "role": "user", "content": p.1 }], "temperature": 0, "seed": 1, "reasoning_effort": "off", "chat_template_kwargs": { "enable_thinking": false } });
    let (state2, halt2) = (state.clone(), halt.clone());
    let got = stream_words(port, body, &halt, &mut |word| {
        let mut s = state2.lock().unwrap();
        s.0 = Instant::now();
        s.1.push_str(word);
        if looping(&s.1) {
            s.2 = "looped";
            halt2.abort();
        }
    });
    over.abort();
    let _ = watch.join();
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    let (_, text, how) = std::mem::replace(&mut *state.lock().unwrap(), (Instant::now(), String::new(), ""));
    let bad = |e: &str| json!({ "id": p.0, "error": js::slice(e, 200) });
    Ok(match (how, got) {
        ("looped", _) => json!({ "id": p.0, "text": text, "pass": false, "looped": true }),
        ("stalled", _) => return Err(format!("No new word for 3 minutes (job {}), so the test was stopped.", p.0)),
        (_, Ok((200, _, text, t))) => json!({ "id": p.0, "text": text, "pass": passes(p.2, &text), "looped": false, "write": t.get("predicted_per_second"), "read": t.get("prompt_per_second") }),
        (_, Ok((code, e, ..))) => bad(&format!("the engine answered {code}: {e}")),
        (_, Err(e)) => {
            if crate::engine::server::health(port, Duration::from_secs(5)).is_none() {
                return Err(format!("The engine stopped during a test: {e}"));
            }
            bad(&e)
        }
    })
}

/// Loads the model, asks every question and stops it. Answers the rows and what the engine wrote.
fn test(ctx: &Ctx, j: &Job, exe: &Path, (reroute, healed): (bool, bool), count: bool, label: &str, log: Log) -> Result<(Vec<Value>, Heard), String> {
    let mut args: Vec<String> = ["-np", "1", "-b", "2048", "-ub", "2048", "-lv", if count { "5" } else { "4" }].map(String::from).to_vec();
    args.extend(j.cache());
    if healed {
        args.extend(["--lora".into(), js::ps(&j.adapter)]);
    }
    let heard = Arc::new(Mutex::new(Heard { pairs: count.then(Pairs::default), ..Heard::default() }));
    let h = heard.clone();
    let hear: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |s| h.lock().unwrap().take(s));
    ctx.say(&format!("{label}: loading the model"));
    let gguf = js::string_or_empty(j.brain.get("gguf"));
    let mut srv = start_server(exe, &gguf, Serve { ctx: Some(CTX), args, card_only: true, hear: Some(hear), load_secs: LOAD_SECS, ..Serve::default() }, &j.env(ctx.b, reroute), &ctx.stop, log)?;
    let mut rows = vec![];
    for (i, p) in PROMPTS.iter().enumerate() {
        ctx.say(&format!("{label}: question {} of {}", i + 1, PROMPTS.len()));
        rows.push(ask(srv.port, p, &ctx.stop)?);
    }
    srv.stop();
    drop(srv);
    // The card lets go, and the last of the log arrives.
    std::thread::sleep(Duration::from_millis(1000));
    let mut h = heard.lock().unwrap();
    h.take("\n");
    Ok((rows, std::mem::take(&mut *h)))
}

/// llama-act-dump over the questions and test B's answers, rerouting on. A failure isn't the job's: the heal then uses
/// made-up inputs and the report says so.
fn capture(ctx: &Ctx, j: &Job, exe: &Path, layers: &[usize], answers: &[Value], log: Log) -> Result<Value, String> {
    let (out, file) = (j.dir.join("capture"), j.dir.join("capture-prompts.txt"));
    let _ = std::fs::remove_dir_all(&out);
    // One prompt a line: a new line inside is written \n, a backslash \\.
    let lines: Vec<String> = PROMPTS.iter().enumerate().map(|(i, p)| format!("{}\n{}", p.1, js::string_or_empty(answers.get(i).and_then(|a| a.get("text")))).replace('\\', "\\\\").replace("\r\n", "\\n").replace('\n', "\\n")).collect();
    std::fs::create_dir_all(&out).and_then(|_| std::fs::write(&file, lines.join("\n") + "\n")).map_err(|e| e.to_string())?;
    let list = layers.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
    let mut args: Vec<String> = ["-m", &js::string_or_empty(j.brain.get("gguf")), "--act-prompts", &js::ps(&file), "--act-out", &js::ps(&out), "--act-layers", &list, "--act-max", "2048", "--act-step", "1", "--act-tensors", "in,act", "--act-dtype", "f16", "-c", "4096", "--fit", "on", "-lv", "3"].map(String::from).to_vec();
    args.extend(j.cache());
    log(&format!("llama-act-dump {}", args.join(" ")));
    let fell = |why: String| Ok(json!({ "error": why }));
    let mut c = match command(exe, &args, &j.env(ctx.b, true)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return fell(crate::runner::spawn_words("llama-act-dump", &e)),
    };
    let said = Arc::new(Mutex::new(String::new()));
    let reader = pipe_into(c.stderr.take(), said.clone(), 4000);
    let (mut last, mut seen) = (Instant::now(), (0, 0));
    let code = loop {
        if ctx.stop.aborted() {
            stop_child(&mut c, Duration::from_secs(5));
            return Err(STOPPED.into());
        }
        match c.try_wait() {
            Ok(None) => {}
            Ok(Some(st)) => break st.code(),
            Err(_) => break None,
        }
        // Neither a new line nor a growing file for 3 minutes: stuck.
        let now = (said.lock().unwrap().len(), crate::files::folder_bytes(&out, 100_000).0);
        if now != seen {
            (seen, last) = (now, Instant::now());
        }
        if last.elapsed() > STALL {
            stop_child(&mut c, Duration::from_secs(5));
            return fell("it stalled: nothing new for 3 minutes".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    if let Some(r) = reader {
        let _ = r.join();
    }
    match js::read_json(&out.join("experts").join("info.json")) {
        Some(info) if code == Some(0) => Ok(json!({ "dir": js::ps(&out), "rows": info["rows"] })),
        _ => {
            let t = said.lock().unwrap().clone();
            let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
            fell(format!("llama-act-dump didn't finish ({})", lines[lines.len().saturating_sub(2)..].join(" | ")))
        }
    }
}

fn report(j: &Job, plan: &Value, state: &Value) -> Value {
    let rows: Vec<Value> = ARMS.iter().filter_map(|(k, label, ..)| {
        let a = state["arms"].get(*k)?;
        if !a["skipped"].is_null() {
            return Some(json!({ "arm": label, "skipped": a["skipped"] }));
        }
        let mut r = a["summary"].clone();
        r["standins"] = a["totals"]["perWord"].clone();
        r["notUsed"] = a["totals"]["notUsed"].clone();
        Some(r)
    }).collect();
    json!({ "job": j.id, "brain": j.brain["name"], "model": j.brain["id"], "where": j.at, "why": plan["why"], "rows": rows, "heal": state["heal"], "adapter": state["adapter"] })
}

fn work(ctx: &Ctx, j: &Job, plan: &Value) -> Result<Value, String> {
    let server = tool(&ctx.cfg, &ctx.b.machine, "llama-server").path;
    let dump = tool(&ctx.cfg, &ctx.b.machine, "llama-act-dump");
    let log_fn = dir_log(j.dir.clone());
    let log: Log = &log_fn;
    let file = j.dir.join("state.json");
    let mut state = js::read_json(&file).filter(Value::is_object).unwrap_or(json!({ "arms": {} }));
    for &(step, label) in j.steps() {
        let arm = ARMS.iter().find(|a| a.0 == step);
        let have = match step { "count" => !state["pairs"].is_null(), "capture" => !state["capture"].is_null(), "heal" => state.get("adapter").is_some(), k => !state["arms"][k].is_null() };
        if have {
            ctx.set(step, "done", None);
            continue;
        }
        if ctx.stop.aborted() {
            return Err(STOPPED.into());
        }
        ctx.set(step, "running", None);
        let pairs = Pairs::from_json(&state["pairs"]);
        match (step, arm) {
            (_, Some(&(k, _, _, true))) if state["adapter"].is_null() => state["arms"][k] = json!({ "skipped": "No adapter: the heal found nothing worth changing." }),
            (_, Some(&(k, name, reroute, healed))) => {
                let (rows, heard) = test(ctx, j, &server, (reroute, healed), false, label, log)?;
                let t = totals(&heard.text);
                if healed && !t["adapterError"].is_null() {
                    return Err(format!("The engine wouldn't take the adapter: {}", js::string(t.get("adapterError"))));
                }
                let s = summary(name, &rows, state["arms"]["A"]["rows"].as_array().filter(|_| k != "A"));
                log(&format!("{name}: {s} {t}"));
                state["arms"][k] = json!({ "rows": rows, "summary": s, "totals": t });
            }
            ("count", _) => {
                let (_, heard) = test(ctx, j, &server, (true, false), true, label, log)?;
                state["pairs"] = heard.pairs.unwrap_or_default().to_json();
            }
            ("capture", _) => {
                let layers: Vec<usize> = pairs.layers.keys().copied().collect();
                state["capture"] = if layers.is_empty() {
                    json!({ "skipped": true })
                } else if !dump.found {
                    json!({ "error": "this Lamplight has no llama-act-dump" })
                } else {
                    capture(ctx, j, &dump.path, &layers, state["arms"]["B"]["rows"].as_array().map_or(&[][..], |v| v), log)?
                };
                log(&format!("capture: {}", state["capture"]));
            }
            _ => {
                let items = heal::heal_plan(&pairs, &j.opts);
                let saved = j.dir.join("heal");
                let mut made = None;
                if !items.is_empty() {
                    let o = Opts { capture: state["capture"]["dir"].as_str().map(PathBuf::from), ..j.opts.clone() };
                    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(2).clamp(1, 8);
                    let at = Mutex::new((0, items.len()));
                    // The heal's threads only note how far they are; this one tells the page.
                    let stop = &ctx.stop;
                    let all = std::thread::scope(|sc| {
                        let h = sc.spawn(|| heal::run(&j.files, &items, &saved, threads, &o, stop, &|a, b| *at.lock().unwrap() = (a, b)));
                        while !h.is_finished() {
                            let (a, b) = *at.lock().unwrap();
                            ctx.progress(100.0 * a as f64 / b as f64, Some(&format!("{label}: layer {a} of {b}")));
                            std::thread::sleep(Duration::from_millis(200));
                        }
                        h.join().unwrap_or_else(|_| Err("The heal stopped unexpectedly.".into()))
                    })?;
                    if !all {
                        return Err(STOPPED.into());
                    }
                    made = heal::write_adapter(&j.files, &saved, &items, &j.adapter, &format!("Heal for {}", js::string(j.brain.get("name"))))?;
                }
                let healed: Vec<heal::Healed> = items.iter().filter_map(|i| heal::load_part(&saved, i.layer)).flat_map(|l| l.healed).collect();
                state["heal"] = json!({ "layers": items.len(), "tried": healed.len(), "kept": healed.iter().filter(|h| h.keep).count(), "real": healed.iter().filter(|h| h.real).count(), "why": state["capture"]["error"] });
                state["adapter"] = match made {
                    Some((layers, experts, rank)) => {
                        let about = json!({ "file": js::ps(&j.adapter), "layers": layers, "experts": experts, "rank": rank, "at": js::num(js::now_ms().floor()) });
                        write_json(&j.adapter.with_extension("json"), &about).map_err(|e| e.to_string())?;
                        about
                    }
                    None => Value::Null,
                };
            }
        }
        write_json(&file, &state).map_err(|e| e.to_string())?;
        write_json(&j.dir.join("report.json"), &report(j, plan, &state)).map_err(|e| e.to_string())?;
        ctx.set(step, "done", None);
    }
    Ok(report(j, plan, &state))
}

// ---------------------------------------------------------------- the routes

fn begin(b: &Brain, cfg: &Value, id: &str, unload: bool) -> Result<Value, String> {
    let (job, mut rec) = Job::read(cfg, id).ok_or("There is no job by that name.")?;
    if job.files.iter().any(|f| !f.exists()) || job.files.is_empty() {
        return Err("Its model isn't on this computer any more.".into());
    }
    if b.lab.busy() {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    b.lab.free_peek();
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let name = js::string(job.brain.get("name"));
    let steps = job.steps().iter().map(|(i, l)| (i.to_string(), l.to_string())).collect();
    let mut spec = Spec::new("fit", format!("Fit {name}"), job.brain["id"].clone(), json!(name), steps);
    spec.stopped = "You stopped it. Resume in Fit a big model carries on from this step.".into();
    let (plan, file) = (rec["plan"].clone(), job.dir.join("job.json"));
    run_job(b, cfg, spec, move |ctx| {
        (rec["run"], rec["state"], rec["error"]) = (json!(ctx.id), json!("running"), Value::Null);
        write_json(&file, &rec).map_err(|e| e.to_string())?;
        let r = work(ctx, &job, &plan);
        rec["state"] = json!(match &r { Ok(_) => "done", Err(_) if ctx.stop.aborted() => "stopped", Err(_) => "failed" });
        rec["error"] = json!(r.as_ref().err());
        let _ = write_json(&file, &rec);
        r
    })
}

fn start(b: &Brain, bd: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    crate::lab_run::preflight(b, &cfg)?;
    let l = look(b, &cfg, bd);
    if let Some(p) = l.problems.first() {
        return Err(p.clone());
    }
    let unload = get(bd, "unload") == Some(&json!(true));
    // Asked before a job folder is made.
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let n = |k: &str, or: f64, lo: f64, hi: f64| Some(js::number(get(bd, k))).filter(|x| x.is_finite() && *x > 0.0).unwrap_or(or).clamp(lo, hi);
    let now = js::now_ms().floor();
    let id = crate::lab_run::new_run_id(now).trim_start_matches("lab-").to_string();
    let rec = json!({ "brain": { "id": l.brain["id"], "name": l.brain["name"], "gguf": l.brain["gguf"] }, "plan": l.plan, "rank": n("rank", 8.0, 2.0, 32.0).round() as u64, "strength": js::num(n("strength", 0.25, 0.05, 0.75)), "at": js::num(now), "state": "new" });
    write_json(&lab_dir(&cfg).join("fit").join(&id).join("job.json"), &rec).map_err(|e| e.to_string())?;
    begin(b, &cfg, &id, unload)
}

pub fn get_fit(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    let brains = lab_brains(&cfg, &b.machine);
    let running = b.lab.job().map(|j| j.id);
    let mut jobs: Vec<Value> = std::fs::read_dir(lab_dir(&cfg).join("fit")).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().to_string_lossy().into_owned();
        let (job, rec) = Job::read(&cfg, &id)?;
        let active = running.is_some() && rec["run"].as_str() == running.as_deref();
        // One the app closed on was stopped.
        let state = if active { "running" } else { rec["state"].as_str().filter(|s| ["done", "failed"].contains(s)).unwrap_or("stopped") };
        let report = js::read_json(&job.dir.join("report.json")).filter(|_| c.local);
        Some(json!({ "id": id, "brain": rec["brain"]["name"], "model": rec["brain"]["id"], "state": state, "error": if active { Value::Null } else { rec["error"].clone() }, "where": rec["plan"]["where"], "at": rec["at"], "report": report }))
    }).collect();
    jobs.sort_by(|a, b| js::number(b.get("at")).total_cmp(&js::number(a.get("at"))));
    jobs.truncate(8);
    let slots: BTreeMap<String, Value> = brains.iter().filter(|_| c.local).map(|x| (js::string(x.get("id")), slot(&cfg, &js::string(x.get("id")), &js::string_or_empty(x.get("gguf"))))).collect();
    Reply::ok(json!({ "brains": brains.iter().map(|x| json!({ "id": x["id"], "name": x["name"] })).collect::<Vec<_>>(), "jobs": jobs, "slots": slots, "rank": 8, "strength": 0.25 }))
}

pub fn post_fit(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    if !c.local {
        return Reply::err(403, "Fit jobs and adapters can only be changed on this computer.");
    }
    let bd = crate::lab_jobs::body(c);
    let picked = || lab_brains(&cfg, &b.machine).into_iter().find(|x| x.get("id") == get(&bd, "model")).ok_or("That model isn't on this computer any more.".to_string());
    let shown = |x: &Value| json!({ "slot": slot(&cfg, &js::string(x.get("id")), &js::string_or_empty(x.get("gguf"))) });
    crate::lab_play::reply(match c.path.strip_prefix("/api/lab/fit/").unwrap_or("") {
        "check" => {
            let l = look(b, &cfg, &bd);
            Ok(json!({ "ok": l.problems.is_empty(), "problems": l.problems, "plan": l.plan, "minutes": minutes(l.plan["where"].as_str().unwrap_or("")) }))
        }
        "start" => start(b, &bd),
        "resume" => crate::lab_run::preflight(b, &cfg).and_then(|_| begin(b, &cfg, &js::string_or_empty(get(&bd, "id")), get(&bd, "unload") == Some(&json!(true)))),
        "adapter" => picked().and_then(|x| set_adapter(&cfg, &x, &js::string_or_empty(get(&bd, "file")), get(&bd, "scale")).map(|_| shown(&x))),
        "stream" => picked().and_then(|x| {
            let (mut p, k) = (picks(&cfg), format!("stream:{}", js::string(x.get("id"))));
            if get(&bd, "on") == Some(&json!(true)) { p.insert(k, json!(true)); } else { p.remove(&k); }
            write_json(&picks_file(&cfg), &Value::Object(p)).map_err(|e| e.to_string()).map(|_| shown(&x))
        }),
        _ => return Reply::err(404, "no"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_the_experts_go() {
        let at = |body: f64, experts: f64| fit_plan(&Size { experts, body: body * GIB, table: 0.0 }, 16.0 * GIB, 32.0 * GIB)["where"].clone();
        assert_eq!([at(10.0, 256.0), at(18.5, 256.0), at(104.0, 512.0), at(30.0, 0.0)], ["card", "card+ram", "drive", "none"]);
    }

    #[test]
    fn answers_are_read_and_loops_caught() {
        let p = |id: &str| PROMPTS.iter().find(|p| p.0 == id).unwrap().2;
        assert!(passes(p("sum"), "<think>390?</think>It is 391.") && !passes(p("sum"), "390"));
        assert!(passes(p("order"), "Apple, banana, fig, pear") && passes(p("json"), "{\n \"legs\": 2,\n \"name\": \"Ada\" }"));
        assert!(looping(&format!("{}{}", "x".repeat(10), "the cat sat on the mat, then left. ".repeat(30))));
        assert!(!looping(&(0..60).map(|i| format!("line {i} is different.")).collect::<String>()));
        let a = [json!({ "id": "a", "text": "1", "pass": true, "write": 10.0 }), json!({ "id": "b", "error": "no" })];
        let b = [json!({ "id": "a", "text": "2", "pass": false, "write": 30.0 }), json!({ "id": "b", "text": "x", "pass": true, "write": 20.0 })];
        let s = summary("B", &b, Some(&a.to_vec()));
        assert_eq!((&s["passed"], &s["same"], &s["compared"], &s["write"]), (&json!(1), &json!(0), &json!(1), &json!(20)));
        assert_eq!(summary("A", &a, None)["errors"], json!(["b: no"]));
    }

    #[test]
    fn the_engines_totals() {
        let t = totals("llama_moe_cache: stood in (drive, at most 7 a layer a word): 120 stand-ins in 40 of 50 words, 3 misses copied\n");
        assert_eq!(t["perWord"], json!(2.4));
        assert_eq!(totals("stand-ins, words 0-63: 64, 1.00 a word\nstand-ins, words 64-127: 32, 0.5 a word")["standins"], json!(96));
        assert!(totals("!!! LLAMA_MOE_STANDIN=drive NOT USED: it must be")["notUsed"].is_string());
        assert_eq!(totals("llama: failed to apply lora adapter")["adapterError"], "failed to apply lora adapter");
    }

    #[test]
    fn a_split_model_counts_every_part_and_its_adapters_share_its_name() {
        let d = std::env::temp_dir().join(format!("ls-fitparts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for i in 1..=2 {
            std::fs::write(d.join(format!("Big-0000{i}-of-00002.gguf")), "x").unwrap();
        }
        let first = js::ps(&d.join("Big-00001-of-00002.gguf"));
        assert_eq!((parts(&first).len(), parts("one.gguf").len(), stem(&first)), (2, 1, "big".into()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
