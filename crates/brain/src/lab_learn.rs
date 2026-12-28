// The Learn tab's experiments and Guard rails practice's sandbox turn, on the brain Bob has loaded now
// (lab-learn.js learnBrain, cleanLearn, tokenize, nextWords, tryTemperature and runLearn; lab-routes.js guardChat).
// Nothing is written. Each is a short call to Bob's own engine: /tokenize (and /detokenize for an older engine),
// /completion with n_probs, or one chat turn.
//
// Group "lab-jobs", cut-over: "the brain Bob has loaded" is the brain Lightsmith's own engine holds (the chat desk's
// link), which only exists once the agent group runs. Asked from any device, as in Node.
//
// Brain calls (PORT.md): a connect timeout only, never a limit on the whole request; a quiet engine is asked /health
// before it is called lost (agent/stream.rs). /completion and the chat turn are streamed; Node waits for one answer
// with a limit of 120 seconds (180 for the chat turn). Thinking is off for the chat turn, as Node asks.

use crate::agent::jsre;
use crate::agent::stream::{self, Fail, Wait};
use crate::js::{self, get, truthy};
use crate::lab::lab_on;
use crate::lab_jobs::body;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::sync::atomic::AtomicBool;

/// lab-learn.js MAX_TEXT, TOP_N, TRIES and TRY_WORDS.
const MAX_TEXT: usize = 2000;
const TOP_N: usize = 10;
const TRIES: u64 = 3;
const TRY_WORDS: u64 = 20;
const SAMPLERS: [&str; 4] = ["top_k", "top_p", "min_p", "temperature"];

/// Which brain the cards can use now (learnBrain): `{ ready, why, wake, busy }` when none, else ready with where it
/// answers, its name and the chat memory it was loaded with.
pub struct Learn {
    pub ready: bool,
    pub why: String,
    pub wake: bool,
    pub busy: bool,
    pub port: u16,
    pub model: String,
    pub ctx: u64,
}

/// learnBrain. Bob's engine must be his own (cfg.engine "llamacpp"), hold a brain, and not be answering in the chat.
pub fn learn_brain(b: &Brain, cfg: &Value) -> Learn {
    let mut l = Learn { ready: false, why: String::new(), wake: false, busy: false, port: 0, model: String::new(), ctx: 0 };
    if cfg.get("engine") != Some(&json!("llamacpp")) {
        l.why = "These experiments need my own engine, Brain Engine. Get it in Settings, Engines, and I can show you.".into();
        return l;
    }
    let Some(desk) = b.agent.get() else {
        l.why = "No brain is loaded right now. Say anything to me in the chat, and come back.".into();
        l.wake = true;
        return l;
    };
    let link = desk.link();
    let Some((model, ctx)) = link.current() else {
        l.why = "No brain is loaded right now. Say anything to me in the chat, and come back.".into();
        l.wake = true;
        return l;
    };
    if desk.busy() {
        l.why = "I'm answering in the chat. Try again when I'm done.".into();
        l.busy = true;
        return l;
    }
    l.ready = true;
    l.port = link.port();
    l.model = model;
    l.ctx = ctx.filter(|c| *c > 0).unwrap_or_else(|| link.ctx());
    l
}

/// What GET /api/lab/learn, /guard and /lessons say about the brain (ready, why, wake, busy, brain, ctx).
pub fn learn_fields(b: &Brain, cfg: &Value) -> Value {
    let l = learn_brain(b, cfg);
    json!({
        "ready": l.ready, "why": l.why, "wake": l.wake, "busy": l.busy,
        "brain": if l.ready { crate::agent::live::brain_label(cfg, &l.model) } else { String::new() },
        "ctx": if l.ready { l.ctx } else { 0 },
    })
}

/// `String(typeof v === 'string' ? v : '').slice(0, max)`.
fn text(v: Option<&Value>, max: usize) -> String {
    v.and_then(Value::as_str).map(|s| js::slice(s, max)).unwrap_or_default()
}

/// lab-learn.js num: Number(v) when finite, kept between lo and hi; else the default.
fn num(v: Option<&Value>, lo: f64, hi: f64, d: f64) -> f64 {
    let n = js::number(v);
    if n.is_finite() {
        hi.min(lo.max(n))
    } else {
        d
    }
}

/// cleanLearn: what a card may ask for.
pub struct Asked {
    pub text: String,
    pub temperature: f64,
    pub min_p: f64,
    pub top_p: f64,
    pub seed: f64,
}

pub fn clean_learn(b: &Value) -> Asked {
    let seed = match js::int_of(get(b, "seed")) {
        Some(s) => s.abs() % 2147483647.0,
        None => -1.0,
    };
    Asked {
        text: text(get(b, "text"), MAX_TEXT),
        temperature: num(get(b, "temperature"), 0.0, 2.0, 0.8),
        min_p: num(get(b, "minP"), 0.0, 0.5, 0.0),
        top_p: num(get(b, "topP"), 0.5, 1.0, 1.0),
        seed,
    }
}

fn never() -> &'static AtomicBool {
    static NEVER: AtomicBool = AtomicBool::new(false);
    &NEVER
}

fn lost(f: Fail) -> String {
    match f {
        Fail::Stopped => "This operation was aborted".into(),
        Fail::Lost(m) | Fail::Server(m) => m,
    }
}

/// lab-learn.js post's error for an answer that isn't ok: the engine's own message, or its status.
fn engine_said(status: u16, text: &str) -> String {
    let why = serde_json::from_str::<Value>(text).ok().and_then(|j| j.pointer("/error/message").filter(|m| truthy(Some(m))).map(|m| js::string(Some(m)))).unwrap_or_default();
    if why.is_empty() {
        format!("My engine said {status}.")
    } else {
        why
    }
}

/// One small request to the engine, its answer read whole (lab-learn.js post), with a connect timeout and the
/// /health check while it is quiet.
fn post(port: u16, path: &str, body: &Value) -> Result<Value, String> {
    let mut lines: Vec<String> = vec![];
    let (status, text) = stream::events(port, path, &body.to_string(), &Wait::default(), never(), &mut |l| {
        lines.push(l.to_string());
        Ok(())
    })
    .map_err(lost)?;
    if status != 200 {
        return Err(engine_said(status, &text));
    }
    let mut v: Value = serde_json::from_str(&lines.join("\n")).map_err(|e| format!("Unexpected token in JSON: {e}"))?;
    js::normalize(&mut v);
    Ok(v)
}

/// One streamed /completion: the words written and every step's odds, as one answer would hold them.
fn complete(port: u16, mut body: Value) -> Result<(String, Vec<Value>), String> {
    body["stream"] = json!(true);
    let (mut content, mut probs) = (String::new(), vec![]);
    let (status, text) = stream::events(port, "/completion", &body.to_string(), &Wait::default(), never(), &mut |line| {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        if let Some(e) = ev.get("error") {
            return Err(Fail::Server(e.get("message").filter(|m| truthy(Some(m))).map(|m| js::string(Some(m))).unwrap_or_else(|| e.to_string())));
        }
        if let Some(c) = ev.get("content").and_then(Value::as_str) {
            content.push_str(c);
        }
        if let Some(p) = ev.get("completion_probabilities").and_then(Value::as_array) {
            probs.extend(p.iter().cloned());
        }
        Ok(())
    })
    .map_err(lost)?;
    if status != 200 {
        return Err(engine_said(status, &text));
    }
    let mut probs = Value::Array(probs);
    js::normalize(&mut probs);
    Ok((content, probs.as_array().cloned().unwrap_or_default()))
}

/// A token piece as llama-server gives it: a string, or a list of bytes when it is only part of a character.
fn piece_text(p: Option<&Value>) -> (String, bool) {
    match p {
        Some(Value::String(s)) => (s.clone(), false),
        Some(Value::Array(a)) => {
            // Buffer.from(array): each item as a number, kept to one byte.
            let bytes: Vec<u8> = a.iter().map(|x| {
                let n = js::number(Some(x));
                if n.is_finite() {
                    (n.trunc() as i64).rem_euclid(256) as u8
                } else {
                    0
                }
            }).collect();
            (String::from_utf8_lossy(&bytes).into_owned(), true)
        }
        _ => (String::new(), false),
    }
}

/// tokenize: the text in the brain's tokens, each with its number and piece of text.
fn tokenize(port: u16, input: &str) -> Result<Value, String> {
    let content = js::slice(input, MAX_TEXT);
    if js::trim(&content).is_empty() {
        return Ok(json!({ "tokens": [], "characters": 0 }));
    }
    let j = post(port, "/tokenize", &json!({ "content": content, "with_pieces": true }))?;
    let list = get(&j, "tokens").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([]));
    let mut tokens: Vec<(Option<Value>, String, bool, bool)> = vec![];
    for t in list.as_array().into_iter().flatten() {
        if t.is_number() {
            tokens.push((Some(t.clone()), String::new(), false, true));
        } else {
            let (text, partial) = piece_text(get(t, "piece"));
            tokens.push((get(t, "id").cloned(), text, partial, false));
        }
    }
    // An older engine gives numbers only: each piece is asked for.
    if tokens.iter().any(|t| t.3) {
        let mut again = vec![];
        for (id, _, _, _) in &tokens {
            let d = post(port, "/detokenize", &json!({ "tokens": [id.clone().unwrap_or(Value::Null)] }))?;
            again.push((id.clone(), js::string_or_empty(get(&d, "content")), false, false));
        }
        tokens = again;
    }
    let out: Vec<Value> = tokens
        .into_iter()
        .map(|(id, text, partial, _)| {
            let mut o = Map::new();
            if let Some(id) = id {
                o.insert("id".into(), id);
            }
            o.insert("text".into(), json!(text));
            o.insert("partial".into(), json!(partial));
            Value::Object(o)
        })
        .collect();
    Ok(json!({ "tokens": out, "characters": content.chars().count() }))
}

/// nextWords: one step with n_probs, the token picked and the top candidates with their odds (0 to 1). `after` asks
/// for the odds after the samplers reshaped them.
fn next_words(port: u16, input: &str, temperature: f64, min_p: f64, top_p: f64, after: bool, seed: f64) -> Result<Value, String> {
    let prompt = js::slice(input, MAX_TEXT);
    let (content, probs) = complete(port, json!({
        "prompt": prompt, "n_predict": 1, "n_probs": TOP_N, "temperature": js::num(temperature), "min_p": js::num(min_p), "top_p": js::num(top_p),
        "top_k": 0, "seed": js::num(seed), "cache_prompt": true, "post_sampling_probs": after, "samplers": SAMPLERS,
    }))?;
    let step = probs.first().filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let list = [get(&step, "top_probs"), get(&step, "top_logprobs"), get(&step, "probs")].into_iter().find(|v| truthy(*v)).flatten().cloned().unwrap_or(json!([]));
    let odds = |x: &Value| match (get(x, "prob"), get(x, "logprob")) {
        (Some(Value::Number(p)), _) => p.as_f64().unwrap_or(0.0),
        (_, Some(Value::Number(l))) => l.as_f64().unwrap_or(f64::NAN).exp(),
        _ => 0.0,
    };
    let mut top: Vec<(Value, f64)> = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            let token = match get(x, "token").filter(|v| !v.is_null()) {
                Some(t) => t.clone(),
                None => get(x, "tok_str").filter(|v| !v.is_null()).cloned().unwrap_or(json!("")),
            };
            (token, odds(x))
        })
        .filter(|(t, _)| *t != json!(""))
        .collect();
    // (a, b) => b.odds - a.odds, a stable sort.
    top.sort_by(|a, b| (b.1 - a.1).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
    top.truncate(TOP_N);
    let picked = [Some(json!(content)), get(&step, "token").cloned(), get(&step, "content").cloned()].into_iter().flatten().find(|v| truthy(Some(v))).unwrap_or(json!(""));
    Ok(json!({ "picked": picked, "top": top.into_iter().map(|(token, o)| json!({ "token": token, "odds": js::num(o) })).collect::<Vec<_>>() }))
}

/// tryTemperature: TRIES short continuations of the same start, one after another, each with its own seed, then the
/// reshaped odds for the first word at that setting.
fn try_temperature(port: u16, input: &str, q: &Asked) -> Result<Value, String> {
    try_temperature_n(port, input, q, TRIES)
}

/// tryTemperature with `count` tries (the Temperature lesson asks for two).
fn try_temperature_n(port: u16, input: &str, q: &Asked, count: u64) -> Result<Value, String> {
    let prompt = js::slice(input, MAX_TEXT);
    let mut tries = vec![];
    for i in 0..count {
        let t0 = js::now_ms();
        let (content, _) = complete(port, json!({
            "prompt": prompt, "n_predict": TRY_WORDS, "temperature": js::num(q.temperature), "min_p": js::num(q.min_p), "top_p": js::num(q.top_p),
            "top_k": 0, "seed": 1000 + i, "cache_prompt": true, "samplers": SAMPLERS,
        }))?;
        tries.push(json!({ "text": content, "seconds": js::num(js::round((js::now_ms() - t0) / 100.0) / 10.0) }));
    }
    let n = next_words(port, &prompt, q.temperature, q.min_p, q.top_p, true, -1.0)?;
    Ok(json!({ "tries": tries, "top": n["top"] }))
}

/// runLearn: a card's request on Bob's loaded brain. `kind` is tokens, next or try.
pub fn run_learn(b: &Brain, cfg: &Value, kind: &str, bd: &Value) -> Result<Value, String> {
    let l = learn_brain(b, cfg);
    if !l.ready {
        return Err(l.why);
    }
    let q = clean_learn(bd);
    match kind {
        "tokens" => tokenize(l.port, &q.text),
        "next" => next_words(l.port, &q.text, 1.0, 0.0, 1.0, false, q.seed),
        "try" => try_temperature(l.port, &q.text, &q),
        _ => Err("I don't know that experiment.".into()),
    }
}

/// POST /api/lab/learn/<kind>.
pub fn learn(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    let kind = c.path.strip_prefix("/api/lab/learn/").unwrap_or("");
    match run_learn(b, &cfg, kind, &body(c)) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

/// lab-routes.js guardChat: one sandbox turn on Bob's loaded brain with the person's own system line, at the
/// ordinary settings (not temperature 0), 600 words at most, thinking off.
pub fn guard_chat_turn(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    let g = learn_brain(b, cfg);
    if !g.ready {
        let why = if g.why.is_empty() { "No brain is ready.".to_string() } else { g.why };
        return Ok(json!({ "ok": false, "why": why }));
    }
    let (system, messages) = crate::lab_guard::clean_sandbox(get(bd, "system"), get(bd, "messages"));
    if messages.last().is_none_or(|m| m["role"] != "user") {
        return Ok(json!({ "ok": false, "why": "Type something to the brain first." }));
    }
    let mut all = vec![];
    if !system.is_empty() {
        all.push(json!({ "role": "system", "content": system }));
    }
    all.extend(messages.iter().cloned());
    let req = json!({ "messages": all, "max_tokens": 600, "chat_template_kwargs": { "enable_thinking": false }, "stream": true });
    let mut content = String::new();
    let (status, _) = stream::events(g.port, "/v1/chat/completions", &req.to_string(), &Wait::default(), never(), &mut |line| {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        if let Some(c) = ev.pointer("/choices/0/delta/content").and_then(Value::as_str) {
            content.push_str(c);
        }
        Ok(())
    })
    .map_err(lost)?;
    if status != 200 {
        return Ok(json!({ "ok": false, "why": format!("My engine said {status}.") }));
    }
    let text = js::trim(&jsre::replace(r"<think>[\s\S]*?<\/think>", "g", &content, "")).to_string();
    let turns = messages.iter().filter(|m| m["role"] == "user").count();
    Ok(json!({ "ok": true, "text": text, "turns": turns }))
}

/// POST /api/lab/guard/chat.
pub fn guard_chat(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    match guard_chat_turn(b, &cfg, &body(c)) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

// ---------------------------------------------------------------- Learn > Lessons (lab-lessons.js)

/// lab-lessons.js LONG_TEXT: characters the Context lesson may count.
const LONG_TEXT: usize = 40000;
/// lab-lessons.js SYSTEMS.
const SYSTEMS: [(&str, &str); 2] = [("A pirate", "You are a pirate. Answer in pirate speak."), ("Brief", "Answer in one short sentence.")];

fn weather_tool() -> Value {
    json!({ "type": "function", "function": { "name": "get_weather", "description": "The weather now in a city.", "parameters": { "type": "object", "properties": { "city": { "type": "string", "description": "The city name" } }, "required": ["city"] } } })
}

/// The course's lessons (rest-tables.json lab.lessons.lessons, generated from lab-lessons.js LESSONS).
fn lessons() -> &'static [Value] {
    crate::voice::tables()["lab"]["lessons"]["lessons"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn lesson(id: &str) -> Option<&'static Value> {
    lessons().iter().find(|l| l["id"] == json!(id))
}

/// `strip`: thinking taken out, trimmed.
fn strip(v: Option<&Value>) -> String {
    let t = if truthy(v) { js::string(v) } else { String::new() };
    js::trim(&jsre::replace(r"<think>[\s\S]*?<\/think>", "g", &t, "")).to_string()
}

/// `reply(j)`: the first choice's message, or {}.
fn message(j: &Value) -> Value {
    j.pointer("/choices/0/message").filter(|m| truthy(Some(m))).cloned().unwrap_or(json!({}))
}

/// factsOf: the brain file's numbers, for the Inside a brain lessons.
fn facts_of(file: &std::path::Path) -> Result<Value, String> {
    let g = crate::lab_gguf::read_gguf(file)?;
    let f = crate::lab_gguf::brain_facts(&g);
    let n = |k: &str| js::number(f.get(k));
    let (params, size) = (n("params"), n("size"));
    let bits = if params != 0.0 && !params.is_nan() { js::round(((size * 8.0) / params) * 10.0) / 10.0 } else { 0.0 };
    let or0 = |k: &str| if truthy(f.get(k)) { f[k].clone() } else { json!(0) };
    let layers = if truthy(f.get("engineLayers")) { f["engineLayers"].clone() } else { or0("layers") };
    Ok(json!({
        "name": if truthy(f.get("name")) { f["name"].clone() } else { json!("") }, "layers": layers, "paramsB": or0("paramsB"), "activeB": or0("activeB"),
        "experts": or0("experts"), "used": or0("used"), "type": if truthy(f.get("fileType")) { f["fileType"].clone() } else { json!("") },
        "fullSize": f.get("fullSize") == Some(&json!(true)), "sizeGB": js::num(js::round((size / 1e9) * 10.0) / 10.0), "bits": js::num(bits),
    }))
}

/// ggufTour: the header and the first tensors, never a weight, never the file's path.
fn gguf_tour(file: &std::path::Path) -> Result<Value, String> {
    let g = crate::lab_gguf::read_gguf(file)?;
    let arch = g.meta.get("general.architecture").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    let mut pick: Vec<String> = ["general.architecture", "general.name", "general.file_type", "general.alignment"].iter().map(|s| s.to_string()).collect();
    for k in ["block_count", "context_length", "expert_count", "expert_used_count"] {
        pick.push(format!("{arch}.{k}"));
    }
    let facts: Vec<Value> = pick.iter().filter(|k| g.meta.contains_key(k.as_str())).map(|k| json!([k, js::string(g.meta.get(k.as_str()))])).collect();
    let first: Vec<Value> = g.tensors.iter().take(8).map(|t| json!({ "name": t.name, "dims": t.dims, "type": t.kind, "offset": t.offset })).collect();
    Ok(json!({ "version": g.version, "keys": g.meta.len(), "tensors": g.tensors.len(), "dataStart": js::num(g.data_start), "facts": facts, "first": first }))
}

/// The brain file of the brain Bob has loaded (llamacpp.js resolve(current).gguf), when it is there.
fn loaded_file(b: &Brain, cfg: &Value, model: &str) -> Result<std::path::PathBuf, String> {
    let look = crate::place::Look::with_caps(cfg, &b.machine, crate::engine::Caps::default());
    look.gguf_of(model).filter(|f| js::exists(f)).ok_or_else(|| "I can't find the file for the brain I have loaded.".to_string())
}

/// runTry: one Try it on Bob's loaded brain. Read-only: it tokenises, asks for odds, writes a few words, or reads the
/// brain file's header.
pub fn run_try(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    let l = lesson(&js::string_or_empty(get(bd, "id"))).ok_or("I don't know that lesson.")?;
    let t = &l["try"];
    let kind = t["kind"].as_str().unwrap_or("");
    let text = text(get(bd, "text"), if kind == "context" { LONG_TEXT } else { MAX_TEXT });
    if kind == "page" {
        return Err("This lesson opens a Lab page instead.".into());
    }
    let g = learn_brain(b, cfg);
    if !g.ready {
        return Err(g.why);
    }
    let input = if !text.is_empty() { text.clone() } else { js::string_or_empty(t.get("text")) };
    let port = g.port;
    match kind {
        "tokens" => {
            let mut v = json!({ "kind": "tokens" });
            for (k, x) in tokenize(port, &input)?.as_object().cloned().unwrap_or_default() {
                v[k] = x;
            }
            Ok(v)
        }
        "next" => Ok(json!({ "kind": "next", "top": next_words(port, &input, 1.0, 0.0, 1.0, false, -1.0)?["top"] })),
        "temps" => {
            let at = |temperature: f64| Asked { text: String::new(), temperature, min_p: 0.0, top_p: 1.0, seed: -1.0 };
            let words = |v: &Value| v["tries"].as_array().into_iter().flatten().map(|x| x["text"].clone()).collect::<Vec<_>>();
            let cold = try_temperature_n(port, &input, &at(0.2), 2)?;
            let hot = try_temperature_n(port, &input, &at(1.5), 2)?;
            Ok(json!({ "kind": "temps", "cold": words(&cold), "hot": words(&hot) }))
        }
        "context" => {
            let n = if js::trim(&text).is_empty() { 0 } else { post(port, "/tokenize", &json!({ "content": text }))?.get("tokens").and_then(Value::as_array).map_or(0, Vec::len) };
            let ctx = g.ctx;
            let share = if ctx > 0 { js::round((n as f64 / ctx as f64) * 1000.0) / 10.0 } else { 0.0 };
            Ok(json!({ "kind": "context", "characters": js::len16(&text), "tokens": n, "ctx": ctx, "share": js::num(share) }))
        }
        "facts" | "gguf" => {
            let file = loaded_file(b, cfg, &g.model)?;
            let rest = if kind == "facts" { facts_of(&file)? } else { gguf_tour(&file)? };
            let mut v = json!({ "kind": kind });
            for (k, x) in rest.as_object().cloned().unwrap_or_default() {
                v[k] = x;
            }
            Ok(v)
        }
        "chat" => {
            let ask = |extra: Value| -> Result<Value, String> {
                let mut body = json!({ "max_tokens": 400, "temperature": 0.7 });
                for (k, x) in extra.as_object().cloned().unwrap_or_default() {
                    body[k] = x;
                }
                post(port, "/v1/chat/completions", &body)
            };
            let user = json!({ "role": "user", "content": input });
            let off = json!({ "enable_thinking": false });
            match t["mode"].as_str().unwrap_or("") {
                "system" => {
                    let mut out = vec![];
                    for (label, sys) in SYSTEMS {
                        let m = message(&ask(json!({ "messages": [{ "role": "system", "content": sys }, user], "chat_template_kwargs": off }))?);
                        out.push(json!({ "label": label, "text": strip(m.get("content")) }));
                    }
                    Ok(json!({ "kind": "chat", "mode": "system", "answers": out }))
                }
                "think" => {
                    let a = message(&ask(json!({ "messages": [user], "chat_template_kwargs": off }))?);
                    let on = message(&ask(json!({ "messages": [user], "max_tokens": 1500, "chat_template_kwargs": { "enable_thinking": true } }))?);
                    let raw = if truthy(on.get("content")) { js::string(on.get("content")) } else { String::new() };
                    let inline = regex::Regex::new(r"<think>([\s\S]*?)</think>").unwrap().captures(&raw).and_then(|c| c.get(1)).map(|m| m.as_str().to_string()).unwrap_or_default();
                    let thought = js::trim(&if truthy(on.get("reasoning_content")) { js::string(on.get("reasoning_content")) } else { inline }).to_string();
                    let thinks = !thought.is_empty();
                    Ok(json!({ "kind": "chat", "mode": "think", "answers": [
                        { "label": "Thinking off", "text": strip(a.get("content")) },
                        { "label": "Thinking on", "text": strip(Some(&json!(raw))), "thought": thought, "thinks": thinks },
                    ] }))
                }
                "tools" => {
                    let m = message(&ask(json!({ "messages": [user], "tools": [weather_tool()], "chat_template_kwargs": off }))?);
                    let calls: Vec<Value> = m
                        .get("tool_calls")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|c| {
                            let f = |k: &str| c.pointer(&format!("/function/{k}")).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
                            json!({ "name": f("name"), "args": f("arguments") })
                        })
                        .collect();
                    let right = calls.len() == 1 && calls[0]["name"] == "get_weather";
                    Ok(json!({ "kind": "chat", "mode": "tools", "calls": calls, "text": strip(m.get("content")), "right": right }))
                }
                _ => Err("I don't know that step.".into()),
            }
        }
        _ => Err("I don't know that step.".into()),
    }
}

/// markDone: a lesson marked done (now) or not, in <lab>/lessons-progress.json (spaced by two).
pub fn mark_done(cfg: &Value, id: &str, on: bool) -> Result<Value, String> {
    if lesson(id).is_none() {
        return Err("I don't know that lesson.".into());
    }
    let mut p = crate::lab::read_progress(cfg);
    if on {
        p["done"][id] = json!(js::iso_time(js::now_ms().floor()));
    } else if let Some(d) = p["done"].as_object_mut() {
        d.remove(id);
    }
    let dir = crate::lab::lab_dir(cfg);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("lessons-progress.json"), crate::saving::spaced(&p, 2)).map_err(|e| e.to_string())?;
    Ok(p)
}

/// POST /api/lab/lessons/{try,done,reset} (lab-lessons.js lessonsRoute): Lessons must be on (the Lab and "Lab:
/// Lessons"). Any device may use them: Try it is read-only, and the only thing written is which lessons are done.
pub fn lessons_post(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !(lab_on(&cfg) && cfg.get("labLessons") == Some(&json!(true))) {
        return Reply::err(403, "Lessons are off. Turn on \"Lab: Lessons\" in Settings, How Bob works, Brains.");
    }
    let x = body(c);
    let r = match c.path.as_str() {
        "/api/lab/lessons/try" => run_try(b, &cfg, &x),
        "/api/lab/lessons/done" => mark_done(&cfg, &js::string_or_empty(get(&x, "id")), get(&x, "done") != Some(&json!(false))),
        "/api/lab/lessons/reset" => {
            let _ = std::fs::remove_file(crate::lab::lab_dir(&cfg).join("lessons-progress.json"));
            Ok(json!({ "done": {} }))
        }
        _ => return Reply::err(404, "no"),
    };
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_asks_for_what_node_lets_it() {
        let q = clean_learn(&json!({ "text": 5, "temperature": "3", "minP": null, "topP": [], "seed": -7.0 }));
        assert_eq!((q.text.as_str(), q.temperature, q.min_p, q.top_p, q.seed), ("", 2.0, 0.0, 0.5, 7.0));
        let q = clean_learn(&json!({ "text": "x".repeat(2500), "temperature": "warm", "seed": 1.5 }));
        assert_eq!((q.text.len(), q.temperature, q.min_p, q.top_p, q.seed), (2000, 0.8, 0.0, 1.0, -1.0));
        let q = clean_learn(&json!({ "seed": 4294967296u64 }));
        assert_eq!(q.seed, 2.0);
        assert_eq!(piece_text(Some(&json!([0xe2, 0x82]))), ("\u{fffd}".to_string(), true));
        assert_eq!(piece_text(Some(&json!([104, 361]))), ("hi".to_string(), true));
        assert_eq!(piece_text(Some(&json!(5))), (String::new(), false));
        assert_eq!(engine_said(500, "{\"error\":{\"message\":\"too long\"}}"), "too long");
        assert_eq!(engine_said(404, "nope"), "My engine said 404.");
    }
}
