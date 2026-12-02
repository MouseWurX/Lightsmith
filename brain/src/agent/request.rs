// One /v1/chat/completions body, as llamacpp.js post writes it: the model, the messages in the OpenAI shape
// (LlamaCpp.toOpenAI), the tools (only when there are any), stream, the reply limit (the chat memory the brain was
// loaded with, when Bob passed one), the family's sampling (model-family.js samplingFor) and its thinking switch
// (thinkKwargs). Keys in Node's order; whole numbers written as JS writes them (1, not 1.0).

use super::{unsupported, Built};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// The thinking setting of one request (Node's `think`): undefined (the brain's own), false, true, 'medium', 'high'.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Think {
    Own,
    Off,
    On,
    Medium,
    High,
}

/// model-family.js familyOf, from the brain's name. Node reads the brain file's architecture and name first; this
/// slice doesn't read the file yet, so a brain whose file says another family than its name is not covered (MAP.md).
pub fn family_of(model: &str) -> Option<&'static str> {
    static R: OnceLock<[Regex; 6]> = OnceLock::new();
    let r = R.get_or_init(|| {
        [
            Regex::new(r"gemma[-_ ]?4").unwrap(),
            Regex::new(r"gpt[-_ ]?oss").unwrap(),
            Regex::new(r"qwen[-_ ]?3[-_ ]?coder|qwen3moe.*coder|coder.*qwen3").unwrap(),
            Regex::new(r"qwen[-_ ]?3\.[5-9]").unwrap(),
            Regex::new(r"qwen[-_ ]?3(?-u:\b)|qwen3[-_:]").unwrap(),
            Regex::new(r"qwen[-_ ]?2\.5").unwrap(),
        ]
    });
    // `${arch} ${name} ${model}` with no file metadata; JS toLowerCase on the name.
    let hay = format!("  {}", model.to_lowercase());
    ["gemma4", "gpt-oss", "qwen3-coder", "qwen3.5", "qwen3", "qwen2.5"].into_iter().zip(r.iter()).find(|(_, re)| re.is_match(&hay)).map(|(f, _)| f)
}

type Preset = &'static [(&'static str, f64)];

fn sampling_table(key: &str) -> Option<Preset> {
    Some(match key {
        "gemma4" => &[("temperature", 1.0), ("top_p", 0.95), ("top_k", 64.0), ("min_p", 0.0)],
        "gpt-oss" => &[("temperature", 1.0), ("top_p", 1.0), ("top_k", 0.0), ("min_p", 0.0)],
        "qwen3" => &[("temperature", 0.7), ("top_p", 0.8), ("top_k", 20.0), ("min_p", 0.0)],
        "qwen3-thinking" => &[("temperature", 0.6), ("top_p", 0.95), ("top_k", 20.0), ("min_p", 0.0)],
        "qwen3-coder" => &[("temperature", 0.7), ("top_p", 0.8), ("top_k", 20.0), ("min_p", 0.0), ("repeat_penalty", 1.05)],
        "qwen3.5" => &[("temperature", 0.7), ("top_p", 0.8), ("top_k", 20.0), ("min_p", 0.0), ("presence_penalty", 1.5), ("repeat_penalty", 1.0)],
        "qwen3.5-thinking" => &[("temperature", 1.0), ("top_p", 0.95), ("top_k", 20.0), ("min_p", 0.0), ("presence_penalty", 0.0), ("repeat_penalty", 1.0)],
        "qwen3.5-thinking-coding" => &[("temperature", 0.6), ("top_p", 0.95), ("top_k", 20.0), ("min_p", 0.0), ("presence_penalty", 0.0), ("repeat_penalty", 1.0)],
        "qwen2.5" => &[("temperature", 0.7), ("top_p", 0.8), ("top_k", 20.0), ("min_p", 0.0), ("repeat_penalty", 1.05)],
        _ => return None,
    })
}

/// model-family.js TOOL_TEMP: the temperature cap on a step that offers tools.
const TOOL_TEMP: f64 = 0.6;

/// samplingFor with no sampling or presets set by hand (check_settings refuses those).
pub fn sampling_for(model: &str, tools: bool, think: Think, coding: bool) -> Vec<(&'static str, f64)> {
    let fam = family_of(model);
    let key = match fam {
        Some("qwen3") if think != Think::Off && !model.to_lowercase().contains("instruct") => "qwen3-thinking",
        Some("qwen3.5") => match (think, coding) {
            (Think::Off, _) => "qwen3.5",
            (_, true) => "qwen3.5-thinking-coding",
            _ => "qwen3.5-thinking",
        },
        Some(f) => f,
        None => "",
    };
    let Some(base) = sampling_table(key) else { return Vec::new() };
    base.iter().map(|&(k, v)| (k, if tools && k == "temperature" { v.min(TOOL_TEMP) } else { v })).collect()
}

/// model-family.js thinkKwargs.
pub fn think_kwargs(family: Option<&str>, think: Think) -> Option<Value> {
    if family == Some("gpt-oss") {
        return match think {
            Think::Off => Some(json!({ "reasoning_effort": "low" })),
            Think::High => Some(json!({ "reasoning_effort": "high" })),
            _ => None,
        };
    }
    (think == Think::Off).then(|| json!({ "enable_thinking": false }))
}

/// A number as JSON.stringify writes it: whole numbers without a fraction.
pub fn js_number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9.0e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// LlamaCpp.toOpenAI: Bob's messages (Ollama's shape, arguments as objects) in the OpenAI shape. Each call keeps its
/// id; a result goes with the call whose id it names (or, for older chats, the first open call of its tool's name).
pub fn to_openai(messages: &[Value]) -> Built<Vec<Value>> {
    let mut out = Vec::with_capacity(messages.len());
    let mut pending: Vec<(String, Value)> = Vec::new();
    let mut n = 0;
    let s = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    for m in messages {
        let role = m.get("role").cloned().unwrap_or(Value::Null);
        let calls = m.get("tool_calls").and_then(Value::as_array).filter(|a| !a.is_empty());
        if let Some(calls) = calls.filter(|_| role == "assistant") {
            pending = calls
                .iter()
                .map(|c| {
                    let id = s(c.get("id")).unwrap_or_else(|| {
                        n += 1;
                        format!("call_{n}")
                    });
                    (id, c.pointer("/function/name").cloned().unwrap_or(Value::Null))
                })
                .collect();
            let mut list = Vec::new();
            for (i, c) in calls.iter().enumerate() {
                let mut call = Map::new();
                call.insert("id".into(), json!(pending[i].0));
                call.insert("type".into(), json!("function"));
                if let Some(x) = c.get("extra_content").filter(|x| x.is_object()) {
                    call.insert("extra_content".into(), x.clone());
                }
                let mut f = Map::new();
                if let Some(name) = c.pointer("/function/name") {
                    f.insert("name".into(), name.clone());
                }
                let args = match c.pointer("/function/arguments") {
                    Some(Value::String(a)) => a.clone(),
                    Some(a) if super::truthy(Some(a)) => serde_json::to_string(a).expect("arguments serialize"),
                    _ => "{}".into(),
                };
                f.insert("arguments".into(), json!(args));
                call.insert("function".into(), Value::Object(f));
                list.push(Value::Object(call));
            }
            out.push(json!({ "role": "assistant", "content": content_or_empty(m), "tool_calls": list }));
        } else if role == "tool" {
            let id_named = s(m.get("tool_call_id"));
            let mut i = id_named.as_ref().and_then(|id| pending.iter().position(|p| &p.0 == id));
            if i.is_none() {
                i = pending.iter().position(|p| Some(&p.1) == m.get("tool_name") || (p.1.is_null() && m.get("tool_name").is_none()));
            }
            let id = match i {
                Some(i) => pending.remove(i).0,
                None => id_named.unwrap_or_else(|| {
                    n += 1;
                    format!("call_{n}")
                }),
            };
            let mut t = Map::new();
            t.insert("role".into(), json!("tool"));
            t.insert("tool_call_id".into(), json!(id));
            // `content: m.content`: undefined is left out, as JSON.stringify does.
            if let Some(c) = m.get("content") {
                t.insert("content".into(), c.clone());
            }
            out.push(Value::Object(t));
        } else {
            if m.get("images").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
                return unsupported("pictures sent to the brain");
            }
            out.push(json!({ "role": role, "content": content_or_empty(m) }));
        }
    }
    Ok(out)
}

/// `m.content || ''`.
fn content_or_empty(m: &Value) -> Value {
    match m.get("content") {
        Some(c) if super::truthy(Some(c)) => c.clone(),
        _ => json!(""),
    }
}

/// What one request asks for.
pub struct Ask<'a> {
    pub model: &'a str,
    pub messages: &'a [Value],
    pub tools: &'a [Value],
    /// The chat memory the brain was loaded with, when Bob passed one (engine.currentCtx for this brain).
    pub loaded_ctx: Option<u64>,
    pub think: Think,
    /// Qwen's coding preset (the Tinker copy).
    pub coding: bool,
}

/// llamacpp.js post: the body, key by key.
pub fn body(ask: &Ask) -> Built<Value> {
    let mut b = Map::new();
    b.insert("model".into(), json!(ask.model));
    b.insert("messages".into(), Value::Array(to_openai(ask.messages)?));
    if !ask.tools.is_empty() {
        b.insert("tools".into(), Value::Array(ask.tools.iter().map(super::tools::tidy_schema).collect()));
    }
    b.insert("stream".into(), json!(true));
    if let Some(ctx) = ask.loaded_ctx.filter(|c| *c > 0) {
        b.insert("max_tokens".into(), json!(ctx));
    }
    for (k, v) in sampling_for(ask.model, !ask.tools.is_empty(), ask.think, ask.coding) {
        b.insert(k.into(), js_number(v));
    }
    if let Some(kw) = think_kwargs(family_of(ask.model), ask.think) {
        b.insert("chat_template_kwargs".into(), kw);
    }
    Ok(Value::Object(b))
}
