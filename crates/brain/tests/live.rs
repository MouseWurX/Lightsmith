// The live chat loop against Bob's recordings (agent::live, MAP.md step 3b).
//
//   cargo test --release -p lightsmith-brain --test live
//
// Each recording in tests/golden/prompts/ (made by tests/prompts/record.mjs from Bob's real Node brain) is played
// again through the Rust desk: a fresh temp home like the recorder's, POST /api/chat turn by turn, the OK cards
// answered and Stop pressed as the recording did, against a scripted model server (a Rust twin of
// tests/prompts/mock-model.mjs: the same replies in order, the same stream shape, the same delays). Three things must
// equal Node's:
//   - every request body the model server got, byte for byte (the temp folder written as <HOME>);
//   - every event on /api/events that carries the turn's id, in order;
//   - the chat file saved after each turn.
// Normalised on both sides, and only these: the turn's id (a random UUID), message and card ids (random; each is
// numbered by where it first appears, so an id must still match where it recurs, as the asked id does in the
// turn-changed event and the saved user message), the times messages were stamped with ("at") and files were saved
// (made items' "at"), how long each tool step took (steps[].ms), and new reminders' ids (random; numbered the same
// way, in the requests too).
// The events without a turn id are compared too, each kind on its own with repeats in a row taken as one: Node saves the
// queue on a timer during a job (a step at most once a second), so how many queue events go out, and where they fall
// among the status lines, depends on timing. The queue events (Tasks: the job waiting, working, handed to a copy, done
// or stopped; times as 0) and the status line up to the job's "idle" must match; what comes after that idle is the
// engine keeping Bob light (waking the chat brain again), and the "brain" events, are the engine's and aren't compared;
// a second brain joining beside the main one and leaving after the job is compared in place among the status lines.
// The one-line notes (busy-note: what a stop or wait word did) are compared as their own list.
// A turn may send a message or press a Tasks button while it runs (`during`, once an event of the turn comes, or once
// the status line says Bob is thinking on a loaded brain), be a message the app acts on itself (no job: its answer is
// compared), or `follow` the last job when it runs again (after "go on", Resume, or a delay that ran out).
// A turn may instead `post` a route outside a turn ("Sum up and carry on", "Tidy up now", a Set it up card's answer:
// `offer` puts the last card's id in the body, `follow` waits for the job it sets going), through a Brain on the same
// desk: its answer, its requests, its queue events and its own events ("tidy", "tidy-done", "hands",
// "settings-changed"), and the files it names (`look`) as they are afterwards, are compared (new ids, and times
// stamped from the computer's clock, normalised).
//
// A recording with web pages (`web`, the fake web fake-pc.mjs gave Node) gets the same pages through a fake Fetch, and
// every request the web tools sent there (method, address, headers) must equal Node's (webAsked).
//
// Nothing reads the real computer: the home is a temp folder, the clock is the recording's, the engine is the fake, and
// nothing reaches the internet.

#[path = "support/mask.rs"]
mod mask;

use lightsmith_brain::agent::live::{Desk, Link, Setup};
use lightsmith_brain::agent::stream::Wait;
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::{config, Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HERE: &str = env!("CARGO_MANIFEST_DIR");

/// Each of the user's messages goes to the engine with its turn note inside (request.rs `note_in_message`), where Node
/// sends only the newest one's, as its own system message before it. This puts it back that way, so the rest is
/// compared as it was recorded.
fn note_apart(body: &str) -> String {
    let Ok(mut b) = serde_json::from_str::<Value>(body) else { return body.to_string() };
    let Some(list) = b["messages"].as_array_mut() else { return body.to_string() };
    let Some(newest) = list.iter().rposition(|m| m["role"] == "user") else { return body.to_string() };
    let split = |t: &str| {
        let (note, text) = t.strip_prefix("[Note from the system]\n")?.split_once("\n[End of note. The user's message follows.]")?;
        Some((note.to_string(), text.strip_prefix("\n\n").unwrap_or(text).to_string()))
    };
    let mut last = None;
    for m in list.iter_mut().filter(|m| m["role"] == "user") {
        last = match &mut m["content"] {
            Value::String(t) => split(t).map(|(note, text)| {
                *t = text;
                note
            }),
            Value::Array(parts) => parts.first().and_then(|p| p["text"].as_str()).and_then(split).map(|(note, _)| {
                parts.remove(0);
                note
            }),
            _ => None,
        };
    }
    if let Some(note) = last {
        list.insert(newest, json!({ "role": "system", "content": note }));
    }
    b.to_string()
}

/// tests/prompts.rs `plain_prefix`: with the loop helpers off Node puts the turn time in the system prompt, before the
/// chat; Lightsmith keeps its steady system prompt and the turn note just before the latest message (a stable prefix
/// for the server's cache). Apart from that the request equals Node's.
fn plain_prefix(case: &Value, w: &Value, g: &Value) -> bool {
    let s = &case["settings"];
    if !(s.get("toolHelp") == Some(&Value::Bool(false)) || s.get("loopHelpOff") == Some(&Value::Bool(true))) {
        return false;
    }
    let (Some(wm), Some(gm)) = (w["messages"].as_array(), g["messages"].as_array()) else { return false };
    if wm.is_empty() || gm.is_empty() || !gm[0]["content"].as_str().is_some_and(|c| c.contains(lightsmith_brain::agent::words::NOW_IN_NOTE)) {
        return false;
    }
    let mut rest: Vec<Value> = gm[1..].to_vec();
    if let Some(at) = rest.iter().rposition(|m| m["role"] == "user") {
        if at > 0 && rest[at - 1]["role"] == "system" && rest[at - 1]["content"].as_str().is_some_and(|c| c.starts_with("Current date and time for")) {
            rest.remove(at - 1);
        }
    }
    let others = |v: &Value| {
        let mut o = v.as_object().cloned().unwrap_or_default();
        o.remove("messages");
        o
    };
    wm[1..] == rest[..] && others(w) == others(g)
}

/// tests/prompts.rs `deliberate`: a step that thinks more or less than Node's equals it in everything but the thinking
/// switch and the sampling preset that goes with it.
fn deliberate(case: &Value, turn: &Value, want: &str, got: &str) -> bool {
    const THINK_KEYS: &[&str] = &["chat_template_kwargs", "temperature", "top_p", "top_k", "min_p", "presence_penalty", "repeat_penalty"];
    let (Ok(w), Ok(g)) = (serde_json::from_str::<Value>(want), serde_json::from_str::<Value>(got)) else { return false };
    if plain_prefix(case, &w, &g) {
        return true;
    }
    // Effort (solo-effort.js EFFORT_THINK, Bob Dec 14 2026; the recordings are of 4ac3ae6, from before it): how much a
    // step above Low thinks goes by its table, which tests/prompts.rs `each_effort_level_thinks_by_its_table` checks.
    let effort = turn["effort"].as_str().unwrap_or("low") != "low";
    let off = json!({ "enable_thinking": false });
    // The housekeeping brain's questions (hk_brain.rs): Node leaves thinking to the brain.
    let note_taker = w.pointer("/messages/0/content") == Some(&json!(lightsmith_brain::hk_brain::NOTE_TAKER));
    // A helper copy's step, and a repository job's (a coding helper's): at Low they don't think, where Bob 4ac3ae6 left it
    // to the model.
    let helper = helper_step(&w) || case.pointer("/settings/selfWork/enabled") == Some(&Value::Bool(true));
    if !(effort || (note_taker || helper) && w.get("chat_template_kwargs") != Some(&off) && g.get("chat_template_kwargs") == Some(&off)) {
        return false;
    }
    let strip = |v: &Value| {
        let mut o = v.as_object().cloned().unwrap_or_default();
        for k in THINK_KEYS {
            o.remove(*k);
        }
        Value::Object(o)
    };
    strip(&w) == strip(&g)
}

/// Recordings this slice can't run yet, and why: the turn must end with an error naming what isn't ported.
const REFUSED: &[(&str, &str)] = &[];

/// Recordings where Lightsmith goes on past where Bob 4ac3ae6 stopped, on purpose (tests/prompts.rs NOT_BOB has the
/// reasons and checks their first requests; done_loop.rs, the prompts tests and every_call_in_a_reply_runs check what
/// Lightsmith does instead).
/// memory-locked: Bob answers a message while the chats are locked and nothing of it is kept; Lightsmith says it is
/// locked before anything runs (a_locked_chat_is_refused_and_a_sealed_one_survives_a_turn).
const NOT_BOB: &[&str] = &["solo-high-improve", "solo-max-rounds", "seven-calls", "moot-fix-round", "memory-locked"];

/// A helper copy's request: its job comes under "## The job" in its first message.
fn helper_step(w: &Value) -> bool {
    w.pointer("/messages/1/content").and_then(Value::as_str).is_some_and(|c| c.contains("## The job\n"))
}

/// Recordings where Lightsmith trims a full chat in chunks (chats::trim_chunked) where Bob cut one or two messages a
/// turn: a deliberate difference, so the start of the prompt (and the engine's cache) stays the same for several turns.
/// Here Rust's saved chat must end with Node's and hold no more than historyKeep plus a quarter; its requests must equal
/// Node's but for the older messages Rust still holds, right after the system prompt; the older file holds no more
/// than Node's.
/// Instant file search is on by default and Node has no such tool: check find_files sits right after list_folder in the
/// request's tool list, then cut it out of the raw body (bytes elsewhere untouched) so the rest compares with Node's.
fn without_find_files(body: &str) -> Result<String, String> {
    let body = &match serde_json::from_str::<Value>(body) {
        Ok(v) if body.contains("walk") => serde_json::to_string(&lightsmith_brain::agent::house::without_walk(&v)).unwrap(),
        _ => body.to_string(),
    };
    let key = r#",{"type":"function","function":{"name":"find_files""#;
    let Some(start) = body.find(key) else { return Ok(body.to_string()) };
    let before = &body[..start];
    let prev = before.rfind(r#"{"type":"function","function":{"name":""#).map(|at| &before[at..]).unwrap_or("");
    if body.contains(r#""name":"list_folder""#) && !prev.starts_with(r#"{"type":"function","function":{"name":"list_folder""#) {
        return Err("find_files is not right after list_folder".into());
    }
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (k, c) in body[start + 1..].char_indices() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(format!("{}{}", before, &body[start + 1 + k + 1..]));
                }
            }
            _ => {}
        }
    }
    Err("find_files tool is cut short".into())
}

const CHUNK_TRIM: &[&str] = &["history-trim"];

/// `got` is `want` with older messages of the chat still in, right after the system prompt (CHUNK_TRIM).
fn chunk_trimmed(want: &str, got: &str) -> bool {
    let (Ok(mut w), Ok(mut g)) = (serde_json::from_str::<Value>(want), serde_json::from_str::<Value>(got)) else { return false };
    let (Some(wm), Some(gm)) = (w["messages"].as_array().cloned(), g["messages"].as_array().cloned()) else { return false };
    if wm.is_empty() || gm.len() < wm.len() || gm[0] != wm[0] || gm[gm.len() - (wm.len() - 1)..] != wm[1..] {
        return false;
    }
    if gm.len() > wm.len() && gm[1]["role"] != "user" {
        return false;
    }
    w["messages"] = Value::Null;
    g["messages"] = Value::Null;
    w == g
}

fn read(p: &Path) -> Value {
    let text = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// "2026-03-14T09:26:00Z" in milliseconds since 1970.
fn parse_utc(s: &str) -> i64 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
    let (y, m, d, h, mi, sec) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000
}

// ---- the scripted model server (mock-model.mjs) ------------------------------------------------------------------

struct Mock {
    port: u16,
    log: Arc<Mutex<Vec<String>>>,
}

fn mock(replies: Vec<Value>, clock: Arc<AtomicI64>, step_ms: i64) -> Mock {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let next = Arc::new(AtomicUsize::new(0));
    let (log2, replies) = (log.clone(), Arc::new(replies));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (log, next, replies, clock) = (log2.clone(), next.clone(), replies.clone(), clock.clone());
            std::thread::spawn(move || serve(s, &log, &next, &replies, &clock, step_ms));
        }
    });
    Mock { port, log }
}

fn serve(mut s: TcpStream, log: &Mutex<Vec<String>>, next: &AtomicUsize, replies: &[Value], clock: &AtomicI64, step_ms: i64) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 65536];
    let (head, body) = loop {
        let Ok(n) = s.read(&mut buf) else { return };
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..at]).to_string();
            let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
            while raw.len() < at + 4 + len {
                let Ok(n) = s.read(&mut buf) else { return };
                if n == 0 {
                    return;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            break (head, String::from_utf8_lossy(&raw[at + 4..at + 4 + len]).to_string());
        }
    };
    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
    let json = |s: &mut TcpStream, o: Value| {
        let b = o.to_string();
        let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len());
    };
    if path == "/health" {
        return json(&mut s, json!({ "status": "ok" }));
    }
    if path != "/v1/chat/completions" {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        return;
    }
    log.lock().unwrap().push(body.clone());
    let j: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if j["stream"] == false {
        return json(&mut s, json!({ "choices": [{ "message": { "role": "assistant", "content": "ok" }, "finish_reason": "stop" }] }));
    }
    let r = replies.get(next.fetch_add(1, Ordering::SeqCst)).cloned().unwrap_or(json!({ "content": "All done." }));
    if step_ms != 0 {
        clock.fetch_add(step_ms, Ordering::SeqCst);
    }
    if let Some(ms) = r.get("delayMs").and_then(Value::as_u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n");
    let send = |s: &mut TcpStream, o: Value| {
        let line = format!("data: {o}\n\n");
        let _ = write!(s, "{:x}\r\n{line}\r\n", line.len());
        let _ = s.flush();
    };
    match r.get("tool_calls").and_then(Value::as_array) {
        Some(calls) => {
            for (index, c) in calls.iter().enumerate() {
                let id = c.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or(format!("mock_{index}"));
                let args = serde_json::to_string(c.get("arguments").unwrap_or(&json!({}))).unwrap();
                send(&mut s, json!({ "choices": [{ "delta": { "tool_calls": [{ "index": index, "id": id, "type": "function", "function": { "name": c["name"], "arguments": args } }] } }] }));
            }
        }
        None => {
            // String(r.content).split(/(?<= )/): each word with the space after it.
            let text = r.get("content").and_then(Value::as_str).unwrap_or("");
            let mut from = 0;
            for (i, ch) in text.char_indices() {
                if ch == ' ' {
                    send(&mut s, json!({ "choices": [{ "delta": { "content": &text[from..i + 1] } }] }));
                    from = i + 1;
                }
            }
            if from < text.len() || text.is_empty() {
                send(&mut s, json!({ "choices": [{ "delta": { "content": &text[from..] } }] }));
            }
        }
    }
    let finish = if r.get("tool_calls").is_some() { "tool_calls" } else { "stop" };
    send(&mut s, json!({ "choices": [{ "delta": {}, "finish_reason": finish }], "timings": { "prompt_n": 10, "cache_n": 0, "predicted_n": 5, "predicted_per_second": 50, "prompt_per_second": 500 } }));
    let line = "data: [DONE]\n\n";
    let _ = write!(s, "{:x}\r\n{line}\r\n0\r\n\r\n", line.len());
}

/// The engine as the recordings had it: nothing loaded at the start, each load said with the engine port's own
/// estimate (engine::Engine::estimate_load) for the stand-in brain file. A brain counts as loaded as llamacpp.js
/// isLoaded counts it: the same brain, with the memory asked for when one is.
/// The recording's web pages (fake-pc.mjs's fake web): each address answers its page (a list answers in turn, the
/// last one again after that), anything else a 404. Every request is logged as [method, address, headers sorted].
struct FakeWeb {
    pages: Value,
    used: Mutex<std::collections::HashMap<String, usize>>,
    asked: Mutex<Vec<Value>>,
}

impl lightsmith_brain::outside::Fetch for FakeWeb {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], _cut: &Arc<lightsmith_brain::outside::Cut>) -> Result<lightsmith_brain::outside::Opened, String> {
        let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
        h.sort();
        self.asked.lock().unwrap().push(json!([method, url, h.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()]));
        let mut page = self.pages.get(url).cloned();
        if let Some(Value::Array(list)) = &page {
            let mut used = self.used.lock().unwrap();
            let i = used.entry(url.to_string()).or_insert(0);
            page = list.get((*i).min(list.len().saturating_sub(1))).cloned();
            *i += 1;
        }
        let page = page.unwrap_or_else(|| json!({ "status": 404, "headers": { "content-type": "text/plain" }, "body": "no such fake page" }));
        if let Some(t) = page.get("throw") {
            return Err(t.as_str().unwrap_or("").to_string());
        }
        let headers = page["headers"].as_object().map(|o| o.iter().map(|(k, v)| (k.to_lowercase(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
        let body = page["body"].as_str().unwrap_or("").as_bytes().to_vec();
        Ok(lightsmith_brain::outside::Opened { status: page.get("status").and_then(Value::as_u64).unwrap_or(200) as u16, headers, body: Box::new(std::io::Cursor::new(body)) })
    }
    /// A POST (a cloud helper's request) is answered and logged the same way; its body isn't compared.
    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], _body: &[u8], cut: &Arc<lightsmith_brain::outside::Cut>) -> Result<lightsmith_brain::outside::Opened, String> {
        self.open(method, url, headers, cut)
    }
}

/// The stand-in painter and sound programs of record.mjs (fake-sd.mjs, fake-sfx.mjs), played here: the same output
/// lines and the same small files, written where they were asked for. Nothing is started.
struct FakeMaker;

impl lightsmith_brain::outside::Outside for FakeMaker {
    fn run(&self, _file: &str, _args: &[String], _timeout: Duration) -> Option<String> {
        None
    }
    fn get(&self, url: &str, _headers: &[(String, String)]) -> Result<lightsmith_brain::outside::WebReply, String> {
        Err(format!("no web here: {url}"))
    }
    fn stream(&self, exe: &str, args: &[String], run: &lightsmith_brain::runner::StreamRun, on_text: &mut dyn FnMut(&str)) -> Result<lightsmith_brain::runner::Streamed, String> {
        let script = args.first().map(String::as_str).unwrap_or("");
        if script.ends_with("fake-sd.mjs") {
            let out = args.iter().position(|a| a == "-o").and_then(|i| args.get(i + 1)).expect("-o");
            let video = args.iter().any(|a| a == "vid_gen");
            let png = "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360000000000500010d0a2db40000000049454e44ae426082";
            let webm = "1a45dfa39f4286810142f7810142f2810442f381084282847765626d";
            let hex = if video { webm } else { png };
            let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
            on_text("  |====| 1/8 - 0.10s/it\n");
            on_text(&(2..=8).map(|i| format!("  |====| {i}/8 - 0.10s/it\n")).collect::<String>());
            std::fs::write(out, bytes).unwrap();
            return Ok(lightsmith_brain::runner::Streamed { code: Some(0), tail: String::new() });
        }
        if script.ends_with("fake-sfx.mjs") {
            let job: Value = serde_json::from_slice(run.input).unwrap();
            let out = job["out"].as_str().unwrap();
            let mut wav = b"RIFF".to_vec();
            wav.extend_from_slice(&36u32.to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            for v in [1u16, 1] {
                wav.extend_from_slice(&v.to_le_bytes());
            }
            wav.extend_from_slice(&16000u32.to_le_bytes());
            wav.extend_from_slice(&32000u32.to_le_bytes());
            for v in [2u16, 16] {
                wav.extend_from_slice(&v.to_le_bytes());
            }
            wav.extend_from_slice(b"data\0\0\0\0");
            for i in 1..=4 {
                on_text(&format!("PROGRESS {i}/4\n"));
            }
            std::fs::write(out, wav).unwrap();
            on_text(&format!("DONE {out}\n"));
            return Ok(lightsmith_brain::runner::Streamed { code: Some(0), tail: String::new() });
        }
        Err(format!("spawn {exe} ENOENT"))
    }
}

/// record.mjs's stand-in ACE-Step API, the same answers: /release_task starts task "song-1", /query_result says it is
/// done with one file, and that file is a WAV's first 16 bytes. Gives its address; it serves until the test ends.
fn fake_ace() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            // The head, then as much body as it says.
            let (head, mut body) = loop {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break (String::new(), Vec::new());
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                }
            };
            let len = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
            while body.len() < len {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..n]);
            }
            let first = head.lines().next().unwrap_or("").to_string();
            let (kind, answer): (&str, Vec<u8>) = if first.starts_with("POST /release_task ") {
                ("application/json", json!({ "data": { "task_id": "song-1", "status": "queued" }, "code": 200, "error": null }).to_string().into_bytes())
            } else if first.starts_with("POST /query_result ") {
                ("application/json", json!({ "data": [{ "task_id": "song-1", "status": 1, "result": json!([{ "file": "/v1/audio?path=song-1.wav" }]).to_string() }], "code": 200, "error": null }).to_string().into_bytes())
            } else if first.starts_with("GET /v1/audio") {
                ("audio/wav", b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec())
            } else {
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                continue;
            };
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", answer.len()).as_bytes());
            let _ = s.write_all(&answer);
        }
    });
    url
}

/// LibreOffice as the recording saw it (fake-pc.mjs's office log, `officeRan`): each job must be the one Bob sent, in
/// order; the files it made are written back from the recording and its answer is replayed. Nothing is started.
struct FakeOffice {
    ran: Vec<Value>,
    next: Mutex<usize>,
}

impl lightsmith_brain::agent::office_hand::OfficeRun for FakeOffice {
    fn uno(&self, _o: &lightsmith_brain::agent::office_hand::Office, _profile: &Path, job: &Value, _stop: &std::sync::atomic::AtomicBool, _timeout: Duration) -> Result<lightsmith_brain::agent::office_hand::Done, lightsmith_brain::agent::office_hand::Cut> {
        let mut n = self.next.lock().unwrap();
        let Some(rec) = self.ran.get(*n) else { panic!("an office job the recording hasn't: {job}") };
        *n += 1;
        // The recording was made on Linux, where its home folder's path joins with "/"; on Windows Lightsmith joins
        // with "\\" as Node does there. Paths are compared with one kind of slash.
        fn slashes(v: &Value) -> Value {
            match v {
                Value::String(s) => Value::String(s.replace('\\', "/")),
                Value::Array(a) => Value::Array(a.iter().map(slashes).collect()),
                Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), slashes(v))).collect()),
                other => other.clone(),
            }
        }
        assert_eq!(slashes(job), slashes(&rec["job"]), "office job {} differs from Node's", *n);
        for m in rec["made"].as_array().into_iter().flatten() {
            let p = PathBuf::from(m["path"].as_str().unwrap_or(""));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, lightsmith_brain::crypto::base64_decode(m["base64"].as_str().unwrap_or(""))).unwrap();
        }
        // The helper's JSON answer holds the recording's paths with the test home put in; on Windows that home has
        // backslashes, which aren't JSON escapes, so they go in as "/" (a path Windows takes as well).
        let out: String = {
            let raw: Vec<char> = rec["out"].as_str().unwrap_or("").chars().collect();
            let mut o = String::new();
            let mut i = 0;
            while i < raw.len() {
                if raw[i] == '\\' {
                    match raw.get(i + 1) {
                        Some(c) if "\"\\/bfnrtu".contains(*c) => {
                            o.push(raw[i]);
                            o.push(*c);
                            i += 2;
                            continue;
                        }
                        _ => o.push('/'),
                    }
                } else {
                    o.push(raw[i]);
                }
                i += 1;
            }
            o
        };
        Ok(lightsmith_brain::agent::office_hand::Done { code: Some(0), stdout: out, stderr: String::new() })
    }

    fn program(&self, exe: &str, _args: &[String], _env: &[(String, String)], _stop: &std::sync::atomic::AtomicBool, _timeout: Duration) -> Result<lightsmith_brain::agent::office_hand::Done, lightsmith_brain::agent::office_hand::Cut> {
        panic!("{exe}: the recording ran no other helper")
    }
}

struct FakeLink {
    port: u16,
    secs: u64,
    loaded: Mutex<Option<(String, Option<u64>)>>,
    /// How many times a brain was loaded (each one a swap or a first load).
    loads: AtomicUsize,
    /// The brain was let go (a session switch): it loads again from the computer's file cache, which Node's measured
    /// load time puts at about a second.
    unloaded: std::sync::atomic::AtomicBool,
    /// The brains loaded so far.
    seen: Mutex<Vec<String>>,
    /// The second server's brain (Reviewer beside main brain), on the processor.
    beside: Mutex<Option<(String, Option<u64>)>>,
}

fn same_brain(l: &Option<(String, Option<u64>)>, model: &str, ctx: Option<u64>) -> bool {
    l.as_ref().is_some_and(|(m, c)| m == model && (ctx.is_none() || *c == ctx))
}

impl Link for FakeLink {
    fn loaded(&self, model: &str, ctx: Option<u64>) -> bool {
        same_brain(&self.loaded.lock().unwrap(), model, ctx)
    }
    fn current(&self) -> Option<(String, Option<u64>)> {
        self.loaded.lock().unwrap().clone()
    }
    fn ensure(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        let mut l = self.loaded.lock().unwrap();
        if same_brain(&l, model, ctx) {
            return Ok(());
        }
        // A brain loaded before comes back at the time its last load took (the mock loads in well under a second), and
        // the same brain at another chat memory is a load, not a swap (llamacpp.js loadPlan drops nothing).
        let again = self.seen.lock().unwrap().iter().any(|m| m == model);
        loading(if again || self.unloaded.load(Ordering::SeqCst) { 1 } else { self.secs }, l.as_ref().map(|(m, _)| m.clone()).filter(|m| m != model));
        self.seen.lock().unwrap().push(model.to_string());
        self.loads.fetch_add(1, Ordering::SeqCst);
        *l = Some((model.to_string(), ctx));
        Ok(())
    }
    fn unload_all(&self) {
        *self.loaded.lock().unwrap() = None;
        *self.beside.lock().unwrap() = None;
        self.unloaded.store(true, Ordering::SeqCst);
    }
    fn beside_on(&self) -> bool {
        true
    }
    fn beside_current(&self) -> Option<String> {
        self.beside.lock().unwrap().as_ref().map(|(m, _)| m.clone())
    }
    fn ensure_beside(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        let mut b = self.beside.lock().unwrap();
        if same_brain(&b, model, ctx) {
            return Ok(());
        }
        loading(self.secs, self.loaded.lock().unwrap().as_ref().map(|(m, _)| m.clone()));
        self.loads.fetch_add(1, Ordering::SeqCst);
        *b = Some((model.to_string(), ctx));
        Ok(())
    }
    fn drop_beside(&self) -> Option<String> {
        self.beside.lock().unwrap().take().map(|(m, _)| m)
    }
    fn estimate(&self, model: &str) -> Option<u64> {
        Some(if self.seen.lock().unwrap().iter().any(|m| m == model) { 1 } else { self.secs })
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn ctx(&self) -> u64 {
        self.loaded.lock().unwrap().as_ref().and_then(|(_, c)| *c).unwrap_or(32768)
    }
    fn wait(&self) -> Wait {
        // Asks /health after half a second of quiet, so the slow case (2.5 s before its first word) shows the loop
        // keeps waiting on a server that is busy but healthy.
        Wait { connect: Duration::from_secs(2), quiet: Duration::from_millis(500), poll: Duration::from_millis(20) }
    }
}

// ---- normalising ---------------------------------------------------------------------------------------------------

struct Ids(Vec<String>);

impl Ids {
    fn of(&mut self, v: &Value) -> Value {
        let s = v.as_str().unwrap_or("").to_string();
        let n = self.0.iter().position(|x| *x == s).unwrap_or_else(|| {
            self.0.push(s);
            self.0.len() - 1
        });
        json!(format!("<id {n}>"))
    }
}

/// Cases where Lightsmith's own wording of a tool's result (agent/house.rs) changes the step's size ("chars"): the
/// words themselves are compared in the requests, so the size is left out here.
const RESULT_WORDED: &[&str] = &["remember-forget-off", "quick-notes-auto", "maker-hand", "code-tools", "small-tools", "ask-user"];

thread_local! {
    static SIZE_FREE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn norm_steps(list: &mut Value) {
    for st in list.as_array_mut().into_iter().flatten() {
        st["ms"] = json!(0);
        // Learn how-tos is on by default here (agent/howtos.rs): bob_help's settings line and use_tools' list of groups
        // say so, so their results' sizes differ from Bob's by those words (the text itself is compared in the requests).
        let howtos_said = matches!(st["tool"].as_str(), Some("bob_help" | "use_tools"));
        if (howtos_said || SIZE_FREE.with(|f| f.get())) && st.get("chars").is_some() {
            st["chars"] = json!(0);
        }
    }
}

/// Lightsmith's own reply speed (agent/speed.rs) has no Node part: its event and the `speed` saved with an answer
/// are left out of the comparison with Node's recordings (its numbers are tested in speed.rs).
fn norm_events(evs: &[Value], ids: &mut Ids) -> Vec<Value> {
    // A hat's answer is the turn's answer (ask_specialist ends the turn), so its step's size is the answer's size, as
    // Lightsmith words it (house.rs reworded the recorded answer, not the size Bob counted).
    let fin = evs.iter().rev().find(|e| e["type"] == "final").and_then(|e| e["text"].as_str()).map(|t| t.encode_utf16().count());
    let evs: Vec<Value> = evs.iter().map(|e| {
        let mut e = e.clone();
        if let (true, Some(n)) = (e["type"] == "steps", fin) {
            for st in e["list"].as_array_mut().into_iter().flatten() {
                if st["tool"] == "ask_specialist" && st["chars"].is_number() {
                    st["chars"] = json!(n);
                }
            }
        }
        e
    }).collect();
    evs.iter()
        .filter(|e| e["type"] != "reply-speed")
        .map(|e| {
            let mut e = e.clone();
            e["turnId"] = json!("<turn>");
            // runId: a command's run (hands.js runApproved), random like the card ids.
            for k in ["id", "askId", "runId"] {
                if let Some(v) = e.get(k).cloned() {
                    e[k] = ids.of(&v);
                }
            }
            if e["type"] == "steps" {
                norm_steps(&mut e["list"]);
            }
            // The job clock (job-helps.js timeCheck): its times are the job's start by the clock, so only the minutes given
            // are compared.
            if e["type"] == "job-clock" {
                if let (Some(a), Some(b)) = (e["startedAt"].as_i64(), e["endsAt"].as_i64()) {
                    e["startedAt"] = json!(0);
                    e["endsAt"] = json!(b - a);
                }
            }
            for it in e.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
                if it.get("at").is_some() {
                    it["at"] = json!(0);
                }
                // A job receipt's undo ids are random (job-helps.js receiptAfter).
                if it.get("undo").is_some() {
                    it["undo"] = json!("<undo>");
                }
            }
            e
        })
        .collect()
}

/// A file a `post` turn names, as compared: a JSON file as its value (and whether it was written spread out), with the
/// times stamped from the computer's clock as 0, the housekeeping rounds' ids and new topics' ids numbered; any other
/// file as its text.
fn norm_file(name: &str, text: Option<&str>, ids: &mut Ids) -> Value {
    let Some(t) = text else { return Value::Null };
    let Ok(mut v) = serde_json::from_str::<Value>(t) else { return json!(t) };
    fn walk(v: &mut Value, runs: bool, ids: &mut Ids) {
        match v {
            Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    let stamped = ["updated", "created", "lastScan", "lastAsk", "lastRun", "startedAt", "doneAt", "removed", "lastUsed"].contains(&k.as_str()) || (runs && k == "at");
                    if stamped && x.as_f64().is_some_and(|n| n != 0.0) {
                        *x = json!(1);
                    } else if k == "id" && x.as_str().is_some_and(|s| s.starts_with("hk-") || (s.len() == 8 && s.chars().all(|c| c.is_ascii_hexdigit()))) {
                        *x = ids.of(x);
                    } else {
                        walk(x, runs, ids);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, runs, ids)),
            _ => {}
        }
    }
    walk(&mut v, name.ends_with("housekeeping-runs.json"), ids);
    json!({ "spread": t.starts_with("{\n") || t.starts_with("[\n"), "value": v })
}

fn norm_saved(saved: &Value, ids: &mut Ids) -> Value {
    let mut s = saved.clone();
    for m in s.as_array_mut().into_iter().flatten() {
        if let Some(o) = m.as_object_mut() {
            o.remove("speed");
            // Lightsmith's own: the turn note a message was sent with stays with it.
            o.remove("turnNote");
            o.remove("noteShows");
        }
        // Edit his own messages: when a message was changed is the computer's clock too.
        for k in ["at", "edited"] {
            if m.get(k).is_some() {
                m[k] = json!(0);
            }
        }
        // Try again and Edit keep the versions before, each with its own clock.
        for v in m.get_mut("versions").and_then(Value::as_array_mut).into_iter().flatten() {
            v["at"] = json!(0);
        }
        if let Some(v) = m.get("id").cloned() {
            m["id"] = ids.of(&v);
        }
        let n = m["content"].as_str().map(|t| t.encode_utf16().count());
        if let Some(st) = m.get_mut("steps") {
            norm_steps(st);
            // The hat's step's size is its answer's (see norm_events).
            for x in st.as_array_mut().into_iter().flatten() {
                if let (true, Some(n)) = (x["tool"] == "ask_specialist", n) {
                    x["chars"] = json!(n);
                }
            }
        }
        for it in m.get_mut("receipt").and_then(Value::as_array_mut).into_iter().flatten() {
            if it.get("undo").is_some() {
                it["undo"] = json!("<undo>");
            }
        }
    }
    s
}

/// The temp folder as <HOME>, as it is and as a link writes it (/api/file?path=...).
fn scrub_text(t: &str, root: &str) -> String {
    mask::json(t, root)
}

fn scrub(v: &Value, root: &str) -> Value {
    serde_json::from_str(&scrub_text(&serde_json::to_string(v).unwrap(), root)).unwrap()
}

/// New reminders' ids, file jobs' undo ids (hands-files.js applyFiles), new topics' ids as the housekeeping brain is shown them ("<id>: <project> > <name>" in its
/// list of topics) and a chart's file name ending (diagram.js saveDiagram's random 6 hex digits), random in Node and
/// here, numbered by where each first appears on its side.
fn rands(t: &str, seen: &mut Vec<String>) -> String {
    let re = regex::Regex::new(r#"Reminder ([a-z0-9]{6}) set for|\\n([0-9a-f]{8}): |-([0-9a-f]{6})\.mmd|Undo id: ([0-9a-f]{8}) |"job":\{"id":"([0-9a-f]{8})"|-([0-9a-f]{8})\.(?:png|webm|wav)\b"#).unwrap();
    for c in re.captures_iter(t) {
        let id = c.get(1).or(c.get(2)).or(c.get(3)).or(c.get(4)).or(c.get(5)).or(c.get(6)).map(|m| m.as_str().to_string()).unwrap_or_default();
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    let mut out = t.to_string();
    for (n, id) in seen.iter().enumerate() {
        out = out.replace(id.as_str(), &format!("<reminder {n}>"));
    }
    out
}

fn rands_v(v: &Value, seen: &mut Vec<String>) -> Value {
    serde_json::from_str(&rands(&serde_json::to_string(v).unwrap(), seen)).unwrap()
}

/// The events without a turn id, as compared: queue events (times as 0, ids numbered), the status line up to the
/// job's idle, and the one-line notes (busy-note: what a stop or wait word did), each with repeats in a row taken as
/// one.
fn norm_others(evs: &[Value], ids: &mut Ids) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut queue: Vec<Value> = Vec::new();
    let mut status: Vec<Value> = Vec::new();
    let mut notes: Vec<Value> = Vec::new();
    let mut idle = false;
    let mut woke = false;
    for e in evs {
        if e["type"] == "busy-note" {
            notes.push(e.clone());
            continue;
        }
        if e["type"] == "queue" {
            let mut e = e.clone();
            for j in e["jobs"].as_array_mut().into_iter().flatten() {
                j["id"] = ids.of(&j["id"]);
                for k in ["at", "startedAt", "doneAt", "pausedAt"] {
                    if j.get(k).is_some() {
                        j[k] = json!(0);
                    }
                }
                for st in j["steps"].as_array_mut().into_iter().flatten() {
                    for k in ["at", "doneAt"] {
                        if st.get(k).is_some() {
                            st[k] = json!(0);
                        }
                    }
                }
            }
            if queue.last() != Some(&e) {
                queue.push(e);
            }
        } else if e["type"] == "second-brain" {
            // The reviewer joining beside the main brain and leaving after the job (Reviewer beside main brain).
            status.push(e.clone());
        } else if e["type"] == "status" && !idle {
            if status.last() != Some(e) {
                status.push(e.clone());
            }
            idle = e["state"] == "idle";
        } else if e["type"] == "status" && e["state"] == "waking" && !woke {
            // After the job: the chat brain woken at its size (settle), or not.
            status.push(e.clone());
            woke = true;
        }
    }
    (queue, status, notes)
}

/// An ask or job id as the turn it came from ("turn N"), so random ids compare.
fn turn_of(id: &str, turns: &[(String, String)], job: bool) -> Value {
    match turns.iter().position(|t| if job { t.1 == id } else { t.0 == id }) {
        Some(n) => json!(format!("turn {n}")),
        None => json!(id),
    }
}

fn turn_of_asks(asks: &Value, turns: &[(String, String)]) -> Value {
    let mut l: Vec<Value> = asks.as_array().into_iter().flatten().map(|a| turn_of(a.as_str().unwrap_or(""), turns, false)).collect();
    l.sort_by_key(|v| v.to_string());
    Value::Array(l)
}

/// The Undo records as the recorder keeps them (record.mjs readChanges).
fn read_changes(data_dir: &Path) -> Value {
    let mut out = Vec::new();
    let mut names: Vec<PathBuf> = std::fs::read_dir(data_dir.join("turn-changes")).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
    names.sort();
    for p in names {
        let r: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let files: Vec<Value> = r["files"].as_array().into_iter().flatten().map(|f| {
            let mut v = json!({ "file": f["file"], "existed": f["existed"], "tool": f["tool"], "blob": f.get("blob").is_some() });
            if f["tooBig"] == true {
                v["tooBig"] = json!(true);
            }
            v["after"] = f.get("after").cloned().unwrap_or(json!("unset"));
            v
        }).collect();
        out.push(json!({ "sessionId": r["sessionId"], "askId": r["askId"], "jobId": r["jobId"], "files": files }));
    }
    Value::Array(out)
}

/// The Undo records as compared: ids as the turn they came from, sorted by it. queue.json, made.json and reminders.json
/// are kept by both, but what they hold isn't Node's byte for byte (the job's record, the times things were made, new
/// reminders' random ids), so only whether their later state was noted is compared; every other file's hash must match.
fn norm_changes(list: &Value, turns: &[(String, String)]) -> Value {
    let mut out: Vec<Value> = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            // clan.json is Bob's roll of pun names for his copies, which Lightsmith doesn't keep (prompt.rs Hat::label).
            // Bob's ledger saves the queue a second after a look-only step (saveQueueSoon); that timer runs inside the
            // step's own async context, so a step slower than a second shows the queue as the look's change. Nothing
            // was changed by the look, and Lightsmith saves the queue at once only for steps that change things.
            let files: Vec<Value> = r["files"].as_array().into_iter().flatten().filter(|f| !f["file"].as_str().unwrap_or("").ends_with("/clan.json")).filter(|f| !(f["file"].as_str().unwrap_or("").ends_with("/queue.json") && lightsmith_brain::agent::handoff::read_only(f["tool"].as_str().unwrap_or("")))).map(|f| {
                let mut f = f.clone();
                // A routine's run is saved under the clock and a random id, and the routines' state holds times:
                // named and kept as "set".
                if let Some(at) = f["file"].as_str().and_then(|n| n.find("/routines/runs/")).filter(|_| f["after"].is_string()) {
                    let dir = f["file"].as_str().unwrap()[..at].to_string();
                    let rest = &f["file"].as_str().unwrap()[at..];
                    let id = rest.trim_start_matches("/routines/runs/").split('/').next().unwrap_or("").to_string();
                    f["file"] = json!(format!("{dir}/routines/runs/{id}/<run>.json"));
                    f["after"] = json!("set");
                }
                if f["file"].as_str().is_some_and(|n| n.ends_with("/routines/state.json")) && f["after"].is_string() {
                    f["after"] = json!("set");
                }
                // The reply forget_topic leaves in a chat gets a random id.
                if f["tool"] == "forget_topic" && f["file"].as_str().is_some_and(|n| n.contains("/sessions/")) && f["after"].is_string() {
                    f["after"] = json!("set");
                }
                let name = f["file"].as_str().unwrap_or("");
                // hands-runs.json holds a random run id and the clock, tool-packs.json the clock (lastUsed), mcp-servers.json the time an app's tools were
                // read (Date.now, not the frozen clock): kept as "set" like the queue.
                if ["queue.json", "made.json", "reminders.json", "hands-runs.json", "mcp-servers.json", "tool-packs.json"].iter().any(|x| name.ends_with(x)) && f["after"].is_string() && f["after"] != "unset" {
                    f["after"] = json!("set");
                }
                f
            }).collect();
            json!({ "sessionId": r["sessionId"], "ask": turn_of(r["askId"].as_str().unwrap_or(""), turns, false), "job": turn_of(r["jobId"].as_str().unwrap_or(""), turns, true), "files": files })
        })
        .filter(|r| r["files"].as_array().is_some_and(|f| !f.is_empty()))
        .collect();
    out.sort_by_key(|v| v["ask"].to_string());
    Value::Array(out)
}

/// Where two lists of values first differ.
fn first_diff(what: &str, want: &[Value], got: &[Value]) -> String {
    for i in 0..want.len().max(got.len()) {
        if want.get(i) != got.get(i) {
            return format!("{what} {i}:\n  want {}\n  got  {}", want.get(i).map(|v| v.to_string()).unwrap_or("-".into()), got.get(i).map(|v| v.to_string()).unwrap_or("-".into()));
        }
    }
    String::new()
}

/// /tmp where there is one (resolved, so /private/tmp on a Mac), else the system temp folder.
fn short_temp() -> PathBuf {
    if cfg!(unix) {
        if let Ok(t) = std::fs::canonicalize("/tmp") {
            if t.is_dir() {
                return t;
            }
        }
    }
    // Windows: the drive's own top folder (C:\), when it can be written, is as short as /tmp.
    let t = std::env::temp_dir();
    if cfg!(windows) {
        if let Some(top) = t.ancestors().last().map(Path::to_path_buf) {
            let probe = top.join(format!("ls-probe-{}", std::process::id()));
            if std::fs::create_dir_all(&probe).is_ok() {
                let _ = std::fs::remove_dir(&probe);
                return top;
            }
        }
    }
    real(&t)
}

/// A folder with its links resolved, as the brains see it. Windows keeps the plain form (canonicalize adds \\?\\).
fn real(p: &Path) -> PathBuf {
    if cfg!(windows) {
        p.to_path_buf()
    } else {
        std::fs::canonicalize(p).unwrap()
    }
}

/// (case, Bob's recorded words, Lightsmith's): Bob's bugs that Lightsmith fixes. self-work.js selfWorkParts and
/// self-work-plan.js leave the {{USER}} marker unfilled in a repository job's texts; Lightsmith names the user.
/// The Tasks panel keeps a job's first 140 characters, so the named user moves where that cut falls.
const LIGHTSMITH_FIXES: &[(&str, &str, &str)] = &[
    ("repo-work", "{{USER}}", "Sam"),
    ("repo-work", r#"a separate git ","state""#, r#"a separate git copy ","state""#),
    // Repository jobs have no task or step caps (the do-not-port rules, 21 Dec 2026; repo_work.rs).
    ("repo-work", " At most 12 tasks; one is fine for a small job.", " One task is fine for a small job."),
    ("repo-work", " You have about 40 steps for it.", ""),
    // call_api says which app is asking.
    ("call-api", r#"["user-agent","Bob"]"#, r#"["user-agent","Lightsmith"]"#),
];

/// (case, Bob's recorded words, the newer Bob's): tools.js missHint (Dec 6, in Bob PR 489's tree) says where a missed
/// find text's first line is instead of only "read the file again".
const NEWER_BOB: &[(&str, &str, &str)] = &[(
    "edit-file",
    "The find text isn't in the file. Read the file again and copy the text exactly.",
    "The find text isn't in the file. Its first line isn't in the file either: read the file again (use find to jump to it) and copy the text exactly.",
), (
    // The same, as the on-track note cuts it.
    "edit-file",
    "The find text isn't in the file. Read the file again and copy t\u{2026}",
    "The find text isn't in the file. Its first line isn't in the fi\u{2026}",
)];

/// Standard base64 back to bytes (a seeded picture).
fn from_base64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bits: Vec<u8> = s.bytes().filter_map(val).collect();
    let mut out = Vec::new();
    for c in bits.chunks(4) {
        let n = c.iter().enumerate().fold(0u32, |a, (i, v)| a | (*v as u32) << (18 - 6 * i));
        out.push((n >> 16) as u8);
        if c.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if c.len() > 3 {
            out.push(n as u8);
        }
    }
    out
}

// ---- one recording -------------------------------------------------------------------------------------------------

/// A job that runs again by itself under the same id right after it ends (Bob's session switch, auto-session.js) is
/// one turn here: record.mjs splits it at the first "done" with a bare `follow` turn after it, at a point that depends
/// on how fast the model loads. The bare follow turn is folded into the turn before it (its events, queue events,
/// requests, saved chat and answer), and that turn waits for each of its "done" events.
fn merge_reruns(mut case: Value) -> Value {
    let turns = case["turns"].as_array().cloned().unwrap_or_default();
    let bare = |t: &Value| t["follow"] == true && t.get("text").is_none() && t.get("queue").is_none() && t.get("post").is_none();
    let mut out: Vec<Value> = Vec::new();
    let mut map: Vec<usize> = Vec::new();
    for t in turns {
        if bare(&t) && !out.is_empty() {
            let last = out.last_mut().unwrap();
            for k in ["events", "others"] {
                let mut a = last[k].as_array().cloned().unwrap_or_default();
                a.extend(t[k].as_array().cloned().unwrap_or_default());
                last[k] = Value::Array(a);
            }
            for k in ["saved", "older", "changes", "final"] {
                if let Some(v) = t.get(k) {
                    last[k] = v.clone();
                }
            }
            map.push(out.len() - 1);
        } else {
            map.push(out.len());
            out.push(t);
        }
    }
    if let Some(reqs) = case["requests"].as_array_mut() {
        for r in reqs {
            if let Some(i) = r["turn"].as_u64().and_then(|i| map.get(i as usize)) {
                r["turn"] = json!(i);
            }
        }
    }
    case["turns"] = Value::Array(out);
    case
}

/// A step's size ("chars") counts its tool result, so where Lightsmith words a result differently (agent/house.rs)
/// the size moves by the same amount: each step is matched to its tool's result in the turn's saved chat, in order.
fn steps_as_lightsmith(case: &Value) -> Value {
    let len16 = |s: &str| s.encode_utf16().count() as i64;
    let mut case = case.clone();
    for turn in case["turns"].as_array_mut().into_iter().flatten() {
        let results: Vec<(String, i64)> = turn["saved"].as_array().into_iter().flatten().filter(|m| m["role"] == "tool").map(|m| {
            let t = m["content"].as_str().unwrap_or("");
            (m["tool_name"].as_str().unwrap_or("").to_string(), len16(&lightsmith_brain::agent::house::as_lightsmith(t)) - len16(t))
        }).collect();
        let shift = |list: &mut Value| {
            let mut at = 0;
            for st in list.as_array_mut().into_iter().flatten() {
                let Some(k) = results[at..].iter().position(|(n, _)| st["tool"] == n.as_str()) else { continue };
                if let Some(c) = st["chars"].as_i64() {
                    st["chars"] = json!(c + results[at + k].1);
                }
                at += k + 1;
            }
        };
        for e in turn["events"].as_array_mut().into_iter().flatten().filter(|e| e["type"] == "steps") {
            shift(&mut e["list"]);
        }
        for m in turn["saved"].as_array_mut().into_iter().flatten() {
            if m.get("steps").is_some() {
                shift(&mut m["steps"]);
            }
        }
    }
    case
}

fn run_case(file: &Path, default_clock: &str) -> Result<(usize, usize, usize, usize), String> {
    // Lightsmith's wording (agent/house.rs) in place of Bob's, everywhere in the recording; every other byte must match.
    let case = lightsmith_brain::agent::house::value_as_lightsmith(&steps_as_lightsmith(&read(file)));
    let name = case["case"].as_str().unwrap_or("?").to_string();
    SIZE_FREE.with(|f| f.set(RESULT_WORDED.contains(&name.as_str())));
    // Bob's own fixes newer than the recordings (in Bob PR 489's tree), which Lightsmith has: the recorded words as the
    // newer Bob says them.
    // Bob's bugs Lightsmith doesn't keep: the recorded words as Lightsmith says them.
    let case = match LIGHTSMITH_FIXES.iter().filter(|(c, _, _)| *c == name).fold(None::<String>, |acc, (_, from, to)| Some(acc.unwrap_or_else(|| serde_json::to_string(&case).unwrap()).replace(from, to))) {
        Some(t) => serde_json::from_str(&t).unwrap(),
        None => case,
    };
    let case = match NEWER_BOB.iter().filter(|(c, _, _)| *c == name).fold(None::<String>, |acc, (_, from, to)| Some(acc.unwrap_or_else(|| serde_json::to_string(&case).unwrap()).replace(from, to))) {
        Some(t) => serde_json::from_str(&t).unwrap(),
        None => case,
    };
    let case = merge_reruns(case);
    // A home as long as the one Bob ran in (homeLen), when there's room: a step's size ("chars") counts a result's
    // text, and an error names the home folder.
    // The temp folder must be short enough: on a Mac it is /private/var/folders/..., far longer than Bob's home was,
    // so /tmp (as /private/tmp) is used where it exists, with a short name that is still unique in this run.
    let tmp = short_temp();
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut stem = format!("ls-live-{}-{n}-{name}", std::process::id());
    if let Some(len) = case.get("homeLen").and_then(Value::as_u64).map(|n| n as usize) {
        // The joined path's length: a top folder like C:\ already ends with its separator.
        let t = tmp.display().to_string();
        let room = len.saturating_sub(t.len() + usize::from(!t.ends_with(std::path::MAIN_SEPARATOR)));
        let short = format!("{:x}-{n:x}", std::process::id());
        if room >= short.len() {
            stem = format!("{short}{}", "x".repeat(room - short.len()));
        } else {
            eprintln!("{name}: the temp folder is too long to match Bob's home ({len} characters); step sizes may differ");
        }
    }
    let base = tmp.join(stem);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let root = real(&base);
    let result = run_in(&case, &name, &root, default_clock);
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Bob's defaults for the More tools Lightsmith has on (self_help.rs ON_HERE), where a case doesn't say: off, and Text
/// in images on for the two brains Bob turned it on for. The recordings were made with them.
fn bob_more_tools(cfg: &mut Value) {
    let sees = matches!(cfg.pointer("/models/bob").and_then(Value::as_str), Some("qwen3.8-27b" | "qwen3.8:27b"));
    if !cfg["moreTools"].is_object() {
        cfg["moreTools"] = json!({});
    }
    for k in ["passwords", "spellCheck", "meetingNotes", "pictureText"] {
        if cfg["moreTools"].get(k).is_none() {
            cfg["moreTools"][k] = json!(k == "pictureText" && sees);
        }
    }
}

fn run_in(case: &Value, name: &str, root: &Path, default_clock: &str) -> Result<(usize, usize, usize, usize), String> {
    let root_s = root.display().to_string();
    // The home, as record.mjs makes it: config.example.json with the case's settings, a stand-in brain file in an
    // Ollama-style models folder, and the case's files.
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    // Settings may name <HOME>, <NODE> and <FAKE> (record.mjs): here Node and the stand-in programs are empty files
    // under the temp folder, and FakeMaker plays what they did.
    std::fs::create_dir_all(root.join("fake")).unwrap();
    for f in ["node", "fake/fake-sd.mjs", "fake/fake-sfx.mjs"] {
        std::fs::write(root.join(f), "").unwrap();
    }
    let esc = |p: PathBuf| serde_json::to_string(&p.display().to_string()).unwrap().trim_matches('"').to_string();
    let mut settings = serde_json::to_string(case.get("settings").unwrap_or(&json!({}))).unwrap();
    if settings.contains("<ACE>") {
        settings = settings.replace("<ACE>", &fake_ace());
    }
    let settings = settings.replace("<HOME>", &esc(root.to_path_buf())).replace("<NODE>", &esc(root.join("node"))).replace("<FAKE>", &esc(root.join("fake")));
    let settings: Value = serde_json::from_str(&settings).unwrap();
    for (k, v) in settings.as_object().into_iter().flatten() {
        cfg[k.as_str()] = v.clone();
    }
    bob_more_tools(&mut cfg);
    // New in Lightsmith: it reads a page after an answer and then offers `lookup`, neither in Bob's recordings.
    // `what_a_turn_looked_up_is_found_in_lightwell_next_time` runs with it on.
    cfg["rememberLookups"] = json!(false);
    let models = root.join("models");
    for (i, m) in cfg["models"].as_object().cloned().unwrap_or_default().values().filter_map(Value::as_str).filter(|s| !s.is_empty()).enumerate() {
        let (n, tag) = m.split_once(':').unwrap_or((m, "latest"));
        let hex = format!("{:03x}abc", i + 1);
        let dir = models.join("manifests/registry.ollama.ai/library").join(n);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(models.join("blobs")).unwrap();
        std::fs::write(models.join("blobs").join(format!("sha256-{hex}")), "GGUF").unwrap();
        let mut layers = vec![json!({ "mediaType": "application/vnd.ollama.image.model", "digest": format!("sha256:{hex}") })];
        // A brain that sees pictures has its picture reader beside it (Ollama's projector layer).
        if case["vision"].as_array().is_some_and(|v| v.iter().any(|x| x == m)) {
            std::fs::write(models.join("blobs").join(format!("sha256-{hex}ee")), "GGUF").unwrap();
            layers.push(json!({ "mediaType": "application/vnd.ollama.image.projector", "digest": format!("sha256:{hex}ee") }));
        }
        std::fs::write(dir.join(tag), json!({ "layers": layers }).to_string()).unwrap();
    }
    cfg["llamacpp"]["ollamaModelsDir"] = json!(models.display().to_string());
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    for (rel, body) in case.get("files").and_then(Value::as_object).into_iter().flatten() {
        let f = home_dir.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        // A JSON file gets the folder escaped, as a Windows folder's \ would otherwise break it.
        let root_s = root.display().to_string();
        // { hex } or { base64 } alone is a file of bytes (a document, a database, a picture), as record.mjs writes it.
        let one = |k: &str| body.as_object().filter(|o| o.len() == 1).and_then(|o| o.get(k)).and_then(Value::as_str);
        let bytes: Vec<u8> = match (one("hex"), one("base64"), body.as_str()) {
            (Some(h), _, _) => (0..h.len() / 2).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap()).collect(),
            (None, Some(b), _) => lightsmith_brain::crypto::base64_decode(b),
            (None, None, Some(t)) => t.replace("<HOME>", &root_s).into_bytes(),
            (None, None, None) => serde_json::to_string_pretty(body).unwrap().replace("<HOME>", serde_json::to_string(&root_s).unwrap().trim_matches('"')).into_bytes(),
        };
        std::fs::write(&f, bytes).unwrap();
        // Dated at the recording's clock, as record.mjs dates them (list_folder shows each file's day).
        // fileTimes: a day of its own for one file (list_folder sorted by newest).
        let when = case.pointer(&format!("/fileTimes/{}", rel.replace('~', "~0").replace('/', "~1"))).or_else(|| case.get("filesAt")).or_else(|| case.get("clock"));
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis(parse_utc(when.and_then(Value::as_str).unwrap_or(default_clock)) as u64);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(at).unwrap();
    }
    // Pictures seeded from base64 (pictures on the reference shelf).
    for (rel, b64) in case.get("pictures").and_then(Value::as_object).into_iter().flatten() {
        let f = home_dir.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, from_base64(b64.as_str().unwrap_or(""))).unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis(parse_utc(case.get("filesAt").or_else(|| case.get("clock")).and_then(Value::as_str).unwrap_or(default_clock)) as u64);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(at).unwrap();
    }
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let mut machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    // A case that names the hardware (the model shop's card): no graphics card, and the disk the recorder gave Bob.
    if let Some(free) = case.pointer("/hardware/freeGB") {
        assert_eq!(free, &json!(500), "{name}: the fake disk is 500 GB here (Machine::disk_free is a plain function)");
        machine.disk_free = |_| Some(500_000_000_000);
    }
    // A case where Bob runs a program (the Run Hand) finds it the way Node did: on the computer's own PATH, with the
    // system keys Windows needs to start one. Nothing else of the real environment goes in.
    let run_on = |v: Option<&Value>| v == Some(&json!(true));
    // A connected-app case starts its app (a Node script) the same way. The Maker and Tool packs Hands need nothing
    // from the computer: their tools run in the app's own JavaScript engine (agent/sandbox.rs).
    let hand_on = |h: &str| run_on(case.pointer(&format!("/settings/hands/{h}/on"))) || run_on(case.get("files").and_then(|f| f.get("inn/bob/settings.json")).and_then(|s| s.pointer(&format!("/hands/{h}/on"))));
    if ["run", "mcp"].iter().any(|h| hand_on(h)) {
        for k in ["PATH", "Path", "SYSTEMROOT", "SystemRoot", "PATHEXT"] {
            if let Ok(v) = std::env::var(k) {
                machine.env.insert(k.to_string(), v);
            }
        }
    }
    // Stand-in service keys (never real ones) for a case with a cloud helper: in the environment, as Bob got them.
    let keys: std::collections::BTreeMap<String, String> = case.get("keys").and_then(Value::as_object).into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect();
    machine.env.extend(keys.clone());
    // An Office Hand case finds "LibreOffice" at a stand-in file; its jobs are replayed (FakeOffice).
    if case.get("officeRan").is_some() {
        let soffice = root.join("soffice");
        std::fs::write(&soffice, "").unwrap();
        machine.env.insert("BOB_SOFFICE".into(), soffice.display().to_string());
    }
    let loaded = config::load(&home, &machine);
    // A case that sets up the painter or the sound workshop gets what capabilities.js finds for those; every other
    // case keeps the plain defaults it was recorded against.
    let mut can = Can::default();
    if settings.get("painter").is_some() || settings.get("audio").is_some() {
        let c = lightsmith_brain::setup::capabilities(&loaded, &machine);
        let b = |k: &str| c[k] == json!(true);
        (can.pictures, can.video, can.edits, can.music, can.sfx) = (b("pictures"), b("video"), b("edits"), b("music"), b("sfx"));
    }
    let secs = lightsmith_brain::engine::Engines::default().main.estimate_load(&loaded, cfg["models"]["bob"].as_str().unwrap_or(""));

    let clock = Arc::new(AtomicI64::new(parse_utc(case.get("clock").and_then(Value::as_str).unwrap_or(default_clock))));
    // <HOME> in a scripted reply is the temp folder, as record.mjs writes it.
    let replies: Vec<Value> = serde_json::from_str(&serde_json::to_string(&case["replies"]).unwrap().replace("<HOME>", serde_json::to_string(&root_s).unwrap().trim_matches('"'))).unwrap_or_default();
    let m = mock(replies, clock.clone(), case.get("clockStepMs").and_then(Value::as_i64).unwrap_or(0));
    let link = Arc::new(FakeLink { port: m.port, secs, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || {
            let cfg = config::load(&h2, &m2);
            // The workshop is usable when it is switched on (setup.rs capabilities), as on the recording's computer.
            let can = Can { workshop: cfg.pointer("/workshop/enabled") == Some(&Value::Bool(true)), ..can.clone() };
            Ok(Env { cfg, home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can, max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })
        }),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    let web = Arc::new(FakeWeb { pages: case.get("web").cloned().unwrap_or(json!({})), used: Mutex::new(Default::default()), asked: Mutex::new(Vec::new()) });
    if case.get("web").is_some() {
        desk.set_web(web.clone(), Arc::new(Mutex::new(lightsmith_brain::agent::web::State::default())));
    }
    // A test box (made-up key) seals the spending sheet, as Node's in-memory test box does.
    let test_box = Arc::new(lightsmith_brain::secret_box::LockedBox::with_key([7u8; 32], "test"));
    desk.set_box(Arc::new(move || test_box.clone()));
    if !keys.is_empty() {
        desk.set_web_keys(Arc::new(move |k: &str| keys.get(k).cloned().unwrap_or_default()));
    }
    if settings.get("painter").is_some() || settings.get("audio").is_some() {
        desk.set_outside(Arc::new(FakeMaker));
    }
    if let Some(ran) = case.get("officeRan") {
        let ran: Value = serde_json::from_str(&serde_json::to_string(ran).unwrap().replace("<HOME>", serde_json::to_string(&root_s).unwrap().trim_matches('"'))).unwrap();
        desk.set_office(Arc::new(FakeOffice { ran: ran.as_array().cloned().unwrap_or_default(), next: Mutex::new(0) }));
    }
    // The routes a `post` turn sends, on a Brain whose desk is this one.
    let brain = Brain::with_machine(home.clone(), machine.clone());
    let _ = brain.agent.set(desk.clone());
    // The Routines Hand's runner on the recording's clock (its tool steps date the notice board by it).
    let mut runner = lightsmith_brain::routine_run::Runner::new(&brain, lightsmith_brain::routine_run::real_deps());
    let c3 = clock.clone();
    runner.clock = Arc::new(move || c3.load(Ordering::SeqCst) as f64);
    let _ = brain.routines.set(Arc::new(runner));
    desk.set_door(Arc::new(lightsmith_brain::agent::brain_door::Own(brain.twin())));
    desk.set_routines(Arc::new(lightsmith_brain::agent::routines_hand::BrainRoutines(brain.twin())));
    lightsmith_brain::hk_brain::attach(&brain);
    let session = case.get("session").and_then(Value::as_str).unwrap_or("main").to_string();
    let requests = case["requests"].as_array().cloned().unwrap_or_default();
    let (mut n_req, mut n_ev, mut n_saved, mut n_others) = (0, 0, 0, 0);
    let refused = REFUSED.iter().find(|(c, _)| *c == name).map(|(_, why)| *why);
    let (mut want_rands, mut got_rands) = (Vec::new(), Vec::new());
    // Each turn's ask id and job id on both sides, so the Undo records can be compared by turn.
    let mut want_turns: Vec<(String, String)> = Vec::new();
    let mut got_turns: Vec<(String, String)> = Vec::new();
    let mut last_id = String::new();
    // The last Set it up card's id on this side (a `post` turn with `offer` answers it).
    let mut last_offer = String::new();
    // What a POST answered, as the recorder keeps it: the chat route's JSON, or { status, body } for a Tasks button.
    let act = |a: &Value, job: &str| -> Value {
        if let Some(t) = a.get("chat").and_then(Value::as_str) {
            return desk.chat(&json!({ "sessionId": session, "text": t, "effort": "low" })).body;
        }
        let r = desk.queue_button(a["queue"].as_str().unwrap_or(""), &json!({ "id": job }));
        json!({ "status": r.status, "body": r.body })
    };
    for (i, turn) in case["turns"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        let before = m.log.lock().unwrap().len();
        // follow: the last job running again (resumed by words, a Tasks button or its own timer), under its own id.
        let mut reply: Option<Value> = None;
        // startup: a job queue.json held from before, which the desk picks up by itself 1.5 s after it starts.
        let (mut early_got, mut early_others) = (Vec::new(), Vec::new());
        let id = if let Some(path) = turn.get("post").and_then(Value::as_str) {
            let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
            let route = lightsmith_brain::find(&on, "POST", path).ok_or_else(|| format!("{name} turn {i}: no route {path}"))?;
            let mut body = turn.get("body").cloned().unwrap_or(json!({}));
            if turn["offer"] == true {
                body["id"] = json!(last_offer);
            }
            let r = (route.handle)(&brain, &Call::post(path, body));
            reply = Some(json!({ "status": r.status, "body": r.body }));
            // waitFor: the event that says the work behind the answer is over.
            if let Some(w) = turn.get("waitFor").and_then(Value::as_str) {
                let until = Instant::now() + Duration::from_secs(60);
                loop {
                    let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else {
                        if Instant::now() > until {
                            return Err(format!("{name} turn {i}: no \"{w}\" after {path}"));
                        }
                        continue;
                    };
                    let done = ev["type"] == w;
                    if ev.get("turnId").is_none() {
                        early_others.push(ev);
                    }
                    if done {
                        break;
                    }
                }
            }
            // follow: the job the answer set going again, under its own id.
            if turn["follow"] == true {
                last_id.clone()
            } else {
                String::new()
            }
        } else if turn["startup"] == true {
            let until = Instant::now() + Duration::from_secs(30);
            loop {
                let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else {
                    if Instant::now() > until {
                        return Err(format!("{name} turn {i}: no job picked up from queue.json"));
                    }
                    continue;
                };
                if ev.get("turnId").is_none() {
                    early_others.push(ev);
                } else if ev["type"] == "start" {
                    let t = ev["turnId"].as_str().unwrap_or("").to_string();
                    early_got.push(ev);
                    break t;
                }
            }
        } else if turn["follow"] == true {
            if turn.get("text").is_some_and(Value::is_string) {
                reply = Some(act(&json!({ "chat": turn["text"] }), ""));
            } else if turn.get("queue").is_some() {
                reply = Some(act(&json!({ "queue": turn["queue"] }), &last_id));
            }
            last_id.clone()
        } else {
            let mut body = json!({ "sessionId": session, "text": turn["text"], "effort": turn["effort"] });
            if let Some(refs) = turn.get("refs") {
                body["refs"] = refs.clone();
            }
            if let Some(again) = turn.get("redo") {
                body["redo"] = again.clone();
            }
            let r = desk.chat(&body);
            match r.body["turnId"].as_str() {
                Some(t) => t.to_string(),
                None if r.status == 200 => {
                    reply = Some(r.body.clone());
                    String::new()
                }
                None => return Err(format!("{name} turn {i}: {:?}", r)),
            }
        };
        if let Some(r) = &reply {
            // A path in the answer (the Add it card's folder) reads with the home folder as <HOME>.
            let mut r = scrub(r, &root_s);
            let mut want = turn.get("reply").cloned().unwrap_or(Value::Null);
            // Try again answers with the message's own id, random on each side.
            if turn["post"] == "/api/chat/redo" {
                for x in [&mut r, &mut want] {
                    assert!(x["body"]["id"].as_str().is_some_and(|s| s.len() == 8), "{x}");
                    x["body"]["id"] = json!("<id>");
                }
            }
            if r != want {
                return Err(format!("{name} turn {i}: answered\n  want {want}\n  got  {r}"));
            }
        }
        let mut during: Vec<(Value, bool)> = turn.get("during").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().map(|d| (d, false)).collect();
        let mut during_replies: Vec<Value> = Vec::new();
        let mut got = early_got;
        let mut others = early_others;
        let (mut stopped, deadline) = (false, Instant::now() + Duration::from_secs(60));
        if id.is_empty() {
            // A message the app acted on itself: no job ran. What it said comes in a moment.
            let until = Instant::now() + Duration::from_millis(turn.get("settleMs").and_then(Value::as_u64).unwrap_or(600));
            while Instant::now() < until {
                if let Ok(ev) = rx.recv_timeout(Duration::from_millis(20)) {
                    if ev.get("turnId").is_none() {
                        others.push(ev);
                    }
                }
            }
        }
        while !id.is_empty() {
            // during: a message or a Tasks button once an event of the turn comes ("brain-ready": the status line says
            // Bob is thinking on a loaded brain, so the request is about to go out).
            for (d, sent) in during.iter_mut() {
                let on = d["on"].as_str().unwrap_or("");
                let seen = if on == "brain-ready" { others.iter().any(|e| e["type"] == "status" && e["state"] == "thinking" && !e["model"].is_null()) } else { got.iter().any(|e: &Value| e["type"] == on) };
                if !*sent && seen {
                    *sent = true;
                    if let Some(ms) = d.get("delayMs").and_then(Value::as_u64) {
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                    during_replies.push(act(d, &id));
                }
            }
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else {
                if Instant::now() > deadline {
                    return Err(format!("{name} turn {i}: no done"));
                }
                continue;
            };
            if ev.get("turnId").is_none() {
                others.push(ev);
                continue;
            }
            if ev["turnId"] != id.as_str() {
                continue;
            }
            if ev["type"] == "offer-setup" {
                last_offer = ev["id"].as_str().unwrap_or("").to_string();
            }
            got.push(ev.clone());
            if turn.get("stopOn").and_then(Value::as_str) == Some(ev["type"].as_str().unwrap_or("")) && !stopped {
                stopped = true;
                if let Some(ms) = turn.get("stopDelayMs").and_then(Value::as_u64) {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                desk.stop();
            }
            if ev["type"] == "approval" && !stopped {
                // true or false, or "all" (Allow all, for the rest of the job) or "today".
                if let Some(a) = turn.get("approve").filter(|a| a.is_boolean() || a.is_string()) {
                    let mut body = json!({ "id": ev["id"], "allow": a });
                    if let Some(n) = turn.get("note").and_then(Value::as_str) {
                        body["note"] = json!(n);
                    }
                    if let Some(items) = turn.get("items").filter(|v| v.is_array()) {
                        body["items"] = items.clone();
                    }
                    desk.approve(&body);
                }
            }
            // A job that runs again by itself (merge_reruns) ends at its last "done".
            let dones = turn["events"].as_array().map_or(1, |a| a.iter().filter(|e| e["type"] == "done").count().max(1));
            if ev["type"] == "done" && got.iter().filter(|e| e["type"] == "done").count() >= dones {
                break;
            }
        }
        if !id.is_empty() {
            last_id = id.clone();
        }
        let asked = |evs: &[Value]| evs.iter().find(|e| e["type"] == "asked").and_then(|e| e["id"].as_str()).unwrap_or("").to_string();
        want_turns.push((asked(turn["events"].as_array().map(Vec::as_slice).unwrap_or(&[])), turn["events"].get(0).and_then(|e| e["turnId"].as_str()).unwrap_or("").to_string()));
        got_turns.push((asked(&got), id.clone()));
        let want_during = turn.get("duringReplies").and_then(Value::as_array).cloned().unwrap_or_default();
        if during_replies != want_during {
            return Err(format!("{name} turn {i}: what the messages sent during the turn answered\n  want {want_during:?}\n  got  {during_replies:?}"));
        }
        // The job's end on the Tasks list comes just after "done".
        let finished = |e: &Value| e["type"] == "queue" && e["jobs"].as_array().is_some_and(|l| l.iter().any(|j| j["id"] == id.as_str() && !["waiting", "working"].contains(&j["state"].as_str().unwrap_or(""))));
        let until = Instant::now() + Duration::from_secs(if id.is_empty() { 0 } else { 5 });
        while !others.iter().any(finished) && Instant::now() < until {
            if let Ok(ev) = rx.recv_timeout(Duration::from_millis(20)) {
                if ev.get("turnId").is_none() {
                    others.push(ev);
                }
            }
        }
        // Then the settling after the job (the chat brain woken, the brain events), as Node's recorder waits for it.
        // The worker settles once the job is off the Tasks list and ends with a `brain` event; a slow machine can
        // take longer than the quiet gap below to get there, so wait for that event first (Windows CI did).
        if !id.is_empty() {
            let at = others.iter().position(finished).unwrap_or(others.len());
            let until = Instant::now() + Duration::from_secs(2);
            while !others[at..].iter().any(|e| e["type"] == "brain") && Instant::now() < until {
                if let Ok(ev) = rx.recv_timeout(Duration::from_millis(20)) {
                    if ev.get("turnId").is_none() {
                        others.push(ev);
                    }
                }
            }
            while let Ok(ev) = rx.recv_timeout(Duration::from_millis(150)) {
                if ev.get("turnId").is_none() {
                    others.push(ev);
                }
            }
        }
        if let Some(why) = refused {
            let err = got.iter().find(|e| e["type"] == "error").and_then(|e| e["text"].as_str()).unwrap_or("");
            if !err.contains(why) {
                return Err(format!("{name} turn {i}: should be refused naming \"{why}\", got {err:?}"));
            }
            return Ok((n_req, n_ev, n_saved, n_others));
        }
        // The events a `post` turn's route sends itself, and the files it names.
        let hk_events = |evs: &Value| -> Vec<Value> { evs.as_array().into_iter().flatten().filter(|e| ["tidy", "tidy-done", "hands", "settings-changed"].contains(&e["type"].as_str().unwrap_or(""))).cloned().collect() };
        let (want_hk, got_hk) = (hk_events(&turn["others"]), hk_events(&scrub(&Value::Array(others.clone()), &root_s)));
        if want_hk != got_hk {
            return Err(format!("{name} turn {i}: housekeeping events differ\n  want {want_hk:?}\n  got  {got_hk:?}"));
        }
        n_others += got_hk.len();
        let (mut wf, mut gf) = (Ids(Vec::new()), Ids(Vec::new()));
        for (f, want) in turn.get("looked").and_then(Value::as_object).into_iter().flatten() {
            let got = std::fs::read_to_string(home_dir.join(f)).ok().map(|t| scrub_text(&t, &root_s));
            let (w, g) = (norm_file(f, want.as_str(), &mut wf), norm_file(f, got.as_deref(), &mut gf));
            if w != g {
                return Err(format!("{name} turn {i}: {f} differs\n  want {w}\n  got  {g}"));
            }
            n_saved += 1;
        }
        // rustRefuses: the turn runs into something the Rust agent refuses by name (a Set it up card switched on Hands,
        // which the agent doesn't run yet). Its answer, events and files are compared above; the job's requests are not.
        if let Some(why) = turn.get("rustRefuses").and_then(Value::as_str) {
            let err = got.iter().find(|e| e["type"] == "error").and_then(|e| e["text"].as_str()).unwrap_or("");
            if !err.contains(why) {
                return Err(format!("{name} turn {i}: should be refused naming \"{why}\", got {err:?}"));
            }
            continue;
        }
        // the requests
        let sent: Vec<String> = m.log.lock().unwrap()[before..].iter().map(|b| without_find_files(&note_apart(b)).map(|b| rands(&scrub_text(&b, &root_s), &mut got_rands))).collect::<Result<_, _>>().map_err(|e| format!("{name} turn {i}: {e}"))?;
        let want: Vec<String> = requests.iter().filter(|r| r["turn"].as_u64() == Some(i as u64)).map(|r| rands(&serde_json::to_string(&r["body"]).unwrap(), &mut want_rands)).collect();
        let same = |k: usize| match (want.get(k), sent.get(k)) {
            (Some(w), Some(g)) => w == g || deliberate(case, turn, w, g) || (CHUNK_TRIM.contains(&name) && chunk_trimmed(w, g)),
            _ => false,
        };
        if (0..want.len().max(sent.len())).any(|k| !same(k)) {
            let k = (0..want.len().max(sent.len())).find(|k| !same(*k)).unwrap();
            let (w, g) = (want.get(k).cloned().unwrap_or("-".into()), sent.get(k).cloned().unwrap_or("-".into()));
            let at = w.chars().zip(g.chars()).take_while(|(a, b)| a == b).count();
            let errs: Vec<String> = got.iter().filter(|e| e["type"] == "error").map(|e| e["text"].to_string()).collect();
            return Err(format!("{name} turn {i}, request {k} of {} (Rust sent {}): at character {at}\n  want …{}\n  got  …{}\n  errors: {errs:?}", want.len(), sent.len(), w.chars().skip(at.saturating_sub(60)).take(200).collect::<String>(), g.chars().skip(at.saturating_sub(60)).take(200).collect::<String>()));
        }
        n_req += sent.len();
        // the events and the saved chat
        let (mut wi, mut gi) = (Ids(Vec::new()), Ids(Vec::new()));
        let want_ev = norm_events(rands_v(&turn["events"], &mut want_rands).as_array().map(Vec::as_slice).unwrap_or(&[]), &mut wi);
        let got_ev = norm_events(&rands_v(&scrub(&Value::Array(got), &root_s), &mut got_rands).as_array().cloned().unwrap_or_default(), &mut gi);
        if want_ev != got_ev {
            return Err(format!("{name} turn {i}: events differ at {}", first_diff("event", &want_ev, &got_ev)));
        }
        n_ev += got_ev.len();
        let (want_q, want_st, want_n) = norm_others(&rands_v(&turn["others"], &mut want_rands).as_array().cloned().unwrap_or_default(), &mut wi);
        let (got_q, got_st, got_n) = norm_others(&rands_v(&scrub(&Value::Array(others.clone()), &root_s), &mut got_rands).as_array().cloned().unwrap_or_default(), &mut gi);
        if want_n != got_n {
            return Err(format!("{name} turn {i}: notes differ at {}", first_diff("note", &want_n, &got_n)));
        }
        // A chat's title comes from its first message, so the older messages Rust still holds keep the first title.
        let untitled = |q: Vec<Value>| -> Vec<Value> {
            if !CHUNK_TRIM.contains(&name) {
                return q;
            }
            q.into_iter()
                .map(|mut e| {
                    for j in e["jobs"].as_array_mut().into_iter().flatten() {
                        if let Some(h) = j.get_mut("home").and_then(Value::as_object_mut) {
                            h.remove("title");
                        }
                    }
                    e
                })
                .collect()
        };
        let (want_q, got_q) = (untitled(want_q), untitled(got_q));
        if want_q != got_q {
            return Err(format!("{name} turn {i}: queue events differ at {}", first_diff("queue event", &want_q, &got_q)));
        }
        if want_st != got_st {
            return Err(format!("{name} turn {i}: status lines differ at {}", first_diff("status", &want_st, &got_st)));
        }
        n_others += got_q.len() + got_st.len() + got_n.len();
        let file = home.data_dir.join("sessions").join(format!("{}.json", session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()));
        let saved: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let (want_s, got_s) = (norm_saved(&rands_v(&turn["saved"], &mut want_rands), &mut wi), norm_saved(&rands_v(&scrub(&lightsmith_brain::agent::house::without_walk(&saved), &root_s), &mut got_rands), &mut gi));
        if CHUNK_TRIM.contains(&name) {
            let (w, g) = (rands_v(&turn["saved"], &mut want_rands).as_array().cloned().unwrap_or_default(), rands_v(&scrub(&saved, &root_s), &mut got_rands).as_array().cloned().unwrap_or_default());
            let tail = g.len().saturating_sub(w.len());
            let (wn, gn) = (norm_saved(&Value::Array(w.clone()), &mut Ids(Vec::new())), norm_saved(&Value::Array(g[tail..].to_vec()), &mut Ids(Vec::new())));
            if g.len() < w.len() || wn != gn || g.len() > 50 || g.first().map(|m| m["role"] != "user").unwrap_or(false) {
                return Err(format!("{name} turn {i}: saved chat ({} messages) should end with Node's ({} messages), start with the user and hold at most 50", g.len(), w.len()));
            }
            let older_file = lightsmith_brain::agent::chats::older_file(&home.data_dir.join("sessions"), &session);
            let got_o = std::fs::read_to_string(&older_file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|o| o.as_array().map(Vec::len)).unwrap_or(0);
            let want_o = turn.get("older").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
            if got_o > want_o {
                return Err(format!("{name} turn {i}: older file holds {got_o} messages, more than Node's {want_o}"));
            }
            n_saved += 1;
        } else if want_s != got_s {
            let (w, g) = (want_s.as_array().cloned().unwrap_or_default(), got_s.as_array().cloned().unwrap_or_default());
            return Err(format!("{name} turn {i}: saved chat differs at {}", first_diff("message", &w, &g)));
        } else {
            n_saved += 1;
            // The chat's older file (the messages trimmed off it), when Node had one; none here when Node had none.
            let older_file = lightsmith_brain::agent::chats::older_file(&home.data_dir.join("sessions"), &session);
            let older: Option<Value> = std::fs::read_to_string(&older_file).ok().and_then(|t| serde_json::from_str(&t).ok());
            let (want_o, got_o) = (turn.get("older").map(|o| norm_saved(o, &mut wi)), older.map(|o| norm_saved(&scrub(&o, &root_s), &mut gi)));
            if want_o != got_o {
                return Err(format!("{name} turn {i}: older file differs\n  want {}\n  got  {}", want_o.unwrap_or(Value::Null), got_o.unwrap_or(Value::Null)));
            }
        }
        // The Undo records (turn-changes.js) as they are after the turn.
        let data_dir = home.data_dir.clone();
        let want_c = norm_changes(turn.get("changes").unwrap_or(&json!([])), &want_turns);
        let got_c = norm_changes(&scrub(&read_changes(&data_dir), &root_s), &got_turns);
        if want_c != got_c {
            return Err(format!("{name} turn {i}: Undo records differ\n  want {want_c}\n  got  {got_c}"));
        }
        // Undo of an earlier turn, which of the chat's messages still have changes, and the files afterwards.
        if let Some(n) = turn.get("undo").and_then(Value::as_u64) {
            let ask = got_turns.get(n as usize).map(|t| t.0.clone()).unwrap_or_default();
            let r = lightsmith_brain::agent::turn_changes::undo_reply(&data_dir, &session, &ask, 0);
            let asks = Value::Array(lightsmith_brain::agent::turn_changes::changed_turns(&data_dir, &session).into_iter().map(Value::String).collect());
            let files: serde_json::Map<String, Value> = turn.get("undoFiles").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|f| (f.to_string(), std::fs::read_to_string(home_dir.join(f)).map(Value::String).unwrap_or(Value::Null))).collect();
            let got_u = json!({ "status": r.status, "body": scrub(&r.body, &root_s), "asks": turn_of_asks(&asks, &got_turns), "files": files });
            let mut want_u = turn["undoResult"].clone();
            want_u["asks"] = turn_of_asks(&want_u["asks"], &want_turns);
            if want_u != got_u {
                return Err(format!("{name} turn {i}: Undo differs\n  want {want_u}\n  got  {got_u}"));
            }
        }
        // Node's turn is over once "done" is out; the desk has let go of the job by the next message.
        let until = Instant::now() + Duration::from_secs(5);
        while desk.busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // What the web tools asked the fake web, in order.
    if let Some(want) = case.get("webAsked") {
        let got = Value::Array(web.asked.lock().unwrap().clone());
        if &got != want {
            return Err(format!("{name}: the web was asked differently\n  want {want}\n  got  {got}"));
        }
    }
    Ok((n_req, n_ev, n_saved, n_others))
}

#[test]
fn live_turns_match_node() {
    let dir = Path::new(HERE).join("tests/golden/prompts");
    let cases = read(&Path::new(HERE).join("tests/prompts/cases.json"));
    let clock = cases["clock"].as_str().unwrap().to_string();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    // LIVE_CASES=a,b replays only those recordings (while working on one); the full run is the default.
    if let Ok(only) = std::env::var("LIVE_CASES") {
        files.retain(|f| only.split(',').any(|o| f.file_stem().is_some_and(|s| s == o)));
    }
    files.retain(|f| !NOT_BOB.iter().any(|c| f.file_stem().is_some_and(|s| s == *c)));
    let mut failed = Vec::new();
    let (mut req, mut ev, mut saved, mut other, mut ran) = (0, 0, 0, 0, 0usize);
    for f in &files {
        match run_case(f, &clock) {
            Ok((a, b, c, d)) => {
                req += a;
                ev += b;
                saved += c;
                other += d;
                ran += 1;
            }
            Err(e) => failed.push(e),
        }
    }
    eprintln!("live: {} of {} recordings as Node: {req} requests, {ev} events, {other} queue and status events, {saved} saved chats; {} refused by name as not ported yet; {} done differently on purpose", (ran as usize).saturating_sub(REFUSED.len() + NOT_BOB.len()), files.len(), REFUSED.len(), NOT_BOB.len());
    assert!(failed.is_empty(), "{} of {} recordings differ:\n{}", failed.len(), files.len(), failed.join("\n\n"));
}

/// Bob's Dec 4 bug, designed out (docs/bob-bugs-dec4.md): with Skip approvals on, a turn that reads a file and then
/// keeps something (approve-yes's replies) runs with no card at all. In Bob the file's text brought the card back.
#[test]
fn skip_approvals_shows_no_card_even_after_outside_text() {
    let mut case = read(&Path::new(HERE).join("tests/golden/prompts/approve-yes.json"));
    case["settings"]["hands"] = json!({ "free": true });
    let root = short_temp().join(format!("ls-free-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    for (k, v) in case["settings"].as_object().unwrap() {
        cfg[k.as_str()] = v.clone();
    }
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    for (rel, body) in case["files"].as_object().unwrap() {
        std::fs::write(home_dir.join(rel), body.as_str().unwrap()).unwrap();
    }
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
    let m = mock(case["replies"].as_array().cloned().unwrap(), clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    let turn = &case["turns"][0];
    let r = desk.chat(&json!({ "sessionId": "main", "text": turn["text"], "effort": "low" }));
    let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
    let (mut cards, mut done, mut tools) = (0, false, Vec::new());
    let until = Instant::now() + Duration::from_secs(60);
    while !done && Instant::now() < until {
        let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
        if ev["type"] == "approval" {
            cards += 1;
            desk.approve(&json!({ "id": ev["id"], "allow": true }));
        }
        if ev["type"] == "tool" {
            tools.push(ev["name"].as_str().unwrap_or("").to_string());
        }
        done = ev["type"] == "done" && ev["turnId"] == json!(id);
    }
    assert!(done, "the turn ends");
    assert_eq!(cards, 0, "no card with Skip approvals on, even after read_file");
    assert_eq!(tools, ["read_file", "remember"], "both steps ran");
    let until = Instant::now() + Duration::from_secs(5);
    while desk.busy() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// Bob's Dec 4 bug "needless brain swaps in one-brain mode", designed out (docs/bob-bugs-dec4.md): with One brain on,
/// a Medium turn, the wake after it, a Low turn and another Medium turn all run on one load of the main brain, at one
/// chat memory size, so every request sends the same max_tokens. With it off the same turns load the brain again
/// after the Medium job, as Bob's brain does (the recordings' way, kept).
#[test]
fn one_brain_loads_the_brain_once() {
    fn run(one_brain: bool) -> (usize, Vec<Option<u64>>) {
        let root = short_temp().join(format!("ls-one-{}-{}", one_brain, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
        cfg["userName"] = json!("Sam");
        cfg["models"] = json!({ "bob": "qwen3.6:27b" });
        cfg["oneBrain"] = json!(one_brain);
        let home_dir = root.join("home");
        std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
        let config_file = root.join("config.json");
        std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
        let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
        let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
        let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
        let replies = vec![json!({ "content": "Biscuit." }), json!({ "content": "Pepper." }), json!({ "content": "Miso." })];
        let m = mock(replies, clock.clone(), 0);
        let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
        let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
        let c2 = clock.clone();
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
            link: link.clone(),
            now: Box::new(move || c2.load(Ordering::SeqCst)),
            zone: "UTC".into(),
            sessions: home.data_dir.join("sessions"),
        });
        let rx = desk.subscribe();
        for (text, effort) in [("A name for a cat?", "medium"), ("Another one?", "low"), ("One more?", "medium")] {
            let r = desk.chat(&json!({ "sessionId": "main", "text": text, "effort": effort }));
            let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
            let until = Instant::now() + Duration::from_secs(60);
            let mut done = false;
            while !done && Instant::now() < until {
                let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
                if ev["type"] == "error" {
                    panic!("the turn failed: {ev}");
                }
                done = ev["type"] == "done" && ev["turnId"] == json!(id);
            }
            assert!(done, "the {effort} turn ends");
            let until = Instant::now() + Duration::from_secs(5);
            while desk.busy() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let sent: Vec<Option<u64>> = m.log.lock().unwrap().iter().filter_map(|b| serde_json::from_str::<Value>(b).ok()).filter(|b| b["stream"] != false).map(|b| b["max_tokens"].as_u64()).collect();
        let loads = link.loads.load(Ordering::SeqCst);
        drop(desk);
        drop(m);
        let _ = std::fs::remove_dir_all(&root);
        (loads, sent)
    }
    let (loads, sent) = run(true);
    assert_eq!(loads, 1, "One brain: the main brain loads once for all three turns");
    assert_eq!(sent, vec![Some(32768); 3], "One brain: every request runs on the same chat memory size");
    let (loads, _) = run(false);
    assert!(loads >= 2, "One brain off: the brain loads again after the Medium job (Bob's way), got {loads}");
}

/// Learn how-tos (howtos.rs): a job that went well is offered as a how-to only when the same kind of job goes well
/// again (Bob offered after the first), the card's Save keeps it in general words, and the next close request gets it
/// back in the turn note as "use it only if it fits".
#[test]
fn a_how_to_is_offered_on_a_repeated_job_and_comes_back_only_when_it_fits() {
    let root = short_temp().join(format!("ls-howto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    cfg["userName"] = json!("Sam");
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    cfg["howtos"] = json!(true);
    cfg["hands"] = json!({ "free": true });
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    std::fs::write(home_dir.join("inn/plan.md"), "Plant tomatoes after May 20.").unwrap();
    std::fs::write(home_dir.join("inn/beans.md"), "Beans go in early June.").unwrap();
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
    let call = |id: &str, name: &str, args: Value| json!({ "tool_calls": [{ "id": id, "name": name, "arguments": args }] });
    let inn = home_dir.join("inn").display().to_string();
    let job = |n: &str| {
        vec![
            call(&format!("l{n}"), "list_folder", json!({ "path": inn })),
            call(&format!("a{n}"), "read_file", json!({ "path": "plan.md" })),
            call(&format!("b{n}"), "read_file", json!({ "path": "beans.md" })),
            json!({ "content": "Tomatoes after May 20, beans in early June." }),
        ]
    };
    let mut replies = job("1");
    replies.extend(job("2"));
    replies.push(json!({ "content": "A poem about rain." }));
    replies.extend(job("3"));
    let m = mock(replies, clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), unloaded: Default::default(), beside: Mutex::new(None) });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    // One turn: (how-to cards offered, tools that ran). Other cards are allowed.
    let run = |text: &str| -> (Vec<Value>, Vec<String>) {
        let r = desk.chat(&json!({ "sessionId": "main", "text": text, "effort": "low" }));
        let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
        let (mut offers, mut tools, mut done) = (Vec::new(), Vec::new(), false);
        let until = Instant::now() + Duration::from_secs(60);
        while !done && Instant::now() < until {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
            if ev["type"] == "approval" {
                if ev["howto"] == json!(true) {
                    offers.push(ev.clone());
                } else {
                    desk.approve(&json!({ "id": ev["id"], "allow": true }));
                }
            }
            if ev["type"] == "tool" {
                tools.push(format!("{}: {}", ev["name"].as_str().unwrap_or(""), ev["summary"].as_str().unwrap_or("")));
            }
            done = ev["type"] == "done" && ev["turnId"] == json!(id);
        }
        assert!(done, "the turn ends: {tools:?}");
        let until = Instant::now() + Duration::from_secs(5);
        while desk.busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        (offers, tools)
    };
    let (offers, tools) = run("Sum up the garden notes in the inn folder");
    assert_eq!(tools.len(), 3, "{tools:?}");
    assert!(offers.is_empty(), "no card after the first job of its kind (Bob offered one here)");
    let (offers, tools) = run("Sum up the garden notes in the inn folder for the spring");
    let seen = std::fs::read_to_string(home.data_dir.join("howtos-seen.json")).unwrap_or_default();
    assert_eq!(offers.len(), 1, "the same kind of job again: one card: {tools:?} {seen}");
    let card = &offers[0];
    assert_eq!(card["steps"], json!(["list the path", "read the file"]), "steps in general words, the same step on several files once");
    let saved = desk.approve(&json!({ "id": card["id"], "allow": true, "note": "Garden notes" }));
    assert_eq!(saved.body["saved"]["name"], json!("Garden notes"), "{}", saved.body);
    // An unrelated request doesn't bring it back.
    let (_, tools) = run("Write me a poem about rain");
    assert!(!tools.iter().any(|t| t.starts_with("howto")), "{tools:?}");
    // A close one does, as a note to use only if it fits.
    let (offers, tools) = run("Sum up the garden notes in the inn folder for the summer");
    assert_eq!(tools[0], "howto: Using the how-to \"Garden notes\"");
    assert!(offers.is_empty(), "no new card for a job a how-to covers");
    let log = m.log.lock().unwrap().join("\n");
    assert_eq!(log.matches("Use it only if it fits what Sam asked now").count() >= 1, true);
    let list = lightsmith_brain::agent::howtos::list(&home.data_dir, clock.load(Ordering::SeqCst));
    assert_eq!(list[0]["used"], json!(1), "its tools ran, so it counts as used");
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// Handoffs issue 38 (Bob's unhobbling audit): Bob ran at most 6 calls of a reply and dropped the rest. Lightsmith runs
/// them all, so seven files asked for in one reply are seven files read, with no "Not run" note.
#[test]
fn every_call_in_a_reply_runs() {
    let root = short_temp().join(format!("ls-seven-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    cfg["userName"] = json!("Sam");
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    for i in 1..=7 {
        std::fs::write(home_dir.join(format!("inn/s{i}.md")), format!("Note {i}.")).unwrap();
    }
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
    let calls: Vec<Value> = (1..=7).map(|i| json!({ "id": format!("call_{i}"), "name": "read_file", "arguments": { "path": format!("s{i}.md") } })).collect();
    let m = mock(vec![json!({ "tool_calls": calls }), json!({ "content": "Read all seven." })], clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    let r = desk.chat(&json!({ "sessionId": "main", "text": "Read my seven notes", "effort": "low" }));
    let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
    let (mut tools, mut done) = (Vec::new(), false);
    let until = Instant::now() + Duration::from_secs(60);
    while !done && Instant::now() < until {
        let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
        if ev["type"] == "approval" {
            desk.approve(&json!({ "id": ev["id"], "allow": true }));
        }
        if ev["type"] == "tool" {
            tools.push(ev["summary"].as_str().unwrap_or("").to_string());
        }
        done = ev["type"] == "done" && ev["turnId"] == json!(id);
    }
    assert!(done, "the turn ends: {tools:?}");
    assert_eq!(tools.len(), 7, "all seven calls ran: {tools:?}");
    let log = m.log.lock().unwrap().join("\n");
    assert!(log.contains("Note 7."), "the seventh file's text reaches the model");
    assert!(!log.contains("Not run: 1 more call"), "no call is dropped");
    let until = Instant::now() + Duration::from_secs(5);
    while desk.busy() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// The app looks up one message at a time and leaves out what would wait (`knowledge::given`), so tests with a library
/// run one after another.
static ONE_LIBRARY: Mutex<()> = Mutex::new(());

/// Facts from the knowledge library reach the model without anyone asking for a lookup: in the note beside the message,
/// never in the system prompt (the server's cache keeps that), and only when they are about it. The pack is one whose id
/// doesn't end in "-facts" and that came without an index.
#[test]
fn a_question_gets_the_librarys_facts_without_a_lookup() {
    let _one = ONE_LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    let root = short_temp().join(format!("ls-given-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    cfg["userName"] = json!("Sam");
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let pack = lightsmith_brain::library::dir(&home).join("checked-answers");
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(pack.join("pack.json"), r#"{"id":"checked-answers","name":"Checked answers","licence":"MIT","source":"test"}"#).unwrap();
    let facts: Vec<String> = [("Tervane", "boiling point", "131.4 C"), ("Quillmoor bridge", "length", "812 m"), ("Dog", "kind of", "mammal")]
        .iter()
        .map(|(t, p, v)| json!({ "thing": t, "property": p, "value": v, "path": "Things", "source": "the test" }).to_string())
        .collect();
    std::fs::write(pack.join("facts.jsonl"), facts.join("\n")).unwrap();
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
    let m = mock(vec![json!({ "content": "It boils at 131.4 C." }), json!({ "content": "Glad it did." }), json!({ "content": "131.4 C." }), json!({ "content": "Still 131.4 C." })], clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    let ask = |text: &str| -> Vec<String> {
        let r = desk.chat(&json!({ "sessionId": "main", "text": text, "effort": "low" }));
        let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
        let (mut tools, until) = (Vec::new(), Instant::now() + Duration::from_secs(60));
        while Instant::now() < until {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
            if ev["type"] == "tool" {
                tools.push(ev["summary"].as_str().unwrap_or("").to_string());
            }
            if ev["type"] == "done" && ev["turnId"] == json!(id) {
                return tools;
            }
        }
        panic!("the turn ends: {tools:?}");
    };
    // The first look builds the pack's index, which a busy computer may not finish in the 3 seconds a message waits
    // for it. It is built here, so the questions below test what is found and not how fast this computer is.
    let ready = lightsmith_brain::knowledge::given(&lightsmith_brain::library::dir(&home), &cfg, "What is the boiling point of tervane?", "2026-11-20", Duration::from_secs(60));
    assert_eq!(ready.map(|g| g.count()), Some(1));
    assert_eq!(ask("What is the boiling point of tervane?"), ["Found 1 entry in the knowledge library"]);
    assert_eq!(ask("Thanks, that worked!"), Vec::<String>::new());
    let log = m.log.lock().unwrap().clone();
    assert_eq!(log.len(), 2, "one request a message, no lookup call");
    // The second request is the first one with the answer and the new message after it, so the engine reads only those.
    let sent: Vec<Value> = log.iter().map(|b| serde_json::from_str(b).unwrap()).collect();
    assert_eq!(sent[0]["tools"], sent[1]["tools"]);
    let (first, second) = (sent[0]["messages"].as_array().unwrap(), sent[1]["messages"].as_array().unwrap());
    assert_eq!(first[..], second[..first.len()]);
    assert_eq!(second.len(), first.len() + 2);
    for m in second.iter().filter(|m| m["role"] == "user") {
        assert!(m["content"].as_str().unwrap().starts_with("[Note from the system]\nCurrent date and time for "), "{m}");
    }
    assert!(first[1]["content"].as_str().unwrap().contains("131.4 C") && !second.last().unwrap()["content"].as_str().unwrap().contains("131.4 C"));
    let (first, second): (Value, Value) = (serde_json::from_str(&log[0]).unwrap(), serde_json::from_str(&log[1]).unwrap());
    let messages = |v: &Value| v["messages"].as_array().unwrap().iter().map(|m| m["content"].to_string()).collect::<Vec<_>>();
    let (a, b) = (messages(&first), messages(&second));
    let fact = "Tervane: boiling point = 131.4 C";
    assert!(a[1..].iter().any(|m| m.contains(fact) && m.contains("knowledge library")), "{a:?}");
    assert!(!a.join(" ").contains("Quillmoor") && !b.last().unwrap().contains(fact), "only what is about the message, for that message");
    assert_eq!(a[0], b[0], "the system prompt stays the same");
    // Asked again, the fact is named and not repeated: the first message's note still shows it.
    let sent = |k: usize| messages(&serde_json::from_str(&m.log.lock().unwrap()[k]).unwrap());
    ask("What is the boiling point of tervane?");
    let c = sent(2);
    assert_eq!(b[..], c[..b.len()]);
    let last = c.last().unwrap();
    assert!(last.contains("Already shown above: Tervane") && !last.contains(fact), "{last}");
    assert_eq!(c.join(" ").matches(fact).count(), 1);
    assert_eq!(c.join(" ").matches("Knowledge map (").count(), 1, "the map is shown once");
    // Old notes that fill a quarter of the memory go together, and what they showed is shown again.
    while desk.busy() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let file = home.data_dir.join("sessions/main.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let old = saved[2]["turnNote"].as_str().unwrap().to_string();
    saved[2]["turnNote"] = json!(format!("{old} {}", "word ".repeat(40_000)));
    std::fs::write(&file, saved.to_string()).unwrap();
    ask("What is the boiling point of tervane?");
    let d = sent(3);
    assert_eq!(d.join(" ").matches("[Note from the system]").count(), 1);
    assert!(d.last().unwrap().contains(fact) && d.last().unwrap().contains("Knowledge map (") && !d.join(" ").contains("Already shown above"), "{d:?}");
    while desk.busy() {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// "I don't know" with the library not looked in is sent back once with where to look, the next answer takes its place,
/// and an answer that knows is left alone (lightwell_again.rs).
#[test]
fn an_answer_that_doesnt_know_is_looked_up_once_more() {
    let _one = ONE_LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    let root = short_temp().join(format!("ls-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    cfg["userName"] = json!("Sam");
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let pack = lightsmith_brain::library::dir(&home).join("checked-answers");
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(pack.join("pack.json"), r#"{"id":"checked-answers","name":"Checked answers","licence":"MIT","source":"test"}"#).unwrap();
    let facts: Vec<String> = [("Tervane", "boiling point", "131.4 C"), ("Quillmoor bridge", "length", "812 m"), ("Dog", "kind of", "mammal")]
        .iter()
        .map(|(t, p, v)| json!({ "thing": t, "property": p, "value": v, "path": "Things", "source": "the test" }).to_string())
        .collect();
    std::fs::write(pack.join("facts.jsonl"), facts.join("\n")).unwrap();
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
    let m = mock(vec![json!({ "content": "I don't know who that is." }), json!({ "content": "Neither the library nor I know the mayor of Ostmor." }), json!({ "content": "Paris." }), json!({ "content": "It boils at 131.4 C, as Pevrel Lunt is known to have measured." }), json!({ "content": "It boils at 131.4 C. The library only has its boiling point, not who measured it." })], clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    let ask = |text: &str| -> Vec<String> {
        let r = desk.chat(&json!({ "sessionId": "main", "text": text, "effort": "low" }));
        let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
        let (mut tools, until) = (Vec::new(), Instant::now() + Duration::from_secs(60));
        while Instant::now() < until {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
            if ev["type"] == "tool" {
                tools.push(ev["summary"].as_str().unwrap_or("").to_string());
            }
            if ev["type"] == "done" && ev["turnId"] == json!(id) {
                return tools;
            }
        }
        panic!("the turn ends: {tools:?}");
    };
    assert_eq!(ask("Who is the mayor of Ostmor?"), ["Looking again before saying it isn't known"]);
    let log = || m.log.lock().unwrap().iter().map(|b| serde_json::from_str(b).unwrap()).collect::<Vec<Value>>();
    let sent = log();
    assert_eq!(sent.len(), 2, "once, though the second answer doesn't know either");
    let note = sent[1]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(note.contains("not every place was looked in") && note.contains("call lookup"), "{note}");
    assert_eq!(sent[0]["tools"], sent[1]["tools"], "the tools stay, so the server's cache holds");
    let saved = std::fs::read_to_string(home.data_dir.join("sessions/main.json")).unwrap();
    assert!(saved.contains("Neither the library nor I") && !saved.contains("I don't know who that is"), "{saved}");
    assert_eq!(ask("What is the capital of France?"), Vec::<String>::new());
    assert_eq!(log().len(), 3);
    // Beside a note, an answer with names from nowhere goes back once too, and the next one stays.
    let tools = ask("What is the boiling point of tervane?");
    assert!(tools.iter().any(|t| t == "Checking names the library's note doesn't have"), "{tools:?}");
    let sent = log();
    assert_eq!(sent.len(), 5);
    let note = sent[4]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(note.contains("Pevrel Lunt") && note.contains("call lookup"), "{note}");
    let saved = std::fs::read_to_string(home.data_dir.join("sessions/main.json")).unwrap();
    assert!(saved.contains("only has its boiling point") && !saved.contains("Pevrel Lunt is known"), "{saved}");
    while desk.busy() {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// Bob's Dec 6 rule (owner: "autonomy shouldn't ask for anything... if it works outside the allowed folders, we note it;
/// any change should be revertable with the receipt system"): with Skip approvals on, a save outside the ticked folders
/// goes ahead and shows on the receipt with its Undo. Lightsmith's own data folder stays closed.
#[test]
fn with_skip_approvals_on_a_save_outside_the_ticked_folders_goes_ahead_on_the_receipt() {
    let root = short_temp().join(format!("ls-outside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    cfg["userName"] = json!("Sam");
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    cfg["hands"] = json!({ "free": true });
    cfg["readRoots"] = json!([home_dir.join("inn").display().to_string()]);
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
    let out = root.join("elsewhere/plan.txt");
    let own = home.data_dir.join("notes-test.txt");
    let write = |id: &str, p: &Path| json!({ "tool_calls": [{ "id": id, "name": "write_file", "arguments": { "path": p.display().to_string(), "content": "Plan." } }] });
    let m = mock(vec![write("w1", &out), json!({ "content": "Saved it." }), write("w2", &own), json!({ "content": "Could not." })], clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let c2 = clock.clone();
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let rx = desk.subscribe();
    let run = |text: &str| -> (Vec<Value>, usize) {
        let r = desk.chat(&json!({ "sessionId": "main", "text": text, "effort": "low" }));
        let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
        let (mut receipts, mut cards, mut done) = (Vec::new(), 0, false);
        let until = Instant::now() + Duration::from_secs(60);
        while !done && Instant::now() < until {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
            if ev["type"] == "approval" {
                cards += 1;
                desk.approve(&json!({ "id": ev["id"], "allow": true }));
            }
            if ev["type"] == "receipt" {
                receipts.push(ev.clone());
            }
            done = ev["type"] == "done" && ev["turnId"] == json!(id);
        }
        assert!(done, "the turn ends");
        let until = Instant::now() + Duration::from_secs(5);
        while desk.busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        (receipts, cards)
    };
    let (receipts, cards) = run("Save the plan in my elsewhere folder");
    assert_eq!(cards, 0, "no card with Skip approvals on");
    assert_eq!(std::fs::read_to_string(&out).unwrap_or_default(), "Plan.", "saved outside the ticked folders");
    let item = &receipts.first().expect("a receipt, though Jobs' receipt is off")["items"][0];
    assert_eq!((item["outside"].clone(), item["undo"].is_string()), (json!(true), true), "{item}");
    run("Save a note in your own data folder");
    assert!(!own.exists(), "Lightsmith's own data folder stays closed");
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// A Brain with a real desk on a scripted model: what the tests below about locked chats, guest chats and Tidy up share.
struct Rig {
    brain: Brain,
    desk: Desk,
    home: Home,
    machine: Machine,
    rx: std::sync::mpsc::Receiver<Value>,
    m: Mock,
    root: PathBuf,
}

impl Rig {
    fn new(tag: &str, extra: Value, replies: Vec<Value>) -> Rig {
        let root = short_temp().join(format!("ls-rig-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home_dir = root.join("home");
        std::fs::create_dir_all(home_dir.join("inn/bob/sessions")).unwrap();
        let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
        cfg["userName"] = json!("Sam");
        cfg["models"] = json!({ "bob": "qwen3.6:27b" });
        for (k, v) in extra.as_object().unwrap() {
            cfg[k] = v.clone();
        }
        let config_file = root.join("config.json");
        std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
        let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
        let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
        let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
        let m = mock(replies, clock.clone(), 0);
        let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
        let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
            link,
            now: Box::new(move || clock.load(Ordering::SeqCst)),
            zone: "UTC".into(),
            sessions: home.data_dir.join("sessions"),
        });
        let rx = desk.subscribe();
        let brain = Brain::with_machine(home.clone(), machine.clone());
        let _ = brain.agent.set(desk.clone());
        lightsmith_brain::hk_brain::attach(&brain);
        Rig { brain, desk, home, machine, rx, m, root }
    }

    fn cfg(&self) -> Value {
        config::load(&self.home, &self.machine)
    }

    fn chat_file(&self, name: &str) -> PathBuf {
        self.home.data_dir.join("sessions").join(name)
    }

    fn post(&self, path: &str, body: Value) -> lightsmith_brain::Reply {
        let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
        (lightsmith_brain::find(&on, "POST", path).unwrap_or_else(|| panic!("no route {path}")).handle)(&self.brain, &Call::post(path, body))
    }

    /// One message, to its end: the answer.
    fn say(&self, session: &str, text: &str) -> String {
        let r = self.desk.chat(&json!({ "sessionId": session, "text": text, "effort": "low" }));
        let id = r.body["turnId"].as_str().unwrap_or_else(|| panic!("a turn starts: {:?}", r.body)).to_string();
        let mut last = String::new();
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(Instant::now() < until, "the turn ends");
            let Ok(ev) = self.rx.recv_timeout(Duration::from_millis(50)) else { continue };
            if ev["turnId"] != json!(id) {
                continue;
            }
            match ev["type"].as_str() {
                Some("final") => last = ev["text"].as_str().unwrap_or("").to_string(),
                Some("error") => panic!("the turn failed: {ev}"),
                Some("done") => break,
                _ => {}
            }
        }
        let until = Instant::now() + Duration::from_secs(5);
        while self.desk.busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        last
    }

    /// Every file under the home that holds these words.
    fn files_with(&self, words: &str) -> Vec<PathBuf> {
        fn walk(d: &Path, words: &str, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, words, out);
                } else if String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default()).contains(words) {
                    out.push(p);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, words, &mut out);
        out
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        lightsmith_brain::vault::set_key(&self.cfg(), None);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Lock my chats and memory: while no passcode was typed nothing is answered and nothing on disk changes; once it was,
/// the chat's earlier messages reach the model, the new ones join them, and Tidy up and Sum up and carry on read the
/// sealed files and leave them sealed.
#[test]
fn a_locked_chat_is_refused_and_a_sealed_one_survives_a_turn() {
    use lightsmith_brain::vault;
    let summed = json!({ "content": "{\"summary\": \"They planned the garden.\", \"facts\": [\"Sam grows tomatoes\"]}" });
    let rig = Rig::new("sealed", json!({ "lock": { "enabled": true, "encrypt": true } }), vec![json!({ "content": "Beans next." }), summed]);
    let cfg = rig.cfg();
    let file = rig.chat_file("main.json");
    let old: Vec<Value> = (0..12).map(|i| json!({ "role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("Garden line {i}"), "id": format!("a{i:07}"), "at": 1_773_476_760_000_i64 + i })).collect();
    let key = [9u8; 32];
    std::fs::write(&file, vault::seal_with(&json!(old).to_string(), &key)).unwrap();
    let memory = PathBuf::from(cfg["memoryFile"].as_str().unwrap());
    std::fs::write(&memory, vault::seal_with("# Memory\n- The user likes tea (2026-03-01)\n", &key)).unwrap();
    let before = std::fs::read(&file).unwrap();

    assert_eq!(rig.desk.chat(&json!({ "sessionId": "main", "text": "What next?", "effort": "low" })).status, 401);
    assert_eq!(rig.post("/api/chat/compact", json!({ "sessionId": "main" })).status, 401);
    assert_eq!(rig.post("/api/hk/run", json!({})).status, 401);
    assert_eq!(std::fs::read(&file).unwrap(), before, "locked: the chat's file is as it was");
    assert!(rig.m.log.lock().unwrap().is_empty(), "locked: no model was asked");

    vault::set_key(&cfg, Some(key));
    assert_eq!(rig.say("main", "What next?"), "Beans next.");
    let sent = rig.m.log.lock().unwrap()[0].clone();
    assert!(sent.contains("Garden line 11"), "the sealed chat reaches the model");
    let open = |f: &Path| {
        let raw = std::fs::read(f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        assert!(vault::is_sealed(&raw), "{} stays sealed", f.display());
        vault::unseal_with(&raw, Some(&key)).unwrap()
    };
    let now: Vec<Value> = serde_json::from_str(&open(&file)).unwrap();
    assert_eq!(now.len(), 14, "the twelve messages from before and the two new ones");

    let r = rig.post("/api/chat/compact", json!({ "sessionId": "main" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(open(&rig.chat_file("main.summary.json")).contains("They planned the garden."));
    assert!(open(&rig.chat_file("main.older.json")).contains("Garden line 0"));
    assert!(open(&memory).contains("Sam grows tomatoes") && open(&memory).contains("likes tea"));
    // The Tasks list (queue.json) keeps a chat's name and each job's own words in plain text, as Bob's does.
    let plain: Vec<PathBuf> = rig.files_with("Garden line").into_iter().filter(|f| f.file_name().is_none_or(|n| n != "queue.json")).collect();
    assert_eq!(plain, Vec::<PathBuf>::new(), "no plain copy of the chat is left");
    assert_eq!(rig.files_with("grows tomatoes"), Vec::<PathBuf>::new(), "nor of the memory");
}

/// A guest chat: it follows its own thread, reads no memory, can be summed up, and leaves none of its words on disk.
/// Leaving it lets it go.
#[test]
fn a_guest_chat_is_summed_up_in_memory_and_leaves_nothing_on_disk() {
    let mut replies: Vec<Value> = (0..6).map(|i| json!({ "content": format!("Zanzibar answer {i}.") })).collect();
    replies.push(json!({ "content": "{\"summary\": \"They planned a Zanzibar trip.\", \"facts\": [\"Sam is going to Zanzibar\"]}" }));
    replies.push(json!({ "content": "Pack light." }));
    let rig = Rig::new("guest-sum", json!({ "guestChat": true, "aboutUser": "Sam keeps bees." }), replies);
    let memory = PathBuf::from(rig.cfg()["memoryFile"].as_str().unwrap());
    std::fs::write(&memory, "# Memory\n- The user likes tea (2026-03-01)\n").unwrap();
    let id = "guest-ab12";
    for i in 0..6 {
        rig.say(id, &format!("Zanzibar question {i}"));
    }
    let asked = rig.m.log.lock().unwrap().last().unwrap().clone();
    assert!(asked.contains("Zanzibar answer 4"), "the guest chat follows its own thread");
    assert!(!asked.contains("likes tea") && !asked.contains("keeps bees"), "a guest chat reads no memory");

    let r = rig.post("/api/chat/compact", json!({ "sessionId": id }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(rig.desk.guest_held(id).summary.contains("Zanzibar trip"));
    assert_eq!(rig.say(id, "What should I pack?"), "Pack light.");
    let asked = rig.m.log.lock().unwrap().last().unwrap().clone();
    assert!(asked.contains("They planned a Zanzibar trip."), "the summary goes with the next message");
    assert_eq!(rig.files_with("Zanzibar"), Vec::<PathBuf>::new(), "none of it is on disk");
    assert!(!rig.chat_file("guest-ab12.json").exists());

    rig.desk.forget_guest(id);
    assert!(rig.desk.guest_held(id).msgs.is_empty() && rig.desk.guest_held(id).summary.is_empty());
}

/// Topics by meaning: a group with another name but the same meaning joins the topic there is, every topic and memory
/// line gets a vector, and with the embedding model gone Tidy up still runs on names.
#[test]
fn tidy_up_matches_topics_by_meaning() {
    let group = |name: &str| json!({ "content": json!({ "topics": [{ "existing": "", "name": name, "project": "Home", "summary": "Vegetable beds", "note": "Beans too", "open": [], "facts": [], "msgIds": ["m1u00000", "m1a00000"] }] }).to_string() });
    for (tag, near) in [("near", true), ("names", false)] {
        let rig = Rig::new(&format!("topics-{tag}"), json!({ "memoryRecall": true }), vec![json!({ "content": "Hi." }), group("Vegetable patch")]);
        let chat = json!([{ "role": "user", "content": "Where do the beans go?", "id": "m1u00000", "at": 1_773_476_760_000_i64 }, { "role": "assistant", "content": "By the fence.", "id": "m1a00000", "at": 1_773_476_761_000_i64 }]);
        std::fs::write(rig.chat_file("other.json"), chat.to_string()).unwrap();
        let topics = json!({ "topics": [{ "id": "t1", "name": "Garden", "project": "Home", "summary": "Growing food", "note": "Tomatoes first", "open": [], "spans": [], "pics": [], "pinned": false, "edited": false, "lastSeen": 1_773_476_000_000_i64 }], "cursors": { "main": 4_102_444_800_000_i64 } });
        std::fs::write(rig.home.data_dir.join("topics.json"), topics.to_string()).unwrap();
        std::fs::write(rig.cfg()["memoryFile"].as_str().unwrap(), "# Memory\n- The user likes tea (2026-03-01)\n").unwrap();
        if near {
            *rig.brain.keeper.embed.lock().unwrap() = Some(Arc::new(|texts: &[String]| Some(texts.iter().map(|t| if t.contains("Garden") || t.contains("Vegetable") { vec![1.0, 0.1] } else { vec![0.0, 1.0] }).collect())));
        } else {
            *rig.brain.keeper.embed.lock().unwrap() = Some(Arc::new(|_: &[String]| None));
        }
        rig.say("main", "Hello");
        assert_eq!(rig.post("/api/hk/run", json!({})).body, json!({ "started": true }));
        let until = Instant::now() + Duration::from_secs(30);
        while rig.rx.recv_timeout(Duration::from_millis(50)).map(|e| e["type"] != "tidy-done").unwrap_or(true) {
            assert!(Instant::now() < until, "{tag}: Tidy up ends");
        }
        let kept = read(&rig.home.data_dir.join("topics.json"));
        let list = kept["topics"].as_array().unwrap();
        if near {
            assert_eq!(list.len(), 1, "the same meaning is the same topic: {kept}");
            assert_eq!((&list[0]["id"], &list[0]["note"]), (&json!("t1"), &json!("Beans too")));
            assert!(list[0]["vec"].is_array(), "{kept}");
        } else {
            assert_eq!(list.len(), 2, "with no embedding model only names count: {kept}");
        }
    }
}

/// A brain of its own for one scripted chat: what the tests below share.
struct Bench {
    root: PathBuf,
    home: Home,
    home_dir: PathBuf,
    desk: Desk,
    model: Mock,
}

impl Bench {
    fn new(tag: &str, settings: Value, replies: Vec<Value>) -> Bench {
        let root = short_temp().join(format!("ls-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home_dir = root.join("home");
        std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
        let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
        cfg["userName"] = json!("Sam");
        cfg["models"] = json!({ "bob": "qwen3.6:27b" });
        for (k, v) in settings.as_object().unwrap() {
            cfg[k.as_str()] = v.clone();
        }
        let config_file = root.join("config.json");
        std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
        let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
        let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
        let clock = Arc::new(AtomicI64::new(parse_utc("2026-11-20T09:26:00Z")));
        let model = mock(replies, clock.clone(), 0);
        let link = Arc::new(FakeLink { port: model.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
        let (h2, hd) = (home.clone(), home_dir.display().to_string());
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: config::load(&h2, &machine), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(machine.clone()) })),
            link,
            now: Box::new(move || clock.load(Ordering::SeqCst)),
            zone: "UTC".into(),
            sessions: home.data_dir.join("sessions"),
        });
        Bench { root, home, home_dir, desk, model }
    }

    /// One turn to its end. `card` answers each card (the body of POST /api/approve without the id), or leaves it.
    fn turn(&self, text: &str, card: impl Fn(&Value) -> Option<Value>) -> Vec<Value> {
        self.turn_in("main", text, card)
    }

    fn turn_in(&self, chat: &str, text: &str, card: impl Fn(&Value) -> Option<Value>) -> Vec<Value> {
        let rx = self.desk.subscribe();
        let r = self.desk.chat(&json!({ "sessionId": chat, "text": text, "effort": "low" }));
        let id = r.body["turnId"].as_str().expect("a turn starts").to_string();
        let (mut seen, mut done) = (Vec::new(), false);
        let until = Instant::now() + Duration::from_secs(60);
        while !done && Instant::now() < until {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
            if ev["type"] == "approval" {
                if let Some(mut a) = card(&ev) {
                    a["id"] = ev["id"].clone();
                    self.desk.approve(&a);
                }
            }
            done = ev["type"] == "done" && ev["turnId"] == json!(id);
            seen.push(ev);
        }
        assert!(done, "the turn ends: {seen:?}");
        let until = Instant::now() + Duration::from_secs(5);
        while self.desk.busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    fn requests(&self) -> Vec<String> {
        self.model.log.lock().unwrap().clone()
    }

    fn saved(&self) -> Vec<Value> {
        read(&self.home.data_dir.join("sessions/main.json")).as_array().cloned().unwrap()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn asks(name: &str, args: Value) -> Value {
    json!({ "tool_calls": [{ "id": format!("call_{name}"), "name": name, "arguments": args }] })
}

fn of_type<'a>(seen: &'a [Value], t: &str) -> Vec<&'a Value> {
    seen.iter().filter(|e| e["type"] == t).collect()
}

/// chat-hats.js: with a specialist picked for the chat, the message goes straight to it, with no front desk first.
#[test]
fn a_chat_with_its_own_specialist_goes_straight_to_it() {
    let b = Bench::new("hat", json!({}), vec![json!({ "content": "Use a set: it drops doubles." })]);
    std::fs::create_dir_all(&b.home.data_dir).unwrap();
    std::fs::write(b.home.data_dir.join("chat-hats.json"), r#"{"main":"tinker"}"#).unwrap();
    let seen = b.turn("How do I drop doubles from a list?", |_| None);
    let log = b.requests();
    assert_eq!(log.len(), 1, "one request, straight to the specialist");
    assert!(log[0].contains("## The job") && log[0].contains("How do I drop doubles from a list?") && !log[0].contains("ask_specialist"), "{}", &log[0][..400]);
    assert_eq!(of_type(&seen, "final").last().unwrap()["text"], "Use a set: it drops doubles.");
    assert_eq!(b.saved().last().unwrap()["content"], "Use a set: it drops doubles.");
}

/// decisions.js and card timeouts: nobody answers, the job goes on without that step, the same step isn't asked twice,
/// and the job then waits with a note for Carry on.
#[test]
fn a_card_nobody_answers_leaves_its_step_and_the_job_goes_on() {
    // Saving a memory after reading a file (outside text) asks first.
    let keep = || asks("remember", json!({ "fact": "Sam plants the tomatoes around May 20." }));
    let last = json!({ "content": "It says to plant after the last frost.\nDecision: plain text | Markdown | it opens anywhere | easy to change" });
    let b = Bench::new("left", json!({}), vec![asks("read_file", json!({ "path": "plan.md" })), keep(), keep(), last]);
    std::fs::write(b.home_dir.join("inn/plan.md"), "Plant the tomatoes after the last frost, around May 20.").unwrap();
    b.desk.set_card_wait(Duration::from_millis(300));
    let seen = b.turn("What does plan.md say? Keep the gist in mind.", |_| None);
    assert_eq!(of_type(&seen, "approval").len(), 1, "one card, not two: {seen:?}");
    assert_eq!(of_type(&seen, "approval-result")[0]["unanswered"], true);
    let log = b.requests().join("\n");
    assert!(log.contains("nobody answered the card in time (Sam didn't say no)"), "the model hears it isn't a no");
    assert!(!std::fs::read_to_string(b.home_dir.join("inn/bob-memory.md")).unwrap_or_default().contains("tomatoes"), "and nothing was saved");
    let said = of_type(&seen, "announce").iter().map(|e| e["text"].to_string()).collect::<String>();
    assert!(said.contains("OK"), "the chat says a step is left: {said}");
    // The decision sits under the answer and in the log for review.
    assert_eq!(b.saved().last().unwrap()["decisions"][0]["pick"], "plain text");
    let kept = std::fs::read_to_string(b.home.data_dir.join("decisions.jsonl")).unwrap();
    assert!(kept.contains("\"pick\":\"plain text\"") && kept.contains("\"chat\":\"main\""), "{kept}");
    let job = b.desk.queue_view().as_array().into_iter().flatten().find(|j| j["state"] == "interrupted").cloned();
    assert!(job.is_some(), "the job waits in Tasks: {}", b.desk.queue_view());
}

/// walk.js: the card takes the person through the steps, and a key typed there never reaches the model.
#[test]
fn a_walk_through_card_tells_the_model_what_was_done_and_never_a_key() {
    let steps = json!({ "title": "Get a key", "steps": [{ "do": "Make a key", "secret": "HF_TOKEN" }, { "do": "Pick a name", "ask": "Name" }] });
    let b = Bench::new("walk", json!({}), vec![asks("walk_me_through", steps), json!({ "content": "Great question! Everything is set up." })]);
    let seen = b.turn("Walk me through getting an API key", |ev| {
        assert_eq!(ev["walk"]["steps"].as_array().map(Vec::len), Some(2));
        Some(json!({ "allow": true, "note": r#"{"done":2,"stopped":false,"values":{"1":"hf_secret","2":"Lamp"}}"# }))
    });
    assert_eq!(of_type(&seen, "approval").len(), 1);
    let log = b.requests().join("\n");
    assert!(log.contains("Sam did all 2 steps.") && log.contains("they entered: Lamp"), "the model hears what was done");
    assert!(!log.contains("hf_secret") && !seen.iter().any(|e| e.to_string().contains("hf_secret")), "the key goes nowhere");
    // plain-reply.js: the opener is gone from what is shown and from the saved chat.
    assert_eq!(of_type(&seen, "final").last().unwrap()["text"], "Everything is set up.");
    assert_eq!(b.saved().last().unwrap()["content"], "Everything is set up.");
}

/// Nothing is kept from a guest chat: no decision in the log, and no job left waiting in Tasks.
#[test]
fn a_guest_chat_leaves_no_decision_and_no_waiting_job() {
    let b = Bench::new("guest", json!({}), vec![
        asks("read_file", json!({ "path": "plan.md" })),
        asks("remember", json!({ "fact": "Sam plants the tomatoes around May 20." })),
        json!({ "content": "It says May 20.\nDecision: plain text | Markdown | it opens anywhere | easy to change" }),
    ]);
    std::fs::write(b.home_dir.join("inn/plan.md"), "Plant the tomatoes around May 20.").unwrap();
    b.desk.set_card_wait(Duration::from_millis(300));
    let seen = b.turn_in("guest-ab12", "What does plan.md say? Keep the gist in mind.", |_| None);
    assert_eq!(of_type(&seen, "decisions").len(), 1, "the window still lists it while the chat is open");
    assert!(!b.home.data_dir.join("decisions.jsonl").exists());
    assert!(!b.desk.queue_view().as_array().into_iter().flatten().any(|j| j["state"] == "interrupted"));
}

/// Bob's Dec 6 game switch: a job running when a game starts is put aside, not cancelled. It waits in Tasks, tagged,
/// while Gaming is on, and carries on by itself once Normal is back.
#[test]
fn a_job_put_aside_for_a_game_waits_and_then_carries_on() {
    let root = short_temp().join(format!("ls-aside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let clock = Arc::new(AtomicI64::new(parse_utc("2026-12-22T09:26:00Z")));
    let m = mock(vec![json!({ "content": "One two three four five six seven eight.", "delayMs": 5000 }), json!({ "content": "All done." })], clock.clone(), 0);
    let link = Arc::new(FakeLink { port: m.port, secs: 5, loaded: Mutex::new(None), loads: AtomicUsize::new(0), seen: Mutex::new(Vec::new()), beside: Mutex::new(None), unloaded: Default::default() });
    let (h2, m2, hd, c2) = (home.clone(), machine.clone(), home_dir.display().to_string(), clock.clone());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(move || c2.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let pick = |id: &str| config::Settings::open(&home, &machine).save(&json!({ "session": id, "sessionBy": "bob" })).unwrap();
    let job = || desk.queue_view()[0].clone();
    let rx = desk.subscribe();
    desk.chat(&json!({ "sessionId": "main", "text": "Tell me a story about a ship", "effort": "low" }));
    // The game starts as the turn does, before the model answers: it takes its time, or a busy machine is too late.
    let until = Instant::now() + Duration::from_secs(30);
    while !rx.recv_timeout(Duration::from_millis(50)).is_ok_and(|ev| ev["type"] == "start") {
        assert!(Instant::now() < until, "the turn starts");
    }
    pick("light");
    desk.put_aside();
    desk.wait_for_turns(Duration::from_secs(8));
    let j = job();
    assert_eq!((j["state"].clone(), j["pickUp"].clone(), j["gaming"]["tag"].clone()), (json!("waiting"), json!(true), json!("Waiting: Gaming is on")), "{j}");
    assert!(desk.waits_on_gaming(&config::load(&home, &machine)));
    std::thread::sleep(Duration::from_millis(200));
    desk.session_switched();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(job()["state"], "waiting", "it keeps waiting while Gaming is on");
    pick("normal");
    desk.session_switched();
    let until = Instant::now() + Duration::from_secs(30);
    while job()["state"] != "done" && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(job()["state"], "done", "{}", job());
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}

/// Remember what it looks up: a page read for an answer is saved when the turn ends and answers the same question next
/// time with no request to the web. A guest chat, and the setting off, save nothing.
#[test]
fn what_a_turn_looked_up_is_found_in_lightwell_next_time() {
    let _one = ONE_LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    use lightsmith_brain::looked_up;
    const URL: &str = "https://www.example.org/eiffel";
    let page = "<html><head><title>Eiffel Tower</title></head><body><h1>Eiffel Tower</h1><p>The Eiffel Tower is a lattice tower in Paris. It is 330 metres tall, about as high as an 81-storey building. It was completed in 1889 by the firm of Gustave Eiffel.</p><p>Visitors come from many countries and the queue can be long in summer.</p></body></html>";
    let fetch = || json!({ "tool_calls": [{ "id": "f1", "name": "fetch_page", "arguments": { "url": URL } }] });
    let answer = || json!({ "content": "The Eiffel Tower is 330 metres tall." });
    for (tag, extra, session, kept) in [("kept", json!({}), "main", true), ("off", json!({ "rememberLookups": false }), "main", false), ("guest", json!({ "guestChat": true }), "guest-ab12", false)] {
        let look = json!({ "tool_calls": [{ "id": "l1", "name": "lookup", "arguments": { "query": "Eiffel Tower height" } }] });
        let search = |q: &str, when: &str| json!({ "tool_calls": [{ "id": format!("s-{q}"), "name": "web_search", "arguments": { "query": q, "when": when } }] });
        let mut cfg = json!({ "webSearch": true });
        for (k, v) in extra.as_object().unwrap() {
            cfg[k] = v.clone();
        }
        let rig = Rig::new(&format!("looked-{tag}"), cfg, vec![fetch(), answer(), look, answer(), search("Eiffel Tower height", "day"), search("tall Eiffel Tower", "year"), answer()]);
        let web = Arc::new(FakeWeb { pages: json!({ URL: { "status": 200, "headers": { "content-type": "text/html; charset=utf-8" }, "body": page } }), used: Mutex::new(Default::default()), asked: Mutex::new(Vec::new()) });
        rig.desk.set_web(web.clone(), Arc::new(Mutex::new(lightsmith_brain::agent::web::State::default())));
        assert_eq!(rig.say(session, &format!("Read {URL} and tell me how tall the Eiffel Tower is")), "The Eiffel Tower is 330 metres tall.");
        looked_up::settle();
        let asked = web.asked.lock().unwrap().len();
        assert!(asked > 0, "{tag}: the page was read");
        let file = lightsmith_brain::library::dir(&rig.home).join("looked-up/entries.jsonl");
        assert_eq!(file.is_file(), kept, "{tag}");
        if !kept {
            continue;
        }
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("330 metres tall") && !saved.contains("tell me how tall"), "the page's words, not the question: {saved}");
        let before = rig.m.log.lock().unwrap().len();
        rig.say("other", "How high is the Eiffel Tower?");
        looked_up::settle();
        let first = rig.m.log.lock().unwrap()[before].clone();
        assert!(first.contains("330 metres tall") && first.contains("The app looked this message up"), "beside the message, before any tool runs: {first}");
        let sent = rig.m.log.lock().unwrap().last().unwrap().clone();
        assert!(sent.contains("330 metres tall") && sent.contains(URL) && sent.contains("2026-11-20") && sent.contains("not confirmed"), "the lookup gives it with its address, date and status: {sent}");
        assert_eq!(web.asked.lock().unwrap().len(), asked, "nothing more is asked of the web");
        // A search is answered from it once; asked again in other words, it goes to the web, whatever the first was limited to.
        let sent = rig.m.log.lock().unwrap().len();
        rig.say("third", "Look up what I need for my talk.");
        let log = rig.m.log.lock().unwrap()[sent..].join("\n");
        assert_eq!(log.matches("This was read before, so the web was not searched").count(), 2, "in the two requests after it: {log}");
        assert!(web.asked.lock().unwrap().iter().skip(asked).any(|a| a.to_string().contains("tall%20Eiffel")), "{:?}", web.asked.lock().unwrap());
        // The Looked-up pages list, and Delete.
        let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
        let list = (lightsmith_brain::find(&on, "GET", "/api/knowledge/looked-up").unwrap().handle)(&rig.brain, &Call::get("/api/knowledge/looked-up")).body;
        let id = list["entries"][0]["id"].clone();
        assert!(id.is_string(), "{list}");
        assert_eq!(rig.post("/api/knowledge/looked-up/delete", json!({ "id": id })).status, 200);
        assert!(!std::fs::read_to_string(&file).unwrap_or_default().contains("330 metres"));
    }
}
