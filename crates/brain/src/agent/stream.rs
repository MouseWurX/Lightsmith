// One streamed reply from the model server (llamacpp.js post and readStream): POST /v1/chat/completions with the body
// exactly as request.rs built it, and the server-sent events read as they come.
//
// Waiting rules (PORT.md): a connect timeout only, never a limit on the whole request. While the server is quiet, its
// /health is asked every `quiet`; a server that answers there is busy, not lost, so the reply is waited for. Only a
// server that no longer answers /health is called lost. A request is never sent twice. Stop is noticed within
// `poll`.
//
// Node differs here on purpose: it lets a brain go after a first-word limit (at least 3 minutes, sized from the
// prompt) or a quiet spell (STALL_MS) and asks again (hang-guard.js, items 14 and 208). Lightsmith keeps waiting
// while /health says the engine is alive.

use crate::engine::server::health;
use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long to wait, and how often to look.
#[derive(Debug, Clone, Copy)]
pub struct Wait {
    /// Connecting to the server (and to /health).
    pub connect: Duration,
    /// A quiet spell after which /health is asked.
    pub quiet: Duration,
    /// How often Stop is looked at while nothing comes.
    pub poll: Duration,
}

impl Default for Wait {
    fn default() -> Self {
        Wait { connect: Duration::from_secs(5), quiet: Duration::from_secs(30), poll: Duration::from_millis(100) }
    }
}

/// Why a reply didn't come.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Stopped,
    /// Nothing answers at the engine's address, or /health stopped answering while we waited.
    Lost(String),
    /// The server answered with an error (llama-server returned N: ...), or an error event in the stream.
    Server(String),
}

/// What one reply held.
#[derive(Debug, Clone, Default)]
pub struct Streamed {
    pub content: String,
    /// Each call: the engine's id (if any), the name, and the arguments as written.
    pub calls: Vec<(Option<String>, String, String)>,
    pub finish: String,
    pub done: bool,
    /// The last chunk's timings.
    pub timings: Option<Value>,
    /// The last chunk's token counts (`usage`), when the request asked for them.
    pub usage: Option<Value>,
    /// What a service sent beside a call and wants back with it (Gemini's thought signature, `extra_content`), by the
    /// call's place in `calls`.
    pub beside: Vec<(usize, Value)>,
    /// The odds of each word written, as the chunks carried them (`choices[0].logprobs.content`), when asked for.
    pub logprobs: Vec<Value>,
    /// The model's reasoning, kept apart from the answer (`delta.reasoning_content`, or `delta.reasoning` from some
    /// services). Never part of `content`.
    pub reasoning: String,
    /// Stopped here because the reply kept writing the same piece over and over (`repeating`).
    pub looped: bool,
    /// The last REPEAT_TAIL characters written (reasoning and answer) and how many came since the last check.
    tail: String,
    since: usize,
}

/// llamacpp.js (Bob's Nov 24 no-caps rule): what ends a runaway reply is the reply repeating itself, not a count. Every
/// REPEAT_EVERY characters the last REPEAT_TAIL are checked for one piece written 8 or more times running at their
/// end, 1,500 characters or more in all, and the reply is stopped there.
const REPEAT_EVERY: usize = 2000;
const REPEAT_TAIL: usize = 6000;

/// llamacpp.js repeating: the text ends with one piece of 8 to 400 characters written 8 or more times running, 1,500
/// characters or more in all (so a ruled line or a short repeated row isn't a loop).
pub fn repeating(text: &str) -> bool {
    let t: Vec<char> = text.trim_end().chars().collect();
    if text.chars().count() < 400 {
        return false;
    }
    for p in 8..=400.min(t.len() / 8) {
        let unit = &t[t.len() - p..];
        let mut k = 1;
        while (k + 1) * p <= t.len() && &t[t.len() - (k + 1) * p..t.len() - k * p] == unit {
            k += 1;
        }
        if k >= 8 && k * p >= 1500 {
            return true;
        }
    }
    false
}

/// Keeps the tail and says whether the reply has started repeating itself.
pub(crate) fn note_written(out: &mut Streamed, more: &str) -> bool {
    out.tail.push_str(more);
    let n = out.tail.chars().count();
    if n > REPEAT_TAIL {
        out.tail = out.tail.chars().skip(n - REPEAT_TAIL).collect();
    }
    out.since += more.chars().count();
    if out.since < REPEAT_EVERY {
        return false;
    }
    out.since = 0;
    repeating(&out.tail)
}

/// Sends `body` and reads the reply, handing each piece of content to `on_content` as it comes.
pub fn chat(port: u16, body: &str, wait: &Wait, stop: &AtomicBool, on_content: &mut dyn FnMut(&str)) -> Result<Streamed, Fail> {
    chat_seen(port, body, wait, stop, on_content, &mut |_| {})
}

/// `chat`, and each piece of the model's reasoning handed to `on_reasoning` as it comes (the chat's reasoning panel
/// shows it live).
pub fn chat_seen(port: u16, body: &str, wait: &Wait, stop: &AtomicBool, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str)) -> Result<Streamed, Fail> {
    let mut out = Streamed::default();
    let mut calls: Vec<(Option<String>, String, String)> = Vec::new();
    let got = events(port, "/v1/chat/completions", body, wait, stop, &mut |line| sse_line(line, &mut out, &mut calls, on_content, on_reasoning));
    // A reply stopped for repeating itself ends as one cut at the length limit, marked `looped`.
    let (status, text) = match got {
        Err(Fail::Stopped) if out.looped => (200, String::new()),
        other => other?,
    };
    if status != 200 {
        return Err(Fail::Server(format!("llama-server returned {status}: {}", crate::js::slice(&text, 300))));
    }
    out.calls = calls;
    Ok(out)
}

/// One streamed request to any of the server's paths: each line of a 200 answer goes to `on_line` as it comes (the
/// last one too, when it has no line end). Answers the status, and the body when it isn't 200. The same waiting
/// rules as `chat`: a connect timeout, never a limit on the whole request.
pub fn events(port: u16, path: &str, body: &str, wait: &Wait, stop: &AtomicBool, on_line: &mut dyn FnMut(&str) -> Result<(), Fail>) -> Result<(u16, String), Fail> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    events_to(addr, &format!("127.0.0.1:{port}"), path, body, wait, stop, &|| health(port, wait.connect).is_some(), on_line)
}

/// A model server on another computer: its address as Settings keeps it ("http://laptop:8091/v1"), split into where
/// to connect, the Host header and the path before /chat/completions. Plain http only (Tailscale or the home network
/// carry it); None for anything else.
pub fn split_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !h.ends_with(']') && h.contains(']') => (h.to_string(), p.parse().ok()?),
        Some((h, p)) if !h.contains(':') => (h.to_string(), p.parse().ok()?),
        _ => (hostport.to_string(), 80),
    };
    (!host.is_empty()).then_some((host, port, path))
}

/// `chat_seen` against a model server on another computer (an OpenAI-style door: llama-server, LM Studio, another
/// device's /v1). Quiet for a while: the server is still there when it still takes a connection.
pub fn chat_seen_at(url: &str, body: &str, wait: &Wait, stop: &AtomicBool, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str)) -> Result<Streamed, Fail> {
    use std::net::ToSocketAddrs;
    let Some((host, port, base)) = split_url(url) else { return Err(Fail::Server(format!("{url} isn't a plain http address"))) };
    let addr = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| Fail::Lost(format!("can't find {host}")))?;
    let mut out = Streamed::default();
    let mut calls: Vec<(Option<String>, String, String)> = Vec::new();
    let connect = wait.connect;
    let alive = move || TcpStream::connect_timeout(&addr, connect).is_ok();
    let got = events_to(addr, &format!("{host}:{port}"), &format!("{base}/chat/completions"), body, wait, stop, &alive, &mut |line| sse_line(line, &mut out, &mut calls, on_content, on_reasoning));
    let (status, text) = match got {
        Err(Fail::Stopped) if out.looped => (200, String::new()),
        other => other?,
    };
    if status != 200 {
        return Err(Fail::Server(format!("{host} returned {status}: {}", crate::js::slice(&text, 300))));
    }
    out.calls = calls;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn events_to(addr: SocketAddr, host: &str, path: &str, body: &str, wait: &Wait, stop: &AtomicBool, alive: &dyn Fn() -> bool, on_line: &mut dyn FnMut(&str) -> Result<(), Fail>) -> Result<(u16, String), Fail> {
    let mut s = TcpStream::connect_timeout(&addr, wait.connect).map_err(|e| Fail::Lost(format!("can't reach the engine ({e})")))?;
    let req = format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(req.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(|e| Fail::Lost(format!("the engine closed the connection ({e})")))?;
    let _ = s.set_read_timeout(Some(wait.poll));
    let mut raw: Vec<u8> = Vec::new();
    let mut head: Option<(u16, bool)> = None; // status, chunked
    let mut chunks = Dechunk::default();
    let mut text: Vec<u8> = Vec::new();
    let mut lines = String::new();
    let mut last = Instant::now();
    let mut buf = [0u8; 8192];
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err(Fail::Stopped);
        }
        let n = match s.read(&mut buf) {
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                if last.elapsed() >= wait.quiet {
                    // Quiet for a while: busy or gone? Ask /health; a server that answers there is still working.
                    if !alive() {
                        return Err(Fail::Lost("the engine stopped answering, and /health doesn't answer either".into()));
                    }
                    last = Instant::now();
                }
                continue;
            }
            Err(e) => return Err(Fail::Lost(format!("the connection broke ({e})"))),
        };
        if n == 0 {
            break;
        }
        last = Instant::now();
        let fresh: &[u8] = &buf[..n];
        let body_now: Vec<u8> = if head.is_none() {
            raw.extend_from_slice(fresh);
            let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let h = String::from_utf8_lossy(&raw[..at]).to_string();
            let status = h.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
            let chunked = h.lines().any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
            head = Some((status, chunked));
            raw[at + 4..].to_vec()
        } else {
            fresh.to_vec()
        };
        let (status, chunked) = head.unwrap();
        let plain = if chunked { chunks.feed(&body_now) } else { body_now };
        if status != 200 {
            text.extend_from_slice(&plain);
            continue;
        }
        text.extend_from_slice(&plain);
        // Whole UTF-8 only (TextDecoder with stream: true): a character cut between reads waits for its rest.
        let good = match std::str::from_utf8(&text) {
            Ok(_) => text.len(),
            Err(e) => e.valid_up_to(),
        };
        lines.push_str(std::str::from_utf8(&text[..good]).unwrap_or(""));
        text.drain(..good);
        while let Some(nl) = lines.find('\n') {
            let line = lines[..nl].trim().to_string();
            lines.drain(..=nl);
            on_line(&line)?;
        }
    }
    let Some((status, _)) = head else { return Err(Fail::Lost("the engine closed the connection before answering".into())) };
    if status != 200 {
        return Ok((status, String::from_utf8_lossy(&text).to_string()));
    }
    let rest = lines.trim().to_string();
    if !rest.is_empty() {
        on_line(&rest)?;
    }
    Ok((status, String::new()))
}

/// One line of the stream (readStream's inner loop).
pub(crate) fn sse_line(line: &str, out: &mut Streamed, calls: &mut Vec<(Option<String>, String, String)>, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str)) -> Result<(), Fail> {
    let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
    let data = data.trim();
    if data == "[DONE]" {
        out.done = true;
        return Ok(());
    }
    let Ok(ev) = serde_json::from_str::<Value>(data) else { return Ok(()) };
    if let Some(e) = ev.get("error") {
        return Err(Fail::Server(format!("llama-server: {}", e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string()))));
    }
    if let Some(t) = ev.get("timings") {
        out.timings = Some(t.clone());
    }
    if let Some(u) = ev.get("usage").filter(|u| u.is_object()) {
        out.usage = Some(u.clone());
    }
    if let Some(f) = ev.pointer("/choices/0/finish_reason").and_then(Value::as_str).filter(|f| !f.is_empty()) {
        out.finish = f.to_string();
    }
    if let Some(l) = ev.pointer("/choices/0/logprobs/content").and_then(Value::as_array) {
        out.logprobs.extend(l.iter().cloned());
    }
    let d = ev.pointer("/choices/0/delta").cloned().unwrap_or(Value::Null);
    let mut more = String::new();
    if let Some(r) = ["reasoning_content", "reasoning"].iter().find_map(|k| d.get(*k).and_then(Value::as_str)).filter(|r| !r.is_empty()) {
        out.reasoning.push_str(r);
        on_reasoning(r);
        more.push_str(r);
    }
    if let Some(c) = d.get("content").and_then(Value::as_str).filter(|c| !c.is_empty()) {
        out.content.push_str(c);
        on_content(c);
        more.push_str(c);
    }
    if !more.is_empty() && note_written(out, &more) {
        out.looped = true;
        out.done = true;
        out.finish = "length".into();
        return Err(Fail::Stopped);
    }
    for tc in d.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
        let i = tc.get("index").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(calls.len());
        while calls.len() <= i {
            calls.push((None, String::new(), String::new()));
        }
        if let Some(x) = tc.get("extra_content").filter(|x| x.is_object()) {
            out.beside.push((i, x.clone()));
        }
        let c = &mut calls[i];
        if let Some(id) = tc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            if c.0.is_none() {
                c.0 = Some(id.to_string());
            }
        }
        if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str) {
            c.1.push_str(n);
        }
        if let Some(a) = tc.pointer("/function/arguments").and_then(Value::as_str) {
            c.2.push_str(a);
        }
    }
    Ok(())
}

/// Transfer-Encoding: chunked, read as it comes.
#[derive(Default)]
struct Dechunk {
    buf: Vec<u8>,
    /// Bytes left in the chunk being read; None while a size line is awaited.
    left: Option<usize>,
    ended: bool,
}

impl Dechunk {
    fn feed(&mut self, more: &[u8]) -> Vec<u8> {
        self.buf.extend_from_slice(more);
        let mut out = Vec::new();
        loop {
            if self.ended {
                self.buf.clear();
                return out;
            }
            match self.left {
                None => {
                    let Some(at) = self.buf.windows(2).position(|w| w == b"\r\n") else { return out };
                    let line = String::from_utf8_lossy(&self.buf[..at]).to_string();
                    self.buf.drain(..at + 2);
                    let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
                    if size == 0 {
                        self.ended = true;
                    } else {
                        self.left = Some(size);
                    }
                }
                Some(n) => {
                    if self.buf.len() < n + 2 {
                        if self.buf.len() >= n {
                            out.extend(self.buf.drain(..n));
                            self.left = Some(0);
                            // the CRLF after it comes in the next read
                        } else {
                            let k = self.buf.len();
                            out.extend(self.buf.drain(..k));
                            self.left = Some(n - k);
                        }
                        if self.left == Some(0) && self.buf.len() >= 2 {
                            self.buf.drain(..2);
                            self.left = None;
                            continue;
                        }
                        return out;
                    }
                    out.extend(self.buf.drain(..n));
                    self.buf.drain(..2);
                    self.left = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_server_on_another_computer_answers_over_plain_http() {
        use super::*;
        assert_eq!(split_url("http://laptop:8091/v1"), Some(("laptop".into(), 8091, "/v1".into())));
        assert_eq!(split_url("http://10.0.0.2/v1/"), Some(("10.0.0.2".into(), 80, "/v1".into())));
        assert_eq!(split_url("https://laptop/v1"), None);
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut b = [0u8; 4096];
            while !String::from_utf8_lossy(&got).contains("\"stream\"") {
                let n = c.read(&mut b).unwrap();
                got.extend_from_slice(&b[..n]);
            }
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Looks right.\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{sse}").as_bytes()).unwrap();
            String::from_utf8_lossy(&got).to_string()
        });
        let mut words = String::new();
        let r = chat_seen_at(&format!("http://127.0.0.1:{port}/v1"), "{\"model\":\"r\",\"stream\":true}", &Wait::default(), &AtomicBool::new(false), &mut |t| words.push_str(t), &mut |_| {}).unwrap();
        let asked = t.join().unwrap();
        assert!(asked.starts_with("POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:"), "{asked}");
        assert_eq!((r.content.as_str(), words.as_str(), r.done), ("Looks right.", "Looks right.", true));
    }

    use super::Dechunk;

    /// Bob's Nov 24 rule: a reply that writes one piece 8+ times running, 1,500+ characters, is stopped there and
    /// marked; a ruled line or a short repeated row isn't a loop.
    #[test]
    fn a_reply_repeating_itself_is_stopped_and_marked() {
        use super::{repeating, sse_line, Fail, Streamed};
        let piece = "notice_board is the tool I need now. ";
        assert!(repeating(&format!("Some start. {}", piece.repeat(60))));
        assert!(!repeating(&format!("{}\n{}", "x".repeat(500), "-".repeat(200))), "a ruled line is under 1,500 characters");
        assert!(!repeating(&format!("start {}", "| a | b |\n".repeat(20))), "a short table is under 1,500 characters");
        let mut out = Streamed::default();
        let mut calls = Vec::new();
        let mut stopped = false;
        for _ in 0..400 {
            let line = format!("data: {}", serde_json::json!({ "choices": [{ "delta": { "content": piece } }] }));
            if let Err(Fail::Stopped) = sse_line(&line, &mut out, &mut calls, &mut |_| {}, &mut |_| {}) {
                stopped = true;
                break;
            }
        }
        assert!(stopped && out.looped && out.done && out.finish == "length");
        assert!(out.content.len() < 6000, "stopped soon after it started repeating: {}", out.content.len());
    }

    #[test]
    fn chunks_split_anywhere_read_whole() {
        let wire = b"5\r\nhello\r\n7\r\n, world\r\n0\r\n\r\n";
        for cut in 0..wire.len() {
            let mut d = Dechunk::default();
            let mut got = d.feed(&wire[..cut]);
            got.extend(d.feed(&wire[cut..]));
            assert_eq!(String::from_utf8(got).unwrap(), "hello, world", "cut at {cut}");
        }
    }
}
