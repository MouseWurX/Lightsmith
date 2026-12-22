// One streamed reply from a model server that is not on this computer: a cloud brain (cloud_brains.rs) or, later, a
// Lamplight endpoint rented elsewhere (the serverless work). The chat turn builds the same body it builds for the
// local engine (request.rs); this file fits that body to the service, sends it to {base}/chat/completions with the
// key, and reads the server-sent events with the local engine's own parser (stream.rs sse_line).
//
// Rules kept here:
// - The key goes to curl on its standard input (Fetch::send_web), never on a command line, and never into a message,
//   an error or a log.
// - A connect time limit only (curl's --connect-timeout), never a limit on the whole request.
// - Nothing is sent but the chat request: no usage data, no app name or referrer headers (the owner's no-data-out
//   rule, Dec 7 2026).
// - Thinking is never at a service's maximum: a doing step asks for none (or the lowest the service has), a planning
//   or reviewing step asks for low or medium, as request.rs decided (owner's rule for Qwen 4, Dec 7 2026, applied to
//   every cloud brain).

use super::stream::{sse_line, Fail, Streamed};
use crate::outside::{Cut, Fetch};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How a service wants thinking asked for, and which of the local engine's keys it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Lamplight elsewhere (a rented endpoint): the body as built for the local engine, unchanged.
    Lamplight,
    /// DeepSeek's API: `thinking: {type: enabled|disabled}`.
    DeepSeek,
    /// Alibaba Cloud Model Studio (Qwen), OpenAI-compatible mode: `enable_thinking`, and `reasoning_effort` when on.
    Qwen,
    /// Google's Gemini API, OpenAI-compatible mode: `reasoning_effort` only.
    Gemini,
    /// MiniMax's API: always thinks; `reasoning_effort` low or medium, thinking kept out of the answer
    /// (`reasoning_split`).
    MiniMax,
    /// OpenRouter: `reasoning: {effort}` or `{enabled: false}`.
    OpenRouter,
    /// Any other server that speaks the OpenAI-style API (Together, Lambda, a hired machine's vLLM or llama.cpp, an
    /// address typed in): the thinking keys of the model's own family (rental.js chatOpenAI).
    Open,
    /// Claude's own Messages API (anthropic.rs), for a chat head.
    Anthropic,
    /// OpenAI's Responses API (responses.rs), for a chat head.
    Responses,
}

/// What a rented GPU or service (rental_run.rs) needs besides; the default for every other remote brain.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    /// A plain http address and an empty key are allowed: a hired machine's own address, or a server the user named.
    pub plain: bool,
    /// Ask for the token counts (`stream_options.include_usage`), which the cost is worked out from.
    pub usage: bool,
    /// The longest reply asked for.
    pub max_tokens: Option<u64>,
    /// How much to think, set for the whole turn (chat_heads.rs): "low", "medium" or "high". None: as the step asks.
    pub effort: Option<&'static str>,
}

/// Where one remote brain answers.
#[derive(Clone)]
pub struct Remote {
    /// The name shown in errors ("DeepSeek").
    pub name: String,
    /// The address up to and including the API version, https only (`https://api.deepseek.com/v1`).
    pub base: String,
    /// The key, sent as `Authorization: Bearer`. Never printed.
    pub key: String,
    /// The model id the service knows (`deepseek-flash`); replaces the body's `model`.
    pub model: String,
    pub style: Style,
    pub extra: Extra,
}

impl std::fmt::Debug for Remote {
    // The key is left out on purpose, so a Debug print can never show it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote").field("name", &self.name).field("base", &self.base).field("model", &self.model).field("style", &self.style).finish_non_exhaustive()
    }
}

/// How much a request built for the local engine asks the brain to think: None (a doing step), Some("low") or
/// Some("medium") (the most a paid service is asked for). Read from what request.rs wrote: Qwen 4's `reasoning_effort`
/// ("off", "low", "high", "xhigh"), or `chat_template_kwargs.enable_thinking: false` for the other families.
pub fn thinking_of(body: &Value) -> Option<&'static str> {
    match body.get("reasoning_effort").and_then(Value::as_str) {
        Some("off") => return None,
        Some("medium" | "high" | "xhigh") => return Some("medium"),
        Some(_) => return Some("low"),
        None => {}
    }
    if body.pointer("/chat_template_kwargs/enable_thinking") == Some(&Value::Bool(false)) {
        return None;
    }
    Some("low")
}

/// The body this service is sent: the model it knows, the chat, the tools, streaming, the sampling it takes, and its
/// own way of asking for thinking. Keys only the local engine reads (top_k, min_p, repeat_penalty,
/// chat_template_kwargs, the chat memory size as max_tokens) are left out.
pub fn adapt(body: &Value, r: &Remote) -> Value {
    if r.style == Style::Lamplight {
        let mut b = body.clone();
        b["model"] = json!(r.model);
        return b;
    }
    let think = thinking_of(body);
    let mut b = Map::new();
    b.insert("model".into(), json!(r.model));
    for k in ["messages", "tools"] {
        if let Some(v) = body.get(k) {
            b.insert(k.into(), v.clone());
        }
    }
    b.insert("stream".into(), json!(true));
    // Sampling: MiniMax fixes its own; Gemini takes temperature and top_p only; the rest take presence_penalty too.
    let sampling: &[&str] = match r.style {
        Style::MiniMax | Style::Anthropic | Style::Responses => &[],
        // A chat head: the service's own settings, not the ones picked for a brain on this computer.
        _ if r.extra.effort.is_some() => &[],
        Style::Gemini | Style::Open => &["temperature", "top_p"],
        _ => &["temperature", "top_p", "presence_penalty"],
    };
    for k in sampling {
        if let Some(v) = body.get(*k) {
            b.insert((*k).into(), v.clone());
        }
    }
    match r.style {
        // The last two have a request of their own (chat_told).
        Style::Lamplight | Style::Anthropic | Style::Responses => {}
        Style::Open => open_think(&mut b, body, &r.model),
        Style::DeepSeek => {
            b.insert("thinking".into(), json!({ "type": if think.is_some() { "enabled" } else { "disabled" } }));
        }
        Style::Qwen => {
            b.insert("enable_thinking".into(), json!(think.is_some()));
            if let Some(e) = think {
                b.insert("reasoning_effort".into(), json!(e));
            }
        }
        // Unproven in our lab, as we have yet to test: whether Gemini 4 takes "none"; "low" is the lowest every
        // Gemini thinking model takes.
        Style::Gemini => {
            match r.extra.effort {
                // rental.js googleThink: the thoughts are sent only when asked for, and the level then goes beside it.
                Some(e) => {
                    let mut t = json!({ "include_thoughts": true });
                    if e != "medium" {
                        t["thinking_level"] = json!(e);
                    }
                    b.insert("extra_body".into(), json!({ "google": { "thinking_config": t } }));
                }
                None => {
                    b.insert("reasoning_effort".into(), json!(think.unwrap_or("low")));
                }
            }
            signed_calls(&mut b);
        }
        Style::MiniMax => {
            b.insert("reasoning_effort".into(), json!(think.unwrap_or("low")));
            b.insert("reasoning_split".into(), json!(true));
        }
        Style::OpenRouter => {
            b.insert("reasoning".into(), match think {
                Some(e) => json!({ "effort": e, "exclude": true }),
                None => json!({ "enabled": false }),
            });
        }
    }
    if r.extra.usage {
        b.insert("stream_options".into(), json!({ "include_usage": true }));
    }
    if let Some(n) = r.extra.max_tokens {
        b.insert("max_tokens".into(), json!(n));
    }
    Value::Object(b)
}

/// Thinking for a model on an OpenAI-style server, by the model's own family (request.rs), not the local brain's the
/// body was built for. Qwen 4 always gets its reasoning_effort, never above medium.
fn open_think(b: &mut Map<String, Value>, body: &Value, model: &str) {
    use super::request::{family_of, think_kwargs, think_top, Think};
    // A GPT-OSS brain here says "no thinking" as its lowest effort.
    let low = body.pointer("/chat_template_kwargs/reasoning_effort").and_then(Value::as_str) == Some("low");
    let think = match thinking_of(body) {
        None => Think::Off,
        Some(_) if low => Think::Off,
        Some("medium") => Think::Medium,
        Some(_) => Think::On,
    };
    let family = family_of(model);
    if let Some(kw) = think_kwargs(family, think) {
        b.insert("chat_template_kwargs".into(), kw);
    }
    if let Some(e) = think_top(family, think) {
        b.insert("reasoning_effort".into(), json!(e));
    }
}

/// Gemini refuses a tool call in the history without its thought signature. A call kept without one (made by another
/// brain) gets the stand-in Google documents (rental.js chatOpenAI).
fn signed_calls(b: &mut Map<String, Value>) {
    for m in b.get_mut("messages").and_then(Value::as_array_mut).into_iter().flatten() {
        for c in m.get_mut("tool_calls").and_then(Value::as_array_mut).into_iter().flatten() {
            if c.pointer("/extra_content/google/thought_signature").is_none() {
                c["extra_content"] = json!({ "google": { "thought_signature": "skip_thought_signature_validator" } });
            }
        }
    }
}

/// Lines of an answer as they come, each handed on whole (the last one too, when it has no line end).
fn each_line(body: &mut dyn Read, stop: &AtomicBool, on_line: &mut dyn FnMut(&str) -> Result<(), Fail>) -> Result<(), Fail> {
    let mut pending: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err(Fail::Stopped);
        }
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(if stop.load(Ordering::SeqCst) { Fail::Stopped } else { Fail::Lost(format!("the connection broke ({e})")) }),
        };
        pending.extend_from_slice(&buf[..n]);
        while let Some(nl) = pending.iter().position(|&c| c == b'\n') {
            let line: Vec<u8> = pending.drain(..=nl).collect();
            on_line(String::from_utf8_lossy(&line).trim())?;
        }
    }
    if !pending.is_empty() {
        on_line(String::from_utf8_lossy(&pending).trim())?;
    }
    Ok(())
}

/// Sends `body` (built for the local engine) to the remote brain and reads the reply, handing each piece of content
/// to `on_content` as it comes. Stop is noticed within a tenth of a second and cuts the request.
pub fn chat(fetch: &dyn Fetch, r: &Remote, body: &Value, stop: &AtomicBool, on_content: &mut dyn FnMut(&str)) -> Result<Streamed, Fail> {
    chat_seen(fetch, r, body, stop, on_content, &mut |_| {})
}

/// `chat`, and each piece of the service's reasoning handed to `on_reasoning` as it comes.
pub fn chat_seen(fetch: &dyn Fetch, r: &Remote, body: &Value, stop: &AtomicBool, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str)) -> Result<Streamed, Fail> {
    chat_told(fetch, r, body, stop, on_content, on_reasoning, &mut Told::default())
}

/// What is known of a request even when its reply failed or was stopped, for its cost.
#[derive(Debug, Default)]
pub struct Told {
    /// The service took the request and began to answer.
    pub opened: bool,
    /// The last token counts it gave.
    pub usage: Option<Value>,
}

/// Gemini's thoughts, which come inside the answer (rental.js chatOpenAI): text marked `thought`, or between <thought>
/// and </thought>, is moved to the reasoning. `inside` carries over an open <thought> to the next line.
fn google_line(line: &str, inside: &mut bool) -> String {
    let Some(mut ev) = line.strip_prefix("data:").and_then(|d| serde_json::from_str::<Value>(d.trim()).ok()) else { return line.to_string() };
    let Some(d) = ev.pointer_mut("/choices/0/delta").and_then(Value::as_object_mut) else { return line.to_string() };
    let Some(text) = d.get("content").and_then(Value::as_str).map(str::to_string) else { return line.to_string() };
    let marked = d.get("extra_content").and_then(|x| x.pointer("/google/thought")) == Some(&Value::Bool(true));
    let (mut said, mut thought) = (String::new(), String::new());
    if marked {
        thought = text.replace("<thought>", "").replace("</thought>", "");
    } else {
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let mark = if *inside { "</thought>" } else { "<thought>" };
            let (part, after) = rest.split_once(mark).map_or((rest, None), |(p, a)| (p, Some(a)));
            if *inside {
                thought.push_str(part);
            } else {
                said.push_str(&part.replace("</thought>", ""));
            }
            if after.is_some() {
                *inside = !*inside;
            }
            rest = after.unwrap_or("");
        }
    }
    d.insert("content".into(), json!(said));
    if !thought.is_empty() {
        d.insert("reasoning_content".into(), json!(thought));
    }
    format!("data: {ev}")
}

/// `chat_seen`, which also says what is known of the request when it fails (`told`).
pub fn chat_told(fetch: &dyn Fetch, r: &Remote, body: &Value, stop: &AtomicBool, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str), told: &mut Told) -> Result<Streamed, Fail> {
    if !(r.base.starts_with("https://") || r.extra.plain && r.base.starts_with("http://")) {
        return Err(Fail::Server(format!("{} has an address that isn't https, so nothing was sent", r.name)));
    }
    if r.key.trim().is_empty() && !r.extra.plain {
        return Err(Fail::Server(format!("no key for {} on this computer", r.name)));
    }
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string()), ("Accept".to_string(), "text/event-stream".to_string())];
    let (path, sent) = match r.style {
        Style::Anthropic => {
            let (path, more, sent) = super::anthropic::request(body, r);
            headers.extend(more);
            headers.push(("x-api-key".into(), r.key.trim().to_string()));
            (path, sent)
        }
        Style::Responses => ("responses", super::responses::request(body, r)),
        _ => ("chat/completions", adapt(body, r)),
    };
    let url = format!("{}/{path}", r.base.trim_end_matches('/'));
    if !r.key.trim().is_empty() && r.style != Style::Anthropic {
        headers.push(("Authorization".to_string(), format!("Bearer {}", r.key.trim())));
    }
    let cut = Cut::new();
    let done = AtomicBool::new(false);
    // Stop cuts the request under way, even while the service is quiet (thinking): a watcher looks every tenth of a
    // second until the reply is read.
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) {
                    cut.cut();
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let result = (|| {
            let mut opened = fetch.send_web("POST", &url, &headers, sent.to_string().as_bytes(), &cut).map_err(|e| if stop.load(Ordering::SeqCst) { Fail::Stopped } else { Fail::Lost(format!("can't reach {} ({})", r.name, scrub(&e, &r.key))) })?;
            if opened.status != 200 {
                let mut text = String::new();
                let _ = opened.body.read_to_string(&mut text);
                return Err(Fail::Server(format!("{} returned {}: {}", r.name, opened.status, crate::js::slice(&scrub(&text, &r.key), 300))));
            }
            told.opened = true;
            let mut out = Streamed::default();
            let mut calls: Vec<(Option<String>, String, String)> = Vec::new();
            let mut claude = super::anthropic::Reader::default();
            let mut inside = false;
            let mut on_line = |line: &str| {
                match r.style {
                    Style::Anthropic => claude.line(line, &mut out, &mut calls, on_content, on_reasoning),
                    Style::Responses => super::responses::line(line, &mut out, &mut calls, on_content, on_reasoning),
                    Style::Gemini if r.extra.effort.is_some() => sse_line(&google_line(line, &mut inside), &mut out, &mut calls, on_content, on_reasoning),
                    _ => sse_line(line, &mut out, &mut calls, on_content, on_reasoning),
                }
                .map_err(|f| match f {
                    Fail::Server(w) => Fail::Server(format!("{}: {}", r.name, scrub(w.strip_prefix("llama-server: ").unwrap_or(&w), &r.key))),
                    other => other,
                })
            };
            let read = each_line(&mut *opened.body, stop, &mut on_line);
            drop(on_line);
            told.usage = out.usage.clone();
            match read {
                // Stopped for repeating itself (stream.rs repeating): kept as a reply cut at the length limit.
                Err(Fail::Stopped) if out.looped => {}
                other => other?,
            }
            // Some services leave out call ids (Gemini's OpenAI mode has at times); the chat needs one per call.
            for (i, c) in calls.iter_mut().enumerate() {
                if c.0.is_none() {
                    c.0 = Some(format!("call_{i}"));
                }
            }
            out.calls = calls;
            Ok(out)
        })();
        done.store(true, Ordering::SeqCst);
        result
    })
}

/// A service's words with the key taken out, in case an error echoes it.
fn scrub(text: &str, key: &str) -> String {
    let k = key.trim();
    if k.len() < 8 {
        return text.to_string();
    }
    text.replace(k, "[key]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::Opened;
    use std::sync::{Arc, Mutex};

    fn remote(style: Style) -> Remote {
        Remote { name: "Test".into(), base: "https://api.example.com/v1".into(), key: "sk-test-123456789".into(), model: "m-1".into(), style, extra: Extra::default() }
    }

    fn local_body(effort: Option<&str>, kwargs_off: bool) -> Value {
        let mut b = json!({ "model": "cloud:x/m-1", "messages": [{ "role": "user", "content": "hi" }], "stream": true, "max_tokens": 32768, "temperature": 0.7, "top_p": 0.8, "top_k": 20, "min_p": 0, "presence_penalty": 1.5, "repeat_penalty": 1.0 });
        if let Some(e) = effort {
            b["reasoning_effort"] = json!(e);
        }
        if kwargs_off {
            b["chat_template_kwargs"] = json!({ "enable_thinking": false });
        }
        b
    }

    #[test]
    fn thinking_is_read_from_what_the_request_builder_wrote() {
        assert_eq!(thinking_of(&local_body(Some("off"), false)), None);
        assert_eq!(thinking_of(&local_body(Some("low"), false)), Some("low"));
        assert_eq!(thinking_of(&local_body(Some("medium"), false)), Some("medium"));
        assert_eq!(thinking_of(&local_body(None, true)), None);
        assert_eq!(thinking_of(&local_body(None, false)), Some("low"));
    }

    #[test]
    fn local_only_keys_never_leave_and_thinking_is_never_at_the_maximum() {
        for style in [Style::DeepSeek, Style::Qwen, Style::Gemini, Style::MiniMax, Style::OpenRouter] {
            for (effort, off) in [(Some("off"), false), (Some("low"), false), (Some("high"), false), (Some("xhigh"), false), (None, true), (None, false)] {
                let b = adapt(&local_body(effort, off), &remote(style));
                assert_eq!(b["model"], "m-1", "{style:?}");
                for k in ["top_k", "min_p", "repeat_penalty", "chat_template_kwargs", "max_tokens"] {
                    assert!(b.get(k).is_none(), "{style:?} sent {k}");
                }
                let text = b.to_string();
                for too_much in ["\"high\"", "\"xhigh\"", "\"max\""] {
                    assert!(!text.contains(too_much), "{style:?} {effort:?} asks for {too_much}: {text}");
                }
            }
        }
        let doing = adapt(&local_body(Some("off"), false), &remote(Style::Qwen));
        assert_eq!(doing["enable_thinking"], false);
        assert!(doing.get("reasoning_effort").is_none());
        let plan = adapt(&local_body(Some("medium"), false), &remote(Style::Qwen));
        assert_eq!((plan["enable_thinking"].clone(), plan["reasoning_effort"].clone()), (json!(true), json!("medium")));
        assert_eq!(adapt(&local_body(None, true), &remote(Style::DeepSeek))["thinking"], json!({ "type": "disabled" }));
        assert_eq!(adapt(&local_body(None, true), &remote(Style::OpenRouter))["reasoning"], json!({ "enabled": false }));
        assert_eq!(adapt(&local_body(None, true), &remote(Style::MiniMax))["reasoning_effort"], "low");
    }

    #[test]
    fn lamplight_elsewhere_gets_the_body_as_built() {
        let b = local_body(Some("low"), false);
        let mut want = b.clone();
        want["model"] = json!("m-1");
        assert_eq!(adapt(&b, &remote(Style::Lamplight)), want);
    }

    #[test]
    fn a_debug_print_never_shows_the_key() {
        assert!(!format!("{:?}", remote(Style::Qwen)).contains("sk-test"));
    }

    struct FakeWeb {
        status: u16,
        answer: String,
        asked: Mutex<Vec<(String, Vec<(String, String)>, String)>>,
    }

    impl Fetch for FakeWeb {
        fn open(&self, _m: &str, _u: &str, _h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
            Err("not used".into())
        }
        fn send_web(&self, _m: &str, url: &str, headers: &[(String, String)], body: &[u8], _c: &Arc<Cut>) -> Result<Opened, String> {
            self.asked.lock().unwrap().push((url.to_string(), headers.to_vec(), String::from_utf8_lossy(body).to_string()));
            Ok(Opened { status: self.status, headers: vec![], body: Box::new(std::io::Cursor::new(self.answer.clone().into_bytes())) })
        }
    }

    #[test]
    fn a_streamed_reply_with_a_call_is_read_and_ids_are_filled() {
        let answer = [
            r#"data: {"choices":[{"delta":{"reasoning_content":"thinking..."}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"Hel"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"lo"}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"web_search","arguments":"{\"q\":"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"x\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            "data: [DONE]",
        ]
        .join("\n\n");
        let web = FakeWeb { status: 200, answer, asked: Mutex::new(vec![]) };
        let (mut shown, mut thought) = (String::new(), String::new());
        let got = chat_seen(&web, &remote(Style::Gemini), &local_body(Some("off"), false), &AtomicBool::new(false), &mut |c| shown.push_str(c), &mut |r| thought.push_str(r)).unwrap();
        assert_eq!((got.content.as_str(), shown.as_str()), ("Hello", "Hello"));
        assert_eq!((got.reasoning.as_str(), thought.as_str()), ("thinking...", "thinking..."), "reasoning is handed on apart from the answer");
        assert_eq!(got.calls, vec![(Some("call_0".into()), "web_search".into(), "{\"q\":\"x\"}".into())]);
        assert!(got.done);
        assert_eq!(got.finish, "tool_calls");
        let asked = web.asked.lock().unwrap();
        assert_eq!(asked[0].0, "https://api.example.com/v1/chat/completions");
        assert!(asked[0].1.iter().any(|(k, v)| k == "Authorization" && v == "Bearer sk-test-123456789"));
        // Nothing but the request: no app name, referrer or usage headers.
        assert_eq!(asked[0].1.len(), 3);
        assert!(!asked[0].2.contains("top_k"));
    }

    #[test]
    fn an_error_never_echoes_the_key_and_http_is_refused() {
        let web = FakeWeb { status: 401, answer: "bad key sk-test-123456789".into(), asked: Mutex::new(vec![]) };
        let e = chat(&web, &remote(Style::DeepSeek), &local_body(None, true), &AtomicBool::new(false), &mut |_| {}).unwrap_err();
        assert_eq!(e, Fail::Server("Test returned 401: bad key [key]".into()));
        let mut plain = remote(Style::DeepSeek);
        plain.base = "http://api.example.com/v1".into();
        assert!(matches!(chat(&web, &plain, &local_body(None, true), &AtomicBool::new(false), &mut |_| {}), Err(Fail::Server(_))));
        assert_eq!(web.asked.lock().unwrap().len(), 1);
    }
}
