// Peek inside's live view, the expert switch and the usage map's job (lab-peek-jobs.js peekAsk and switchExperts;
// lab-peek.js askTraced, readTrace, tallyTrace and addToTally; lab-switch.js routerBias, offFromKeep, switchOff and
// switchOn; experts-per-word.js cleanPerWord, speedGuessWords and sendPerWord; lab-usage.js startUsage, goUsage,
// thingTexts, countShape, mergePeek and keepFromPeek).
//
// Group "lab-jobs", cut-over: Peek inside's engine and the Lab's job are Node's memory.
//
// Peek inside keeps Brain Engine loaded between questions (lab_run.rs Peek): it is let go three idle minutes after
// the last question, when any other Lab job starts, on Stop (POST /api/lab/peek/stop), when the engine turns out to
// have no trace, and when the Lab itself goes (the brain stopped), since the held server stops when dropped.

use crate::agent::stream::{self, Fail, Wait};
use crate::js::{self, get, truthy};
use crate::lab::lab_on;
use crate::lab_cut::{self, Signal, STOPPED};
use crate::lab_gguf::{read_gguf, Gguf};
use crate::lab_jobs::{body, not_local, slug_of};
use crate::lab_plans::{basename, brain_by_id, tpl};
use crate::lab_run::{card_check, child_env, command, new_run_id, pipe_into, plain_request, post_mask, preflight, sha256_file, start_server, try_masked, Job, JobEnd, Log, Peek, Serve};
use crate::lab_usage::{counts_of, keep_file_for, keep_file_of, keep_from_lit, keep_value, read_peek, router_bias, switch_state, usage_folder, usage_lists, write_compact, Counts, NO_ENGINE, NO_TRACE};
use crate::lab_view::{brain_engine, inspect, run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Facts = Map<String, Value>;

const PEEK_THING: &str = "Peek inside";
const MAX_WORDS: usize = 240;
/// A guard Node has not: an expert number past this in a trace is left out (Node would grow the row to it).
const MAX_EXPERT_ID: f64 = 65536.0;
const LAB_OFF: &str = "The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.";
const BUSY: &str = "The Lab is already busy with a job. Wait for it, or stop it.";
const GAMING: &str = "Gaming is on, so the Lab waits. Switch the session to Normal to run it.";
const NO_PER_WORD: &str = "This engine can't change experts per word while a brain is loaded. Update Brain Engine under Settings, Engines, then try again.";
/// The words of an aborted fetch, as Node's Stop leaves them on a question.
const ABORTED: &str = "This operation was aborted";

fn bad(e: &str) -> Reply {
    Reply::err(400, e)
}

/// A whole number of a fact, NaN as 0.
fn n0(f: &Facts, k: &str) -> f64 {
    let n = js::number(f.get(k));
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

fn today(now: f64) -> String {
    js::iso_time(now)[..10].to_string()
}

// ---------------------------------------------------------------- experts per word (experts-per-word.js)

/// cleanPerWord: a whole number, a list (one per layer), or text such as "6" or "6,6,4,4". Null is the brain's own.
pub fn clean_per_word(v: Option<&Value>, experts: f64, layers: f64) -> Result<Value, String> {
    let mut v = v.cloned().unwrap_or(Value::Null);
    if v.is_null() || v.as_str() == Some("") || v.as_f64() == Some(0.0) {
        return Ok(Value::Null);
    }
    if let Some(s) = v.as_str() {
        let t = js::trim(s);
        if t.is_empty() {
            return Ok(Value::Null);
        }
        if !t.chars().all(|c| c.is_ascii_digit() || c == ',' || js::is_js_space(c)) {
            return Err("Experts per word is a whole number, or one per layer with commas (for example 6,6,4,4).".into());
        }
        let parts: Vec<Value> = t.split(|c: char| c == ',' || js::is_js_space(c)).filter(|p| !p.is_empty()).map(|p| js::num(js::str_number(p))).collect();
        v = if parts.len() == 1 { parts[0].clone() } else { Value::Array(parts) };
    }
    let one = |n: &Value| -> Result<f64, String> {
        if n.is_null() || n.as_f64() == Some(0.0) {
            return Ok(0.0);
        }
        match js::int_of(Some(n)) {
            Some(x) if x >= 0.0 && x <= experts => Ok(x),
            _ => Err(format!("Experts per word goes from 1 to {}{}.", js::num_text(experts), if experts < 1024.0 { ", the experts this brain has in a layer" } else { "" })),
        }
    };
    if let Value::Array(a) = &v {
        if a.is_empty() || a.len() > 512 {
            return Err("That list of experts per word is empty or too long.".into());
        }
        if layers != 0.0 && !layers.is_nan() && a.len() as f64 != layers {
            return Err(format!("That list has {} counts, this brain has {} layers. Give one count, or one per layer.", a.len(), js::num_text(layers)));
        }
        let list: Vec<f64> = a.iter().map(one).collect::<Result<_, _>>()?;
        if list.iter().all(|n| *n == 0.0) {
            return Ok(Value::Null);
        }
        return Ok(if list.iter().all(|n| *n == list[0]) { js::num(list[0]) } else { Value::Array(list.into_iter().map(js::num).collect()) });
    }
    let n = one(&v)?;
    Ok(if n == 0.0 { Value::Null } else { js::num(n) })
}

/// speedGuessWords: the rough change in writing speed from the brain's shape, in words.
pub fn speed_guess_words(own: f64, n: &Value, expert_share: f64) -> String {
    if own == 0.0 || own.is_nan() || !truthy(Some(n)) {
        return String::new();
    }
    let avg = match n {
        Value::Array(a) => a.iter().map(|x| if truthy(Some(x)) { js::number(Some(x)) } else { own }).sum::<f64>() / a.len() as f64,
        x => js::number(Some(x)),
    };
    let time = (1.0 - expert_share) + expert_share * (avg / own);
    let g = js::round((1.0 / time - 1.0) * 100.0);
    if g == 0.0 || g.is_nan() {
        return String::new();
    }
    if g > 0.0 {
        format!("about {}% faster at writing (a guess)", js::num_text(g))
    } else {
        format!("about {}% slower at writing (a guess)", js::num_text(-g))
    }
}

/// sendPerWord: POST /experts-per-word { used } to a running Brain Engine.
pub fn send_per_word(port: u16, v: &Value) -> Result<(), String> {
    match plain_request(port, "POST", "/experts-per-word", Some(&json!({ "used": v })), Duration::from_secs(30)) {
        Some((404, _)) => Err(NO_PER_WORD.into()),
        Some((200..=299, _)) => Ok(()),
        Some((_, t)) => {
            let why = serde_json::from_str::<Value>(&t).ok().and_then(|j| j.pointer("/error/message").filter(|m| truthy(Some(m))).map(|m| js::string(Some(m)))).unwrap_or_default();
            Err(format!("Brain Engine wouldn't change experts per word{}", if why.is_empty() { ".".to_string() } else { format!(": {}", js::slice(&why, 200)) }))
        }
        None => Err("fetch failed".into()),
    }
}

// ---------------------------------------------------------------- the trace (lab-peek.js)

/// One question's traced answer.
pub struct Traced {
    pub answer: String,
    /// One list of experts per layer for each word.
    pub trace: Value,
    pub tokens: Vec<Value>,
    pub tps: f64,
}

/// readTrace: the trace as Brain Engine gives it (rows of every word read, the first n_prompt the question), as the
/// rows that wrote the answer and their words. Older shapes pass through as they were.
pub fn read_trace(raw: &Value, pieces: Vec<Value>) -> (Value, Vec<Value>) {
    let Some(rows) = get(raw, "rows").and_then(Value::as_array) else { return (raw.clone(), pieces) };
    let text = |r: &Value| match get(r, "t") {
        None | Some(Value::Null) => String::new(),
        Some(t) => js::string(Some(t)),
    };
    let e = |r: &Value| get(r, "e").filter(|e| e.is_array()).cloned().unwrap_or(json!([]));
    let n = js::number(get(raw, "n_prompt"));
    let p = if n.is_nan() { 0.0 } else { n }.min(rows.len() as f64).max(0.0) as usize;
    let last = match get(raw, "last") {
        None | Some(Value::Null) => String::new(),
        Some(l) => js::string(Some(l)),
    };
    let from = p.saturating_sub(1);
    let trace = Value::Array(rows[from.min(rows.len())..].iter().map(e).collect());
    let mut tokens: Vec<Value> = rows.iter().skip(from + 1).map(|r| json!(text(r))).collect();
    tokens.push(json!(last));
    (trace, tokens)
}

/// `String(tokens[ti]?.piece ?? tokens[ti]?.text ?? tokens[ti] ?? '')`.
fn word_text(t: Option<&Value>) -> String {
    match t {
        None | Some(Value::Null) => String::new(),
        Some(Value::Object(o)) => {
            let pick = o.get("piece").filter(|v| !v.is_null()).or_else(|| o.get("text").filter(|v| !v.is_null()));
            match pick {
                Some(v) => js::string(Some(v)),
                None => "[object Object]".into(),
            }
        }
        Some(v) => js::string(Some(v)),
    }
}

/// What tallyTrace gives back.
pub struct Tally {
    pub counts: Counts,
    pub lit: Vec<Option<Vec<usize>>>,
    pub words: Vec<Value>,
    pub used: usize,
    pub share: f64,
}

/// tallyTrace: a trace as counts[layer][expert], the experts each layer lit, and the per-word lists.
pub fn tally_trace(trace: &Value, tokens: &[Value], experts: usize, layers: usize) -> Tally {
    let empty = vec![];
    let rows = match trace {
        Value::Array(a) => a,
        t => get(t, "tokens").and_then(Value::as_array).unwrap_or(&empty),
    };
    let fresh = || if experts > 0 { Some(vec![0.0; experts]) } else { None };
    let mut counts: Counts = (0..layers).map(|_| fresh()).collect();
    let mut words = vec![];
    for (ti, row) in rows.iter().take(MAX_WORDS).enumerate() {
        let per_layer = match row {
            Value::Array(a) => a.clone(),
            r => get(r, "layers").filter(|l| l.is_array()).or_else(|| get(r, "experts").filter(|e| e.is_array())).and_then(Value::as_array).cloned().unwrap_or_default(),
        };
        let clean: Vec<Vec<usize>> = per_layer
            .iter()
            .map(|ids| match ids {
                Value::Array(a) => a
                    .iter()
                    .map(|x| js::number(Some(x)))
                    .filter(|e| e.is_finite() && *e == e.trunc() && *e >= 0.0 && *e < MAX_EXPERT_ID)
                    .map(|e| e as usize)
                    .collect(),
                _ => vec![],
            })
            .collect();
        for (li, ids) in clean.iter().enumerate() {
            while li >= counts.len() {
                counts.push(Some(vec![0.0; experts]));
            }
            let row = counts[li].get_or_insert_with(|| vec![0.0; experts]);
            for &e in ids {
                while row.len() <= e {
                    row.push(0.0);
                }
                row[e] += 1.0;
            }
        }
        words.push(json!({ "text": word_text(tokens.get(ti)), "layers": clean }));
    }
    let lit: Vec<Option<Vec<usize>>> = counts.iter().map(|r| r.as_ref().map(|r| r.iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(e, _)| e).collect())).collect();
    let total = counts.iter().map(|r| r.as_ref().map(Vec::len).unwrap_or(0)).sum::<usize>();
    let total = if total == 0 { 1 } else { total };
    let used = lit.iter().map(|r| r.as_ref().map(Vec::len).unwrap_or(0)).sum::<usize>();
    Tally { counts, lit, words, used, share: js::round(1000.0 * used as f64 / total as f64) / 10.0 }
}

fn strip_thinking(t: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?s)<think>.*?</think>").unwrap());
    js::trim(&re.replace_all(t, "")).to_string()
}

/// askTraced: one question to Brain Engine with the trace on. The prompt comes from the engine's own chat layout
/// (/apply-template, thinking off), else Qwen's. The answer is streamed, with a connect timeout and the /health
/// check while it is quiet, never a limit on the whole request; the trace comes with the last piece.
pub fn ask_traced(port: u16, question: &str, stop: &Signal) -> Result<Traced, String> {
    let t = plain_request(port, "POST", "/apply-template", Some(&json!({ "messages": [{ "role": "user", "content": question }], "chat_template_kwargs": { "enable_thinking": false } })), Duration::from_secs(30));
    let prompt = t.filter(|(s, _)| (200..300).contains(s)).and_then(|(_, b)| serde_json::from_str::<Value>(&b).ok()).and_then(|j| get(&j, "prompt").filter(|p| truthy(Some(p))).map(|p| js::string(Some(p))));
    let prompt = prompt.unwrap_or_else(|| format!("<|im_start|>user\n{question}<|im_end|>\n<|im_start|>assistant\n"));
    let req = json!({ "prompt": prompt, "n_predict": MAX_WORDS, "temperature": 0, "expert_trace": true, "return_tokens": true, "cache_prompt": false, "stream": true });
    let mut content = String::new();
    let mut last: Option<Value> = None;
    let mut timings = Value::Null;
    let got = stream::events(port, "/completion", &req.to_string(), &Wait::default(), stop.flag(), &mut |line| {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        if let Some(e) = ev.get("error") {
            return Err(Fail::Server(e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string())));
        }
        if let Some(c) = ev.get("content").and_then(Value::as_str) {
            content.push_str(c);
        }
        if let Some(t) = ev.get("timings") {
            timings = t.clone();
        }
        if ev.get("stop") == Some(&json!(true)) || ["expert_trace", "experts_trace", "experts"].iter().any(|k| ev.get(*k).is_some_and(|v| !v.is_null())) {
            last = Some(ev);
        }
        Ok(())
    });
    let (status, _) = got.map_err(|f| match f {
        Fail::Stopped => ABORTED.to_string(),
        Fail::Lost(m) | Fail::Server(m) => m,
    })?;
    if status != 200 {
        return Err(format!("Brain Engine answered {status}."));
    }
    let j = last.unwrap_or(Value::Null);
    let raw = ["expert_trace", "experts_trace", "experts"].iter().find_map(|k| get(&j, k).filter(|v| !v.is_null())).cloned().unwrap_or(Value::Null);
    if !truthy(Some(&raw)) {
        return Err(NO_TRACE.into());
    }
    let pieces = match (get(&j, "tokens_text"), get(&j, "tokens")) {
        (Some(Value::Array(a)), _) => a.clone(),
        (_, Some(Value::Array(a))) if a.first().is_some_and(Value::is_object) => a.clone(),
        _ => vec![],
    };
    let (trace, tokens) = read_trace(&raw, pieces);
    let tps = js::number(get(&timings, "predicted_per_second"));
    Ok(Traced { answer: strip_thinking(&content), trace, tokens, tps: if tps.is_nan() { 0.0 } else { tps } })
}

// ---------------------------------------------------------------- the tally (lab-usage.js mergePeek, keepFromPeek)

/// `t.source || 'imatrix'`.
fn source_of(t: &Value) -> Value {
    get(t, "source").filter(|s| truthy(Some(s))).cloned().unwrap_or(json!("imatrix"))
}

/// A thing's counts, numbers as Number reads them.
fn rows_of(v: Option<&Value>) -> Vec<Option<Vec<f64>>> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| match r {
            Value::Array(a) => Some(a.iter().map(|x| js::number(Some(x))).collect()),
            x if truthy(Some(x)) => Some(vec![]),
            _ => None,
        })
        .collect()
}

fn rows_value(rows: &[Option<Vec<f64>>]) -> Value {
    Value::Array(rows.iter().map(|r| r.as_ref().map(|r| Value::Array(r.iter().map(|x| js::num(*x)).collect())).unwrap_or(Value::Null)).collect())
}

/// The old tally's things, or the TypeError Node's `old.things.<how>` throws when they aren't a list.
fn old_things(old: &Value, how: &str) -> Result<Vec<Value>, String> {
    match get(old, "things") {
        Some(Value::Array(a)) => Ok(a.clone()),
        None => Err(format!("Cannot read properties of undefined (reading '{how}')")),
        Some(Value::Null) => Err(format!("Cannot read properties of null (reading '{how}')")),
        Some(_) => Err(format!("old.things.{how} is not a function")),
    }
}

/// `old && old.brain?.sha256 === sha`.
fn same_brain(old: &Option<Value>, sha: &Value) -> bool {
    old.as_ref().is_some_and(|o| truthy(Some(o)) && o.pointer("/brain/sha256") == Some(sha))
}

/// mergePeek: new things into the tally (same brain file only); things from Peek inside stay.
pub fn merge_peek(old: &Option<Value>, brain: Value, things: Vec<Value>, engine: &str, when: &str) -> Result<Value, String> {
    let sha = get(&brain, "sha256").cloned().unwrap_or(Value::Null);
    let keep_old = if same_brain(old, &sha) {
        old_things(old.as_ref().unwrap(), "filter")?.into_iter().filter(|t| !things.iter().any(|n| get(n, "name") == get(t, "name") && source_of(n) == source_of(t))).collect()
    } else {
        vec![]
    };
    let all: Vec<Value> = keep_old.into_iter().chain(things).collect();
    let l = all.iter().map(|t| get(t, "counts").and_then(Value::as_array).map(Vec::len).unwrap_or(0)).max().unwrap_or(0);
    let mut total: Vec<Option<Vec<f64>>> = vec![None; l];
    for t in &all {
        let b = rows_of(get(t, "counts"));
        total = total
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let bi = b.get(i).cloned().flatten();
                if row.is_none() && bi.is_none() {
                    return None;
                }
                let base = row.clone().unwrap_or_else(|| vec![0.0; bi.as_ref().map(Vec::len).unwrap_or(0)]);
                Some(base.iter().enumerate().map(|(e, v)| v + bi.as_ref().and_then(|r| r.get(e)).copied().filter(|x| *x != 0.0 && !x.is_nan()).unwrap_or(0.0)).collect())
            })
            .collect();
    }
    let mut sources: Vec<Value> = vec![];
    for t in &all {
        let s = source_of(t);
        if !sources.contains(&s) {
            sources.push(s);
        }
    }
    Ok(json!({
        "brain": brain, "when": when, "engine": engine,
        "source": sources.iter().map(|s| js::string(Some(s))).collect::<Vec<_>>().join(","),
        "total": rows_value(&total), "things": all,
    }))
}

/// keepFromPeek: every expert used on anything tested, per layer, padded to one size with the busiest of the rest.
pub fn keep_from_peek(peek: &Value, name: &Value) -> Value {
    let total = rows_of(get(peek, "total"));
    let used = js::number(peek.pointer("/brain/expertUsed"));
    let k = total.iter().flatten().map(|r| r.iter().filter(|v| **v > 0.0).count() as f64).fold(if used == 0.0 || used.is_nan() { 1.0 } else { used }, f64::max);
    let layers: Vec<Option<Vec<usize>>> = total
        .iter()
        .map(|r| {
            r.as_ref().map(|r| {
                let mut rows: Vec<(f64, usize)> = r.iter().copied().zip(0..).collect();
                rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
                let mut ids: Vec<usize> = rows.into_iter().take(k as usize).map(|x| x.1).collect();
                ids.sort();
                ids
            })
        })
        .collect();
    let things = peek["things"].as_array().cloned().unwrap_or_default();
    let tokens: f64 = things.iter().map(|t| if truthy(get(t, "tokens")) { js::number(get(t, "tokens")) } else { 0.0 }).sum();
    let mut sources: Vec<String> = vec![];
    for t in &things {
        let s = js::string(Some(&source_of(t)));
        if !sources.contains(&s) {
            sources.push(s);
        }
    }
    json!({
        "name": name, "experts": js::num(k), "layers": keep_value(&layers), "source": sources.join(","),
        "things": things.iter().map(|t| get(t, "name").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(), "tokens": js::num(tokens),
        "brain": { "name": peek.pointer("/brain/name").cloned().unwrap_or(Value::Null), "sha256": peek.pointer("/brain/sha256").cloned().unwrap_or(Value::Null) },
    })
}

/// The brain's line in a tally: { name, sha256, experts, expertUsed, layers }, the facts that are there.
fn tally_brain(brain: &Value, sha: &str, facts: &Facts) -> Value {
    let mut o = Map::new();
    o.insert("name".into(), brain.get("name").cloned().unwrap_or(Value::Null));
    o.insert("sha256".into(), json!(sha));
    for (k, f) in [("experts", "experts"), ("expertUsed", "used"), ("layers", "layers")] {
        if let Some(v) = facts.get(f) {
            o.insert(k.into(), v.clone());
        }
    }
    Value::Object(o)
}

/// addToTally: a traced answer added to peek-counts.json (the thing "Peek inside", source "peek"), and the keep file
/// written again. Answers the tally's words and the keep file.
pub fn add_to_tally(cfg: &Value, brain: &Value, sha: &str, facts: &Facts, counts: &Counts, tokens: usize, when: &str) -> Result<(f64, PathBuf), String> {
    let old = read_peek(cfg, brain);
    let prev = if same_brain(&old, &json!(sha)) { old_things(old.as_ref().unwrap(), "find")?.into_iter().find(|t| get(t, "name") == Some(&json!(PEEK_THING)) && get(t, "source") == Some(&json!("peek"))) } else { None };
    let prev_rows = rows_of(prev.as_ref().and_then(|p| get(p, "counts")));
    let prev_raw: Vec<Value> = prev.as_ref().and_then(|p| get(p, "counts")).and_then(Value::as_array).cloned().unwrap_or_default();
    let sum: Vec<Value> = counts
        .iter()
        .enumerate()
        .map(|(li, row)| match row {
            Some(r) => Value::Array(r.iter().enumerate().map(|(e, v)| js::num(v + prev_rows.get(li).cloned().flatten().and_then(|p| p.get(e).copied()).filter(|x| *x != 0.0 && !x.is_nan()).unwrap_or(0.0))).collect()),
            None => prev_raw.get(li).filter(|x| truthy(Some(x))).cloned().unwrap_or(Value::Null),
        })
        .collect();
    let prev_tokens = prev.as_ref().map(|p| if truthy(get(p, "tokens")) { js::number(get(p, "tokens")) } else { 0.0 }).unwrap_or(0.0);
    let all_tokens = prev_tokens + tokens as f64;
    let thing = json!({ "name": PEEK_THING, "source": "peek", "tokens": js::num(all_tokens), "counts": sum });
    let mut peek = merge_peek(&old, tally_brain(brain, sha, facts), vec![thing], "Brain Engine", when)?;
    if let Some(t) = old.as_ref().and_then(|o| get(o, "tried")).filter(|t| truthy(Some(t))) {
        peek["tried"] = t.clone();
    }
    let file = usage_folder(cfg, brain).join("peek-counts.json");
    write_compact(&file, &peek).map_err(|e| e.to_string())?;
    let keep = keep_file_of(cfg, brain);
    write_compact(&keep, &keep_from_peek(&peek, brain.get("name").unwrap_or(&Value::Null))).map_err(|e| e.to_string())?;
    Ok((all_tokens, keep))
}

// ---------------------------------------------------------------- POST /api/lab/peek/ask (lab-peek-jobs.js peekAsk)

/// Lets go of Peek inside's job when the question ends, however it ends, and starts the idle timer (Node's finally).
struct PeekEnd {
    lab: crate::lab_run::Lab,
    id: String,
}

impl Drop for PeekEnd {
    fn drop(&mut self) {
        self.lab.end(&self.id);
        self.lab.arm_peek_idle();
    }
}

/// POST /api/lab/peek/ask: one question to the brain with Brain Engine's trace on; the experts each word lit, and
/// with `tally` the words added to the brain's tally.
pub fn peek_ask(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match ask(b, &bd, get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

fn ask(b: &Brain, bd: &Value, unload: bool) -> Result<Value, Reply> {
    let cfg = b.cfg();
    let m = &b.machine;
    let q = js::slice(js::trim(&js::squash_space(&js::string_or_empty(get(bd, "question")))), 500);
    if q.is_empty() {
        return Err(bad("Type a question to ask."));
    }
    let Some(brain) = brain_by_id(&cfg, m, Some(&json!(js::string_or_empty(get(bd, "brain"))))) else {
        return Err(bad("Pick a brain to peek inside."));
    };
    let facts = inspect(&brain).map_err(|e| bad(&e))?.filter(|f| truthy(f.get("experts")));
    let Some(facts) = facts else {
        return Err(bad(&format!("{} isn't a mixture-of-experts brain, so there's nothing to peek at.", tpl(brain.get("name")))));
    };
    let mut mask = get(bd, "mask").cloned().unwrap_or(Value::Null);
    if let Some(mc) = get(bd, "maskCounts").filter(|v| v.as_array().is_some_and(|a| !a.is_empty())) {
        // Keep only these: the lit-up set, padded to one size.
        let counts = counts_of(Some(mc))?;
        mask = keep_value(&keep_from_lit(&counts, js::number(facts.get("used"))));
    }
    let layers = if truthy(facts.get("engineLayers")) { js::number(facts.get("engineLayers")) } else { js::number(facts.get("layers")) };
    let experts = if facts.get("experts").is_some() { js::number(facts.get("experts")) } else { 1024.0 };
    let mut per_word = clean_per_word(get(bd, "perWord"), experts, if layers.is_nan() { 0.0 } else { layers }).map_err(|e| bad(&e))?;
    if per_word.is_number() && facts.get("used").is_some_and(|u| u.is_number() && u.as_f64() == per_word.as_f64()) {
        per_word = Value::Null;
    }
    let be = brain_engine(&cfg, m);
    if !be.found {
        return Err(bad(NO_ENGINE));
    }
    if b.lab.peek_trace_ok() == Some(false) {
        return Err(bad(NO_TRACE));
    }
    if !lab_on(&cfg) {
        return Err(bad(LAB_OFF));
    }
    if b.lab.busy() {
        return Err(bad(BUSY));
    }
    if cfg.get("session") == Some(&json!("light")) {
        return Err(bad(GAMING));
    }
    let gguf = js::string(brain.get("gguf"));
    if b.lab.peek_held().as_deref() != Some(gguf.as_str()) {
        b.lab.free_peek();
        if let Some(ask) = card_check(b, unload) {
            return Ok(ask);
        }
    }
    let stop = Signal::default();
    let id = format!("peek-{}", crate::helpers::base36(js::now_ms() as u64));
    if !b.lab.begin_quiet(Job { id: id.clone(), kind: "peek".into(), stop: stop.clone() }) {
        return Err(bad(BUSY));
    }
    let _end = PeekEnd { lab: b.lab.clone(), id };
    let res = (|| -> Result<Value, String> {
        let (port, place, mut sha) = match b.lab.peek_for(&gguf) {
            Some(x) => x,
            None => {
                let srv = start_server(&be.path, &gguf, Serve { ctx: Some(4096), ..Default::default() }, &child_env(b), &stop, &|_| {})?;
                let (p, pl) = b.lab.hold_peek(Peek { gguf: gguf.clone(), srv, sha: String::new() });
                (p, pl, String::new())
            }
        };
        let mut masked = false;
        let mut per_set = false;
        let got = (|| -> Result<Traced, String> {
            // The count first, so a mask that keeps fewer than it is refused with Brain Engine's own reason.
            if !per_word.is_null() {
                send_per_word(port, &per_word)?;
                per_set = true;
            }
            if mask.as_array().is_some_and(|a| !a.is_empty()) {
                let why = lab_cut::check_keep(&read_gguf(Path::new(&gguf))?, &mask);
                if !why.is_empty() {
                    return Err(why);
                }
                post_mask(port, &lab_cut::mask_for(&mask, &facts))?;
                masked = true;
            }
            ask_traced(port, &q, &stop)
        })();
        if masked {
            let _ = post_mask(port, &Value::Null);
        }
        if per_set {
            let _ = send_per_word(port, &Value::Null);
        }
        let got = got?;
        b.lab.set_peek_trace_ok(true);
        let layers_n = js::number(facts.get("layers"));
        let t = tally_trace(&got.trace, &got.tokens, n0(&facts, "experts") as usize, if layers_n.is_nan() { 0 } else { layers_n as usize });
        let mut tallied = Value::Null;
        if truthy(get(bd, "tally")) {
            if sha.is_empty() {
                sha = sha256_file(Path::new(&gguf), &stop)?;
                b.lab.set_peek_sha(&gguf, &sha);
            }
            let (tokens, keep) = add_to_tally(&cfg, &brain, &sha, &facts, &t.counts, t.words.len(), &today(js::now_ms()))?;
            tallied = json!({ "tokens": js::num(tokens), "keepFile": basename(&js::ps(&keep)) });
        }
        let used = facts.get("used").filter(|u| truthy(Some(u))).cloned().unwrap_or(Value::Null);
        let share = if truthy(facts.get("expertShare")) { js::number(facts.get("expertShare")) } else { 0.7 };
        Ok(json!({
            "answer": got.answer, "words": t.words,
            "lit": Value::Array(t.lit.iter().map(|r| r.as_ref().map(|x| json!(x)).unwrap_or(Value::Null)).collect()),
            "counts": rows_value(&t.counts), "used": t.used, "share": js::num(t.share),
            "tps": js::num(js::round(got.tps * 10.0) / 10.0), "where": place, "masked": masked, "perWord": per_word, "ownPerWord": used,
            "perWordGuess": if per_word.is_null() { String::new() } else { speed_guess_words(js::number(facts.get("used")), &per_word, share) },
            "tallied": tallied,
        }))
    })();
    res.map_err(|e| {
        if e == NO_TRACE {
            b.lab.set_peek_trace_ok(false);
            b.lab.free_peek();
        }
        bad(&e)
    })
}

/// POST /api/lab/peek/stop: lab.js freePeek.
pub fn peek_stop(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    b.lab.free_peek();
    Reply::ok(json!({ "stopped": true }))
}

// ---------------------------------------------------------------- the expert switch (lab-switch.js)

const OFF_F32: f32 = -1e30;
const OFF_F16: u16 = 0xfbff; // -65504

struct Bias {
    layer: u64,
    offset: u64,
    kind: u32,
    experts: u64,
}

fn width(kind: u32) -> u64 {
    if kind == 0 {
        4
    } else {
        2
    }
}

/// routerBias: the router bias of every layer (one F32 or F16 row), sorted by layer, or None.
fn bias_rows(g: &Gguf) -> Option<Vec<Bias>> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^blk\.(\d+)\.ffn_gate_inp\.bias$").unwrap());
    let mut out: Vec<Bias> = g
        .tensors
        .iter()
        .filter_map(|t| {
            let c = re.captures(&t.name)?;
            if (t.kind != 0 && t.kind != 1) || t.dims.len() != 1 {
                return None;
            }
            Some(Bias { layer: js::str_number(&c[1]) as u64, offset: g.data_start as u64 + t.offset, kind: t.kind, experts: t.dims[0] })
        })
        .collect();
    if out.is_empty() {
        return None;
    }
    out.sort_by_key(|b| b.layer);
    Some(out)
}

fn side_file(file: &str) -> PathBuf {
    PathBuf::from(format!("{file}.experts-off.json"))
}

fn io_words(e: std::io::Error, syscall: &str, file: &Path) -> String {
    crate::lab_gguf::node_error(&e, syscall, Some(file))
}

/// offFromKeep: which experts a keep list leaves off, layer by layer.
fn off_from_keep(bias: &[Bias], keep: &Value, used: f64) -> Result<BTreeMap<u64, Vec<u64>>, String> {
    let mut off = BTreeMap::new();
    for b in bias {
        let Some(k) = keep.as_array().and_then(|a| a.get(b.layer as usize)).and_then(Value::as_array) else { continue };
        let mut ids: Vec<u64> = vec![];
        for x in k {
            let e = js::number(Some(x));
            if e.is_finite() && e == e.trunc() && e >= 0.0 && e < b.experts as f64 && !ids.contains(&(e as u64)) {
                ids.push(e as u64);
            }
        }
        if (ids.len() as f64) < used.max(1.0) {
            return Err(format!("Layer {} would keep {} experts, but the brain uses {} for every word, so it needs at least that many.", b.layer, ids.len(), js::num_text(used)));
        }
        let o: Vec<u64> = (0..b.experts).filter(|e| !ids.contains(e)).collect();
        if !o.is_empty() {
            off.insert(b.layer, o);
        }
    }
    if off.is_empty() {
        return Err("That keep list keeps every expert, so there's nothing to switch off.".into());
    }
    Ok(off)
}

fn read_side(file: &str) -> Option<Value> {
    js::read_json_strict(&side_file(file))
}

fn other_copy(saved: &Option<Value>, size: u64) -> bool {
    saved.as_ref().and_then(|s| get(s, "size")).filter(|v| truthy(Some(v))).is_some_and(|v| v.as_f64() != Some(size as f64))
}

/// switchOff: the experts not in `keep` switched off in the file, starting again from the first values.
pub fn switch_off(file: &str, keep: &Value, used: f64, when: &str) -> Result<Value, String> {
    let path = Path::new(file);
    let g = read_gguf(path)?;
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path).map_err(|e| io_words(e, "open", path))?;
    let bias = bias_rows(&g).ok_or("This brain's router has no bias, so experts can't be switched off in the file. Use Cut these out, or Brain Engine's live switch.")?;
    let off = off_from_keep(&bias, keep, used)?;
    let saved = read_side(file);
    if other_copy(&saved, g.size) {
        return Err(format!("The file beside this brain belongs to a different copy of it. Delete {} first.", js::ps(&side_file(file))));
    }
    let mut first: Map<String, Value> = match &saved {
        Some(s) if get(s, "v") == Some(&json!(1)) && truthy(get(s, "first")) => get(s, "first").and_then(Value::as_object).cloned().unwrap_or_default(),
        _ => Map::new(),
    };
    for b in &bias {
        let k = b.layer.to_string();
        if !first.get(&k).is_some_and(|v| truthy(Some(v))) {
            let mut row = vec![0u8; (b.experts * width(b.kind)) as usize];
            f.seek(SeekFrom::Start(b.offset)).map_err(|e| e.to_string())?;
            let n = f.read(&mut row).map_err(|e| e.to_string())?;
            row[n..].iter_mut().for_each(|x| *x = 0);
            first.insert(k, json!(crate::storybook::base64(&row)));
        }
    }
    let mut first = Value::Object(first);
    js::normalize(&mut first);
    let off_json: Map<String, Value> = off.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    // The first values go on the drive before anything in the brain changes.
    let note = json!({ "v": 1, "when": when, "size": g.size, "first": first, "off": off_json });
    std::fs::write(side_file(file), note.to_string()).map_err(|e| io_words(e, "open", &side_file(file)))?;
    for b in &bias {
        let mut row = crate::crypto::base64_decode(&js::string(first.get(b.layer.to_string())));
        let w = width(b.kind) as usize;
        for &e in off.get(&b.layer).into_iter().flatten() {
            let at = e as usize * w;
            if at + w > row.len() {
                return Err(format!("The offset is out of range. It must be >= 0 and <= {}. Received {at}", row.len().saturating_sub(w)));
            }
            if b.kind == 0 {
                row[at..at + 4].copy_from_slice(&OFF_F32.to_le_bytes());
            } else {
                row[at..at + 2].copy_from_slice(&OFF_F16.to_le_bytes());
            }
        }
        f.seek(SeekFrom::Start(b.offset)).and_then(|_| f.write_all(&row)).map_err(|e| e.to_string())?;
    }
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(switch_state(file))
}

/// switchOn: exactly what was there put back, then the note beside the brain removed.
pub fn switch_on(file: &str) -> Result<(), String> {
    let saved = read_side(file);
    let Some(first) = saved.as_ref().and_then(|s| get(s, "first")).filter(|v| truthy(Some(v))).cloned() else { return Ok(()) };
    let path = Path::new(file);
    let g = read_gguf(path)?;
    if other_copy(&saved, g.size) {
        return Err("The file beside this brain belongs to a different copy of it, so I left the brain as it is.".into());
    }
    let bias = bias_rows(&g).unwrap_or_default();
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path).map_err(|e| io_words(e, "open", path))?;
    for b in &bias {
        let Some(v) = get(&first, &b.layer.to_string()).filter(|v| truthy(Some(v))) else { continue };
        let row = crate::crypto::base64_decode(&js::string(Some(v)));
        f.seek(SeekFrom::Start(b.offset)).and_then(|_| f.write_all(&row)).map_err(|e| e.to_string())?;
    }
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    let _ = std::fs::remove_file(side_file(file));
    Ok(())
}

fn switch_view(gguf: &str) -> Value {
    let can = router_bias(gguf);
    json!({ "can": can, "state": if can { switch_state(gguf) } else { Value::Null } })
}

/// POST /api/lab/peek/switch: experts switched off in the brain file (brains whose router has a bias), or all back on.
pub fn peek_switch(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let counts = get(&bd, "counts").filter(|v| v.is_array());
    match switch(b, &bd, counts, get(&bd, "back") == Some(&json!(true)), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(r) => r,
    }
}

fn switch(b: &Brain, bd: &Value, counts: Option<&Value>, back: bool, unload: bool) -> Result<Value, Reply> {
    let cfg = b.cfg();
    let m = &b.machine;
    let id = js::string_or_empty(get(bd, "brain"));
    let Some(brain) = brain_by_id(&cfg, m, Some(&json!(id))) else {
        return Err(bad("Pick a brain first."));
    };
    if !lab_on(&cfg) {
        return Err(bad(LAB_OFF));
    }
    if b.lab.busy() {
        return Err(bad(BUSY));
    }
    b.lab.free_peek();
    // The brain file changes, so nothing may have it loaded: Bob's own brain is let go first.
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let gguf = js::string(brain.get("gguf"));
    if back {
        switch_on(&gguf).map_err(|e| bad(&e))?;
        return Ok(json!({ "switch": switch_view(&gguf) }));
    }
    let facts = inspect(&brain).map_err(|e| bad(&e))?;
    let (file, _) = keep_file_for(&cfg, m, Some(&json!(id)), counts)?;
    let layers = js::read_json_strict(&file).and_then(|j| get(&j, "layers").cloned()).unwrap_or(Value::Null);
    if !layers.is_array() {
        return Err(bad("That keep list has no layers in it."));
    }
    // From the brain as it came, so a new list replaces the last one.
    switch_on(&gguf).map_err(|e| bad(&e))?;
    let used = facts.as_ref().map(|f| js::number(f.get("used"))).filter(|u| *u != 0.0 && !u.is_nan()).unwrap_or(1.0);
    switch_off(&gguf, &layers, used, &today(js::now_ms())).map_err(|e| bad(&e))?;
    Ok(json!({ "switch": switch_view(&gguf) }))
}

// ---------------------------------------------------------------- POST /api/lab/usage/start (lab-usage.js)

const MAX_TEXT: usize = 4 << 20;
const SKIP_DIRS: [&str; 9] = ["node_modules", "AppData", "Binaries", "Intermediate", "DerivedDataCache", "Saved", "__pycache__", "dist", "build"];

/// One thing to count on.
struct Thing {
    name: Value,
    text: String,
    short: bool,
}

fn text_ext() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"(?i)\.(txt|md|markdown|rst|html?|css|js|mjs|cjs|ts|tsx|jsx|json|jsonl|py|c|cc|cpp|h|hpp|cs|java|kt|kts|rs|go|rb|php|lua|sh|ps1|bat|cmd|sql|xml|yaml|yml|toml|ini|cfg|uproject|uplugin|gd|swift|m|mm)$").unwrap()
    })
}

/// The quiz part as the brain sees it (Qwen's chat layout), the tool list included for the tools part.
fn quiz_text(part: &str) -> String {
    let t = crate::lab_quiz::tables();
    let sys = if part == "tools" { format!("<|im_start|>system\n{}\nYou can call these tools:\n{}<|im_end|>\n", js::string(t.pointer("/entry/system")), t.pointer("/entry/tools").cloned().unwrap_or(Value::Null)) } else { String::new() };
    t["quiz"][part]
        .as_array()
        .into_iter()
        .flatten()
        .map(|it| {
            let q = get(it, "q").or_else(|| it.get(0));
            format!("{sys}<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n", js::string(q))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// walkText: the text files of a file or folder (four folders deep, 4 MB of text in all), in name order.
fn walk_text(root: &Path, out: &mut Vec<String>, left: &mut usize, depth: usize) {
    if *left == 0 || depth > 4 {
        return;
    }
    let Ok(st) = std::fs::metadata(root) else { return };
    if st.is_file() {
        if !text_ext().is_match(&root.to_string_lossy()) || st.len() as usize > MAX_TEXT {
            return;
        }
        if let Ok(b) = std::fs::read(root) {
            let t = js::slice(&String::from_utf8_lossy(&b), *left);
            *left = left.saturating_sub(js::len16(&t));
            out.push(t);
        }
        return;
    }
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    for n in names {
        if n.starts_with('.') || SKIP_DIRS.contains(&n.as_str()) {
            continue;
        }
        walk_text(&root.join(&n), out, left, depth + 1);
        if *left == 0 {
            break;
        }
    }
}

/// thingTexts: one text per quiz part, chats, each skill of a lesson set, or a file or folder.
fn thing_texts(cfg: &Value, ids: &[String], file: Option<&Value>) -> Result<Vec<Thing>, String> {
    let mut seen: Vec<&String> = vec![];
    for id in ids {
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    let t = crate::lab_quiz::tables();
    let data = PathBuf::from(js::string_or_empty(cfg.get("dataDir")));
    let mut out = vec![];
    for id in seen.into_iter().take(12) {
        if let Some(part) = id.strip_prefix("quiz:").filter(|p| t["quiz"].get(*p).is_some()) {
            out.push(Thing { name: t["parts"][part].clone(), text: quiz_text(part), short: true });
        } else if id == "chats" {
            let by = lab_cut::lesson_skills(&data, &json!({ "kind": "chats" }))?;
            let text = by.iter().flat_map(|x| x.1.iter().cloned()).collect::<Vec<_>>().join("\n");
            if text.is_empty() {
                return Err("There are no saved chats with Bob to count on yet.".into());
            }
            out.push(Thing { name: json!("Your chats"), text: js::slice(&text, MAX_TEXT), short: false });
        } else if let Some(set_id) = id.strip_prefix("set:") {
            let set = crate::lab::lesson_sets(cfg).into_iter().find(|s| get(s, "id") == Some(&json!(set_id))).ok_or("That lesson set isn't here any more.")?;
            for (skill, parts) in lab_cut::lesson_skills(&data, &json!({ "kind": "file", "file": set["file"] }))? {
                out.push(Thing { name: json!(skill), text: js::slice(&parts.join("\n"), MAX_TEXT), short: false });
            }
        } else if id == "path" {
            let raw = js::string_or_empty(file);
            let p = js::trim(&raw);
            let p = p.strip_prefix('"').unwrap_or(p);
            let p = p.strip_suffix('"').unwrap_or(p);
            // Node reads a relative path from its own working folder; Lightsmith takes whole paths only.
            if p.is_empty() || !js::is_abs(p) || !js::exists(Path::new(p)) {
                return Err("Pick a file or folder that's on this replicant matrix.".into());
            }
            let mut parts = vec![];
            let mut left = MAX_TEXT;
            walk_text(Path::new(p), &mut parts, &mut left, 0);
            let text = parts.join("\n\n");
            if js::len16(&text) < 2000 {
                return Err("That file or folder has too little text Bob can read (plain text and code files; Word and PDF files need saving as text first).".into());
            }
            let b = basename(p);
            out.push(Thing { name: json!(if b.is_empty() { p.to_string() } else { b }), text, short: false });
        }
    }
    Ok(out)
}

/// countShape: the counter's context and chunk count for a text (about 4 characters a word-piece); a short text is
/// repeated until the counter has enough to read.
fn count_shape(text: &str, max_chunks: f64) -> (String, u64, f64, bool) {
    let len = js::len16(text) as f64;
    let guess = len / 4.0;
    let ctx: u64 = if guess < 8192.0 {
        512
    } else if guess < 65536.0 {
        2048
    } else {
        4096
    };
    let mut t = text.to_string();
    let mut tl = len;
    while tl / 4.0 < 2.0 * ctx as f64 {
        t.push('\n');
        t.push_str(text);
        tl += 1.0 + len;
    }
    let chunks = (tl / 4.0 / ctx as f64).floor().min(max_chunks).max(1.0);
    let repeated = t != text;
    (t, ctx, chunks, repeated)
}

/// lab-usage.js run: a program to its end, the last 4000 characters of what it wrote to stderr kept.
fn run_counter(exe: &Path, args: &[String], env: &[(String, String)], stop: &Signal, log: Log) -> Result<(), String> {
    let name = crate::lab_run::base(exe);
    log(&format!("{name} {}", args.join(" ")));
    let mut c = command(exe, args, env).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start {name}: {}", crate::runner::spawn_words(&js::ps(exe), &e)))?;
    let tail = Arc::new(Mutex::new(String::new()));
    let h = pipe_into(c.stderr.take(), tail.clone(), 4000);
    let code = loop {
        if stop.aborted() {
            let _ = c.kill();
            let _ = c.wait();
            break None;
        }
        match c.try_wait() {
            Ok(Some(st)) => break st.code(),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break None,
        }
    };
    if let Some(h) = h {
        let _ = h.join();
    }
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    if code == Some(0) {
        return Ok(());
    }
    let t = crate::runner::tail(&tail.lock().unwrap_or_else(|e| e.into_inner()), 4000);
    log(&t);
    let last = js::trim(&t).split('\n').next_back().unwrap_or("").to_string();
    Err(format!("{name} stopped: {}", if last.is_empty() { format!("code {}", code.map(|c| c.to_string()).unwrap_or_else(|| "null".into())) } else { last }))
}

/// POST /api/lab/usage/start: the usage map, counted on the things ticked (lab-usage.js startUsage).
pub fn usage_start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.");
    }
    let bd = body(c);
    match start_usage(b, &bd, get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => bad(&e),
    }
}

fn start_usage(b: &Brain, req: &Value, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    let m = &b.machine;
    preflight(b, &cfg)?;
    let brain = get(req, "brain").and_then(|id| brain_by_id(&cfg, m, Some(id))).ok_or("Pick a brain to measure.")?;
    let facts = inspect(&brain)?.filter(|f| truthy(f.get("experts"))).ok_or_else(|| format!("{} isn't a mixture-of-experts brain, so there are no experts to count.", tpl(brain.get("name"))))?;
    let ids: Vec<String> = js::concat_list(get(req, "things")).iter().map(|v| js::string(Some(v))).collect();
    if ids.is_empty() {
        return Err("Tick at least one thing to test it on.".into());
    }
    let im = tool(&cfg, m, "llama-imatrix");
    if !im.found {
        return Err(format!("{} isn't in the built-in engine's folder. Settings, Engines: the built-in engine has it; download the engine again if it's missing.", crate::lab_run::base(&im.path)));
    }
    let try_without = get(req, "tryWithout") == Some(&json!(true));
    if try_without && !brain_engine(&cfg, m).found {
        return Err("Trying without the cold and faint experts needs Brain Engine, Bob's Lab engine. Get it in Settings > Engines: Brain Engine (test build).".into());
    }
    let things = thing_texts(&cfg, &ids, get(req, "file"))?;
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let bname = tpl(brain.get("name"));
    let mut steps = vec![json!({ "id": "fingerprint", "label": format!("Fingerprint {bname}") })];
    for t in &things {
        steps.push(json!({ "id": "count", "label": format!("Count which experts {} uses", tpl(Some(&t.name))), "thing": t.name }));
    }
    if try_without {
        steps.push(json!({ "id": "try", "label": "Try it without the cold and faint experts" }));
    }
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let mut run = Map::new();
    run.insert("id".into(), json!(id));
    run.insert("kind".into(), json!("usage"));
    run.insert("name".into(), json!(format!("Usage map of {bname}")));
    run.insert("from".into(), brain.get("id").cloned().unwrap_or(Value::Null));
    run.insert("fromName".into(), brain.get("name").cloned().unwrap_or(Value::Null));
    if let Some(gb) = facts.get("sizeGB") {
        run.insert("fromGB".into(), gb.clone());
    }
    run.insert("state".into(), json!("running"));
    run.insert("at".into(), js::num(now));
    run.insert("steps".into(), Value::Array(steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect()));
    run.insert("progress".into(), json!(0));
    let run = Value::Object(run);
    let n = js::number(get(req, "chunks"));
    let chunks = (if n == 0.0 || n.is_nan() { 200.0 } else { n }).clamp(10.0, 400.0);
    // Node lets Peek inside's engine stay loaded here (startUsage has no freePeek), and so does this.
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "usage".into(), stop: stop.clone() }) {
        return Err(BUSY.into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-usage".into())
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            go_usage(&twin, &rid, &brain, &facts, &things, &steps, chunks, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

#[allow(clippy::too_many_arguments)]
fn go_usage(b: &Brain, id: &str, brain: &Value, facts: &Facts, things: &[Thing], steps: &[Value], chunks: f64, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let dir = usage_folder(&cfg, brain);
    let _ = std::fs::create_dir_all(&dir);
    let log_dir = dir.clone();
    let log_fn = move |t: &str| {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join("usage.log")) {
            let _ = writeln!(f, "{} {t}", js::iso_time(js::now_ms()));
        }
    };
    let log: Log = &log_fn;
    let gguf = js::string(brain.get("gguf"));
    let name = format!("Usage map of {}", tpl(brain.get("name")));
    let mut counted: Vec<Value> = vec![];
    let mut sha = String::new();
    let mut repeated: Vec<String> = vec![];
    let brain_line = |sha: &str| tally_brain(brain, sha, facts);
    let res = (|| -> Result<(), String> {
        for (i, s) in steps.iter().enumerate() {
            let t0 = Instant::now();
            let pct = js::round(100.0 * i as f64 / steps.len() as f64);
            lab.tell(b, &cfg, id, |r| {
                r["step"] = s["id"].clone();
                r["stepLabel"] = s["label"].clone();
                r["steps"][i]["state"] = json!("running");
                r["progress"] = js::num(pct);
            });
            match s["id"].as_str().unwrap_or("") {
                "fingerprint" => sha = sha256_file(Path::new(&gguf), stop)?,
                "count" => {
                    let th = things.iter().find(|t| t.name == s["thing"]).ok_or("Cannot read properties of undefined (reading 'text')")?;
                    let (text, ctx, n, rep) = count_shape(&th.text, chunks);
                    if rep || th.short {
                        repeated.push(tpl(Some(&th.name)));
                    }
                    let slug = slug_of(Some(&th.name));
                    let corpus = dir.join(format!("text-{slug}.txt"));
                    let counts_file = dir.join(format!("counts-{slug}.gguf"));
                    std::fs::write(&corpus, &text).map_err(|e| e.to_string())?;
                    let exe = tool(&cfg, &b.machine, "llama-imatrix").path;
                    let args: Vec<String> = vec!["-m".into(), gguf.clone(), "-f".into(), js::ps(&corpus), "-o".into(), js::ps(&counts_file), "-c".into(), ctx.to_string(), "--chunks".into(), js::num_text(n)];
                    let env = child_env(b);
                    let ran = run_counter(&exe, &[args.clone(), vec!["--fit".into(), "on".into()]].concat(), &env, stop, log).or_else(|e| if stop.aborted() { Err(e) } else { run_counter(&exe, &[args, vec!["-ngl".into(), "0".into()]].concat(), &env, stop, log) });
                    ran?;
                    let c = lab_cut::read_counts(&counts_file)?;
                    let _ = std::fs::remove_file(&corpus);
                    if !c.iter().any(Option::is_some) {
                        return Err("llama-imatrix gave no per-expert counts. The built-in engine may be too old for that; update it in Settings, Engines.".into());
                    }
                    let ints: Vec<Option<Vec<f64>>> = c.iter().map(|r| r.as_ref().map(|r| r.iter().map(|v| js::round(*v)).collect())).collect();
                    let first: f64 = ints.iter().flatten().next().map(|r| r.iter().sum()).unwrap_or(0.0);
                    let used = n0(facts, "used");
                    let tokens = js::round(first / if used == 0.0 { 1.0 } else { used });
                    counted.push(json!({ "name": th.name, "source": "imatrix", "tokens": js::num(tokens), "counts": rows_value(&ints) }));
                }
                "try" => {
                    let peek = merge_peek(&read_peek(&cfg, brain), brain_line(&sha), counted.clone(), "llama.cpp", "")?;
                    let lists = usage_lists(&peek, &[]).map_err(|r| js::string(r.body.get("error")))?;
                    let total = rows_of(get(&peek, "total"));
                    let mut off: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
                    for l in lists["perLayer"].as_array().into_iter().flatten() {
                        let ids: Vec<u64> = l["cold"].as_array().into_iter().chain(l["faint"].as_array()).flatten().filter_map(Value::as_u64).collect();
                        off.insert(l["layer"].as_u64().unwrap_or(0), ids);
                    }
                    let keep: Vec<Option<Vec<usize>>> = total.iter().enumerate().map(|(li, r)| r.as_ref().map(|r| (0..r.len()).filter(|e| !off.get(&(li as u64)).is_some_and(|o| o.contains(&(*e as u64)))).collect())).collect();
                    let used = n0(facts, "used");
                    if keep.iter().flatten().any(|k| (k.len() as f64) < used) {
                        return Err("Switching the cold and faint experts off would leave too few in a layer for this brain to run.".into());
                    }
                    let mask = lab_cut::mask_for(&keep_value(&keep), facts);
                    let progress = |x: f64| {
                        let r = lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x)));
                        lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
                    };
                    let (full, masked) = try_masked(b, &gguf, &mask, stop, log, &progress)?;
                    let off_n = js::number(lists.get("cold")) + js::number(lists.get("faint"));
                    lab.update(&cfg, id, |r| {
                        let mut rep = r.get("report").and_then(Value::as_object).cloned().unwrap_or_default();
                        rep.insert("tried".into(), json!({ "full": full["score"], "masked": masked["score"], "off": js::num(off_n) }));
                        r["report"] = Value::Object(rep);
                    });
                }
                _ => {}
            }
            let ms = t0.elapsed().as_millis() as u64;
            lab.tell(b, &cfg, id, |r| {
                r["steps"][i]["state"] = json!("done");
                r["steps"][i]["ms"] = json!(ms);
            });
        }
        let tried = lab.runs(&cfg).into_iter().find(|r| r["id"] == json!(id)).and_then(|r| r.pointer("/report/tried").cloned());
        let mut peek = merge_peek(&read_peek(&cfg, brain), brain_line(&sha), counted.clone(), "llama.cpp", &today(js::now_ms()))?;
        if let Some(t) = &tried {
            peek["tried"] = t.clone();
        }
        write_compact(&dir.join("peek-counts.json"), &peek).map_err(|e| e.to_string())?;
        write_compact(&keep_file_of(&cfg, brain), &keep_from_peek(&peek, brain.get("name").unwrap_or(&Value::Null))).map_err(|e| e.to_string())?;
        let lists = usage_lists(&peek, &[]).map_err(|r| js::string(r.body.get("error")))?;
        let things_n = peek["things"].as_array().map(Vec::len).unwrap_or(0);
        lab.tell(b, &cfg, id, |r| {
            let mut rep = r.get("report").and_then(Value::as_object).cloned().unwrap_or_default();
            rep.insert("usage".into(), json!({ "things": things_n, "cold": lists["cold"], "faint": lists["faint"], "coldShare": lists["coldShare"] }));
            r["report"] = Value::Object(rep);
            if !repeated.is_empty() {
                let many = repeated.len() > 1;
                r["notes"] = json!([format!(
                    "{} {} short, so Bob read {} several times over. The map shows which experts {}, not how much.",
                    repeated.join(", "),
                    if many { "were" } else { "was" },
                    if many { "them" } else { "it" },
                    if many { "they use" } else { "it uses" }
                )]);
            }
            r["state"] = json!("done");
            r["step"] = json!("");
            r["stepLabel"] = json!("");
            r["progress"] = json!(100);
        });
        // Node lets go of the job in the same tick as this event, so nothing sees it busy after.
        lab.end(id);
        lab.broadcast(b, json!({ "type": "lab-done", "name": name, "ok": true }));
        Ok(())
    })();
    if let Err(e) = res {
        crate::lab_run::fail(b, (id, &name), &e, stop, "You stopped it. Nothing was saved.", log);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn experts_per_word_cleaned_as_node_does() {
        assert_eq!(clean_per_word(Some(&json!("6")), 32.0, 4.0), Ok(json!(6)));
        assert_eq!(clean_per_word(Some(&json!(" 6, 6 ,4 4")), 32.0, 4.0), Ok(json!([6, 6, 4, 4])));
        assert_eq!(clean_per_word(Some(&json!([4, 4, 4, 4])), 32.0, 4.0), Ok(json!(4)));
        assert_eq!(clean_per_word(Some(&json!([0, null, 0, 0])), 32.0, 4.0), Ok(Value::Null));
        assert_eq!(clean_per_word(Some(&json!(0)), 32.0, 4.0), Ok(Value::Null));
        assert_eq!(clean_per_word(None, 32.0, 4.0), Ok(Value::Null));
        assert_eq!(clean_per_word(Some(&json!("6a")), 32.0, 4.0).unwrap_err(), "Experts per word is a whole number, or one per layer with commas (for example 6,6,4,4).");
        assert_eq!(clean_per_word(Some(&json!(40)), 32.0, 4.0).unwrap_err(), "Experts per word goes from 1 to 32, the experts this brain has in a layer.");
        assert_eq!(clean_per_word(Some(&json!(2.5)), 1024.0, 0.0).unwrap_err(), "Experts per word goes from 1 to 1024.");
        assert_eq!(clean_per_word(Some(&json!([1, 2])), 32.0, 4.0).unwrap_err(), "That list has 2 counts, this brain has 4 layers. Give one count, or one per layer.");
        assert_eq!(clean_per_word(Some(&json!([])), 32.0, 4.0).unwrap_err(), "That list of experts per word is empty or too long.");
    }

    #[test]
    fn the_speed_guess_in_words() {
        assert_eq!(speed_guess_words(8.0, &json!(4), 0.7), "about 54% faster at writing (a guess)");
        assert_eq!(speed_guess_words(8.0, &json!(12), 0.7), "about 26% slower at writing (a guess)");
        assert_eq!(speed_guess_words(8.0, &json!([8, 0]), 0.7), "");
        assert_eq!(speed_guess_words(0.0, &json!(4), 0.7), "");
    }

    #[test]
    fn a_trace_read_and_tallied() {
        let raw = json!({ "rows": [{ "t": "Hi", "e": [[0, 1], [2, 3]] }, { "t": " there", "e": [[1, 2], [3, 0]] }, { "t": "!", "e": [[1, 3], [0, 1]] }], "n_prompt": 2, "last": "." });
        let (trace, tokens) = read_trace(&raw, vec![]);
        assert_eq!(trace, json!([[[1, 2], [3, 0]], [[1, 3], [0, 1]]]));
        assert_eq!(tokens, vec![json!("!"), json!(".")]);
        let t = tally_trace(&trace, &tokens, 4, 2);
        assert_eq!(rows_value(&t.counts), json!([[0, 2, 1, 1], [2, 1, 0, 1]]));
        assert_eq!(t.lit, vec![Some(vec![1, 2, 3]), Some(vec![0, 1, 3])]);
        assert_eq!(t.words, vec![json!({ "text": "!", "layers": [[1, 2], [3, 0]] }), json!({ "text": ".", "layers": [[1, 3], [0, 1]] })]);
        assert_eq!((t.used, t.share), (6, 75.0));
        // Ids that aren't whole numbers go; text that reads as one counts; a layer past the brain's grows the list.
        let t = tally_trace(&json!([[["1", -1, 1.5, null], [], [7]]]), &[json!({ "piece": "a" })], 2, 1);
        assert_eq!(rows_value(&t.counts), json!([[1, 1], [0, 0], [0, 0, 0, 0, 0, 0, 0, 1]]));
        assert_eq!(t.words[0]["text"], "a");
    }

    #[test]
    fn tallies_merge_and_keep_as_node_does() {
        let old = Some(json!({ "brain": { "sha256": "x" }, "things": [{ "name": "a", "counts": [[1, 0, 0], null] }, { "name": "b", "source": "peek", "counts": [[0, 2, 0], [1, 1, 1]] }] }));
        let p = merge_peek(&old, json!({ "name": "B", "sha256": "x", "expertUsed": 1 }), vec![json!({ "name": "a", "source": "imatrix", "tokens": 5, "counts": [[0, 0, 3], [0, 0, 4]] })], "llama.cpp", "2026-12-03").unwrap();
        assert_eq!(p["total"], json!([[0, 2, 3], [1, 1, 5]]));
        assert_eq!(p["source"], "peek,imatrix");
        assert_eq!(p["things"].as_array().unwrap().len(), 2);
        let k = keep_from_peek(&p, &json!("B"));
        assert_eq!(k["experts"], 3);
        assert_eq!(k["layers"], json!([[0, 1, 2], [0, 1, 2]]));
        assert_eq!(k["tokens"], 5);
        // Another brain file: the old things go.
        let p = merge_peek(&old, json!({ "sha256": "y" }), vec![], "llama.cpp", "").unwrap();
        assert_eq!((p["total"].clone(), p["things"].clone()), (json!([]), json!([])));
    }

    #[test]
    fn a_short_text_is_read_several_times() {
        let (t, ctx, chunks, rep) = count_shape("abcd", 200.0);
        assert_eq!((ctx, rep), (512, true));
        assert_eq!(js::len16(&t), 4 + 819 * 5);
        assert_eq!(chunks, 2.0);
        let long = "x".repeat(40000);
        let (t, ctx, chunks, rep) = count_shape(&long, 3.0);
        assert_eq!((t.len(), ctx, chunks, rep), (40000, 2048, 3.0, false));
    }
}
