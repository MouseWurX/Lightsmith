// Claude's own API (anthropic-chat.js): a chat head on the user's Anthropic key asks POST {base}/messages. The turn
// builds the same body as for every other brain (request.rs); `request` turns it into a Messages request and `Reader`
// reads the reply's events. Sending, stopping and the key are remote.rs's (raw HTTP on purpose: every web call here goes
// through the one Fetch seam the tests replace, and there is no official Rust SDK in this workspace).
//
// - Later system messages (the app's notes) go as marked text in the user's turn, so the first system prompt, the tools
//   and the chat before the latest message stay the same and the service's prompt cache holds.
// - A reply's thinking is shown as it comes but never sent back.
// - Tool calls run only when the reply ended by asking for them; a declined or broken reply runs none.

use super::remote::Remote;
use super::stream::{note_written, Fail, Streamed};
use serde_json::{json, Map, Value};

pub const VERSION: &str = "2023-06-01";
/// Lets the service answer with its own recommended model when the asked one declines.
const FALLBACK: &str = "server-side-fallback-2026-07-01";
/// Text put before the app's own notes in the user's turn.
const NOTE: &str = "[Note from the app, not from the user]";

fn falls_back(model: &str) -> bool {
    ["claude-opus-5-5", "claude-opus-5-6", "claude-sonnet-5-5", "claude-sonnet-5-6"].contains(&model)
}

/// An id the service takes: letters, digits, _ and -.
fn tidy_id(id: &str) -> String {
    let s: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    if s.is_empty() {
        "call".into()
    } else {
        s
    }
}

fn text_block(t: &str) -> Value {
    json!({ "type": "text", "text": t })
}

/// A message's content as blocks: text, and pictures given as data addresses.
fn blocks(content: Option<&Value>) -> Vec<Value> {
    match content {
        Some(Value::String(s)) if !s.trim().is_empty() => vec![text_block(s)],
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| {
                if let Some(t) = p.get("text").and_then(Value::as_str) {
                    return (!t.trim().is_empty()).then(|| text_block(t));
                }
                let url = p.pointer("/image_url/url").and_then(Value::as_str)?;
                let (kind, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
                Some(json!({ "type": "image", "source": { "type": "base64", "media_type": kind, "data": data } }))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The system prompt and the messages as the service takes them: user and assistant in turns, each tool's result first
/// in the turn right after its call. Also where the last message before the latest ask is, for the cache.
fn convert(messages: &[Value]) -> (String, Vec<Value>, Option<usize>) {
    let mut system = String::new();
    let mut out: Vec<(&'static str, Vec<Value>)> = Vec::new();
    let mut before_ask = None;
    let last_ask = messages.iter().rposition(|m| m["role"] == "user");
    // The calls of the assistant's turn that have no result yet.
    let mut open: Vec<String> = Vec::new();
    fn put(out: &mut Vec<(&'static str, Vec<Value>)>, role: &'static str, b: Vec<Value>) {
        if b.is_empty() {
            return;
        }
        match out.last_mut().filter(|l| l.0 == role) {
            Some(l) => l.1.extend(b),
            None => out.push((role, b)),
        }
    }
    fn close(out: &mut Vec<(&'static str, Vec<Value>)>, open: &mut Vec<String>) {
        for id in open.drain(..) {
            result(out, json!({ "type": "tool_result", "tool_use_id": id, "content": "(no result: the step was stopped)" }));
        }
    }
    /// A result goes before any words in the turn.
    fn result(out: &mut Vec<(&'static str, Vec<Value>)>, b: Value) {
        if out.last().is_none_or(|l| l.0 != "user") {
            out.push(("user", Vec::new()));
        }
        let turn = &mut out.last_mut().expect("just added").1;
        let at = turn.iter().take_while(|x| x["type"] == "tool_result").count();
        turn.insert(at, b);
    }
    for (i, m) in messages.iter().enumerate() {
        if Some(i) == last_ask {
            // The turn this ask lands in may already hold this turn's note, so the cache mark goes one turn back.
            before_ask = out.iter().rposition(|t| t.0 == "assistant");
        }
        match m["role"].as_str().unwrap_or("") {
            "system" => {
                let t = m["content"].as_str().unwrap_or("");
                if out.is_empty() && system.is_empty() {
                    system = t.to_string();
                } else if !t.trim().is_empty() {
                    put(&mut out, "user", vec![text_block(&format!("{NOTE}\n{t}"))]);
                }
            }
            "assistant" => {
                close(&mut out, &mut open);
                let mut b = blocks(m.get("content"));
                for c in m["tool_calls"].as_array().into_iter().flatten() {
                    let id = tidy_id(c["id"].as_str().unwrap_or(""));
                    let input = match c.pointer("/function/arguments") {
                        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                        Some(v) => v.clone(),
                        None => Value::Null,
                    };
                    let input = if input.is_object() { input } else { json!({}) };
                    b.push(json!({ "type": "tool_use", "id": id, "name": c.pointer("/function/name").and_then(Value::as_str).unwrap_or("tool"), "input": input }));
                    open.push(id);
                }
                put(&mut out, "assistant", b);
            }
            "tool" => {
                let id = tidy_id(m["tool_call_id"].as_str().unwrap_or(""));
                let text = m["content"].as_str().map(str::to_string).unwrap_or_else(|| m["content"].to_string());
                match open.iter().position(|x| *x == id) {
                    Some(at) => {
                        open.remove(at);
                        result(&mut out, json!({ "type": "tool_result", "tool_use_id": id, "content": if text.is_empty() { "(empty)" } else { &text } }));
                    }
                    None => put(&mut out, "user", vec![text_block(&format!("[Result of an earlier step]\n{text}"))]),
                }
            }
            _ => put(&mut out, "user", blocks(m.get("content"))),
        }
    }
    close(&mut out, &mut open);
    if out.first().is_none_or(|t| t.0 != "user") {
        out.insert(0, ("user", vec![text_block("(start)")]));
        before_ask = before_ask.map(|i| i + 1);
    }
    if out.last().is_some_and(|t| t.0 != "user") {
        out.push(("user", vec![text_block("(Carry on.)")]));
    }
    (system, out.into_iter().map(|(role, b)| json!({ "role": role, "content": b })).collect(), before_ask)
}

/// The address after the base, the headers besides the key's, and the body.
pub fn request(body: &Value, r: &Remote) -> (&'static str, Vec<(String, String)>, Value) {
    let (system, mut messages, before_ask) = convert(body["messages"].as_array().map(Vec::as_slice).unwrap_or(&[]));
    let keep = json!({ "type": "ephemeral" });
    if let Some(b) = before_ask.and_then(|i| messages[i]["content"].as_array_mut()).and_then(|b| b.last_mut()) {
        b["cache_control"] = keep.clone();
    }
    let mut b = Map::new();
    b.insert("model".into(), json!(r.model));
    b.insert("max_tokens".into(), json!(r.extra.max_tokens.unwrap_or(32_000)));
    b.insert("stream".into(), json!(true));
    b.insert("thinking".into(), json!({ "type": "adaptive", "display": "summarized" }));
    b.insert("output_config".into(), json!({ "effort": r.extra.effort.unwrap_or("medium") }));
    b.insert("cache_control".into(), keep.clone());
    let tools: Vec<Value> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let f = &t["function"];
            let schema = f.get("parameters").filter(|p| p.is_object()).cloned().unwrap_or(json!({ "type": "object", "properties": {} }));
            json!({ "name": f["name"], "description": f["description"].as_str().unwrap_or(""), "input_schema": schema })
        })
        .collect();
    if !tools.is_empty() {
        b.insert("tools".into(), Value::Array(tools));
    }
    if !system.trim().is_empty() {
        b.insert("system".into(), json!([{ "type": "text", "text": system, "cache_control": keep }]));
    }
    b.insert("messages".into(), Value::Array(messages));
    let mut headers = vec![("anthropic-version".to_string(), VERSION.to_string())];
    if falls_back(&r.model) {
        headers.push(("anthropic-beta".into(), FALLBACK.into()));
        b.insert("fallbacks".into(), json!("default"));
    }
    ("messages", headers, Value::Object(b))
}

type Calls = Vec<(Option<String>, String, String)>;

/// Reads the reply's events, one line at a time.
#[derive(Default)]
pub struct Reader {
    /// The block being written is a tool call.
    in_call: bool,
    stop: String,
    why: String,
    usage: Map<String, Value>,
}

impl Reader {
    pub fn line(&mut self, line: &str, out: &mut Streamed, calls: &mut Calls, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str)) -> Result<(), Fail> {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        match ev["type"].as_str().unwrap_or("") {
            "message_start" => {
                self.count(&ev["message"]["usage"], out);
                if let Some(m) = ev["message"]["model"].as_str() {
                    self.usage.insert("model".into(), json!(m));
                    out.usage = Some(Value::Object(self.usage.clone()));
                }
            }
            "content_block_start" => {
                let b = &ev["content_block"];
                self.in_call = b["type"] == "tool_use";
                if self.in_call {
                    calls.push((b["id"].as_str().map(str::to_string), b["name"].as_str().unwrap_or("").to_string(), String::new()));
                } else if b["type"] == "fallback" {
                    // Another model carries on from here: calls the first one began don't count.
                    calls.clear();
                    if let Some(m) = b["to"]["model"].as_str() {
                        self.usage.insert("model".into(), json!(m));
                    }
                }
            }
            "content_block_delta" => {
                let d = &ev["delta"];
                let mut more = "";
                if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                    out.content.push_str(t);
                    on_content(t);
                    more = t;
                } else if let Some(t) = d["thinking"].as_str().filter(|t| !t.is_empty()) {
                    out.reasoning.push_str(t);
                    on_reasoning(t);
                    more = t;
                } else if let (true, Some(t), Some(c)) = (self.in_call, d["partial_json"].as_str(), calls.last_mut()) {
                    c.2.push_str(t);
                }
                if !more.is_empty() && note_written(out, more) {
                    out.looped = true;
                    out.done = true;
                    out.finish = "length".into();
                    return Err(Fail::Stopped);
                }
            }
            "content_block_stop" => self.in_call = false,
            "message_delta" => {
                self.count(&ev["usage"], out);
                if let Some(s) = ev["delta"]["stop_reason"].as_str() {
                    self.stop = s.to_string();
                }
                if let Some(s) = ev["delta"]["stop_details"]["category"].as_str() {
                    self.why = s.to_string();
                }
            }
            "message_stop" => {
                out.done = true;
                out.finish = match self.stop.as_str() {
                    "tool_use" => "tool_calls",
                    "max_tokens" | "model_context_window_exceeded" => "length",
                    _ => "stop",
                }
                .into();
                if self.stop == "refusal" {
                    return Err(Fail::Server(format!("the model declined this request{}", if self.why.is_empty() { String::new() } else { format!(" ({})", self.why) })));
                }
                if self.stop == "schema_enforcement_failed" {
                    return Err(Fail::Server("the model's tool call could not be read. Send the message again".into()));
                }
                if out.finish == "stop" {
                    calls.clear();
                }
            }
            "error" => return Err(Fail::Server(ev["error"]["message"].as_str().unwrap_or("the reply broke off").to_string())),
            _ => {}
        }
        Ok(())
    }

    /// The counts so far; a later event's counts replace the earlier ones. With a fallback, every attempt's own counts.
    fn count(&mut self, u: &Value, out: &mut Streamed) {
        for k in ["input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "iterations"] {
            if let Some(v) = u.get(k).filter(|v| !v.is_null()) {
                self.usage.insert(k.into(), v.clone());
            }
        }
        out.usage = Some(Value::Object(self.usage.clone()));
    }
}
