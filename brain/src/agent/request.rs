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
    // Dec 4 2026: Qwen 4 (engine/extras.rs is_qwen4).
    if crate::engine::extras::is_qwen4(&hay) {
        return Some("qwen4");
    }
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
        // Dec 4 2026: Qwen 4's model card (no separate coding set, so coding uses the thinking one).
        "qwen4" => &[("temperature", 0.7), ("top_p", 0.8), ("top_k", 20.0), ("min_p", 0.0), ("presence_penalty", 1.5), ("repeat_penalty", 1.0)],
        "qwen4-thinking" => &[("temperature", 1.0), ("top_p", 0.95), ("top_k", 20.0), ("min_p", 0.0), ("presence_penalty", 0.0), ("repeat_penalty", 1.0)],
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
        Some("qwen4") if think != Think::Off => "qwen4-thinking",
        Some(f) => f,
        None => "",
    };
    let Some(base) = sampling_table(key) else { return Vec::new() };
    base.iter().map(|&(k, v)| (k, if tools && k == "temperature" { v.min(TOOL_TEMP) } else { v })).collect()
}

/// model-family.js thinkKwargs, the part at the top of the request: Qwen 4's reasoning_effort, also sent inside
/// chat_template_kwargs (`think_kwargs`), which is where llama-server hands it to the template.
///
/// Owner's rule (Dec 7 2026): every Qwen 4 request names its effort, because one that names none thinks at Qwen 4's
/// default (high). Planning and reviewing steps think, doing steps (tool steps, drafts, fixes, the answer) have
/// thinking off, never higher, at every Effort. A deliberate difference from Bob, whose thinkKwargs sends nothing
/// for thinking on (and xhigh for High). `body` refuses a Qwen 4 request without one (`qwen4_effort_problem`).
///
/// Dec 8 2026: Qwen 4's template takes only off, low, high and xhigh; "medium" (sent for Medium and High before)
/// makes it raise an error. A thinking step now says low: the lowest level that thinks, and under the owner's cap.
pub fn think_top(family: Option<&str>, think: Think) -> Option<&'static str> {
    if family != Some("qwen4") {
        return None;
    }
    Some(match think {
        Think::Off => "off",
        Think::Own | Think::On | Think::Medium | Think::High => "low",
    })
}

/// The reasoning_effort values a Qwen 4 request may carry (owner's rule, Dec 7 2026, in Qwen 4's own words, Dec 8):
/// never high or xhigh.
pub const QWEN4_EFFORTS: [&str; 2] = ["off", "low"];

/// What is wrong with a request body's thinking for Qwen 4, if anything: a Qwen 4 request with no reasoning_effort
/// (Qwen 4 then thinks at its default, high), one Qwen 4 doesn't take or above low, or one whose template keys
/// (`chat_template_kwargs`) say otherwise. Nothing for other brains.
pub fn qwen4_effort_problem(body: &Value) -> Option<String> {
    let model = body.get("model").and_then(Value::as_str).unwrap_or("");
    if family_of(model) != Some("qwen4") {
        return None;
    }
    let e = match body.get("reasoning_effort").and_then(Value::as_str) {
        None => return Some(format!("a Qwen 4 request ({model}) with no reasoning_effort, which would think at its default (high)")),
        Some(e) if !QWEN4_EFFORTS.contains(&e) => return Some(format!("a Qwen 4 request ({model}) with reasoning_effort {e}; only off or low are allowed")),
        Some(e) => e,
    };
    let kw = body.get("chat_template_kwargs");
    let want = json!({ "enable_thinking": e != "off", "reasoning_effort": e });
    (kw != Some(&want)).then(|| format!("a Qwen 4 request ({model}) whose chat_template_kwargs aren't {want}"))
}

/// model-family.js thinkKwargs (the chat_template_kwargs part).
///
/// Qwen 4 (Dec 8 2026): both keys, so the engine's own default (enable_thinking true) can't clash with effort off,
/// which the template answers with an error.
pub fn think_kwargs(family: Option<&str>, think: Think) -> Option<Value> {
    if family == Some("qwen4") {
        let e = think_top(family, think).unwrap_or("off");
        return Some(json!({ "enable_thinking": e != "off", "reasoning_effort": e }));
    }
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
    to_openai_keeping(messages, false)
}

/// `to_openai`, and with `reasoning` an assistant message's reasoning (`reasoning_content`, as the engine split it
/// out of the reply) goes back with it. Templates that keep past reasoning (Qwen 4 keeps it by default) then write
/// the prompt as the model wrote it, so the engine reuses its cache instead of reading the chat again.
pub fn to_openai_keeping(messages: &[Value], reasoning: bool) -> Built<Vec<Value>> {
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
            let mut a = json!({ "role": "assistant", "content": content_or_empty(m), "tool_calls": list });
            keep_reasoning(&mut a, m, reasoning);
            out.push(a);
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
            let mut o = json!({ "role": role, "content": content_or_empty(m) });
            if role == "assistant" {
                keep_reasoning(&mut o, m, reasoning);
            }
            out.push(o);
        }
    }
    Ok(out)
}

fn keep_reasoning(out: &mut Value, m: &Value, on: bool) {
    if let Some(r) = m.get("reasoning_content").and_then(Value::as_str).filter(|r| on && !r.is_empty()) {
        out["reasoning_content"] = json!(r);
    }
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
    /// Send each reply's reasoning back with it (the steady prompt, flow.rs `steady_on`).
    pub keep_reasoning: bool,
}

/// llamacpp.js post: the body, key by key.
pub fn body(ask: &Ask) -> Built<Value> {
    let mut b = Map::new();
    b.insert("model".into(), json!(ask.model));
    b.insert("messages".into(), Value::Array(to_openai_keeping(ask.messages, ask.keep_reasoning)?));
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
    if let Some(effort) = think_top(family_of(ask.model), ask.think) {
        b.insert("reasoning_effort".into(), json!(effort));
    }
    let b = Value::Object(b);
    if let Some(problem) = qwen4_effort_problem(&b) {
        return unsupported(&problem);
    }
    Ok(b)
}

#[cfg(test)]
mod qwen4_tests {
    use super::*;

    #[test]
    fn qwen4_settings_and_thinking_switch() {
        let on = sampling_for("qwen4-35b-a3b", false, Think::Own, false);
        assert!(on.contains(&("temperature", 1.0)) && on.contains(&("top_p", 0.95)) && on.contains(&("presence_penalty", 0.0)));
        let off = sampling_for("qwen4-35b-a3b", false, Think::Off, false);
        assert!(off.contains(&("temperature", 0.7)) && off.contains(&("top_p", 0.8)) && off.contains(&("presence_penalty", 1.5)));
        assert_eq!(think_kwargs(Some("qwen4"), Think::Off), Some(json!({ "enable_thinking": false, "reasoning_effort": "off" })));
        assert_eq!(think_kwargs(Some("qwen4"), Think::High), Some(json!({ "enable_thinking": true, "reasoning_effort": "low" })));
        assert_eq!(think_top(Some("qwen4"), Think::Off), Some("off"));
        assert_eq!(think_top(Some("qwen4"), Think::High), Some("low"));
        assert_eq!(think_top(Some("qwen4"), Think::Medium), Some("low"));
        assert_eq!(think_top(Some("qwen4"), Think::On), Some("low"));
        assert_eq!(think_top(Some("qwen4"), Think::Own), Some("low"));
        assert_eq!(think_top(Some("qwen3.5"), Think::Off), None);
        assert_eq!(think_kwargs(Some("qwen3.5"), Think::Off), Some(json!({ "enable_thinking": false })));
    }

    /// Every thinking setting, on every spelling of a Qwen 4 name, sends off, low or medium; a body without one, or
    /// with a higher one, is caught.
    #[test]
    fn every_qwen4_request_names_its_effort() {
        for model in ["qwen4-35b-a3b", "Qwen4 9B", "qwen_4:27b", "hf.co/x/Qwen-4-35B-A3B-GGUF:Q4_K_M"] {
            for think in [Think::Own, Think::Off, Think::On, Think::Medium, Think::High] {
                let b = body(&Ask { model, messages: &[json!({ "role": "user", "content": "hi" })], tools: &[], loaded_ctx: None, think, coding: false, keep_reasoning: false }).expect("builds");
                let e = b["reasoning_effort"].as_str().unwrap_or_else(|| panic!("{model} {think:?}: no reasoning_effort"));
                assert!(QWEN4_EFFORTS.contains(&e), "{model} {think:?}: {e}");
                assert_eq!(e == "off", think == Think::Off, "{model} {think:?}: {e}");
            }
        }
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b" })).is_some());
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b", "reasoning_effort": "xhigh" })).is_some());
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b", "reasoning_effort": "high" })).is_some());
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b", "reasoning_effort": "medium" })).is_some(), "Qwen 4's template refuses medium");
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b", "reasoning_effort": "off" })).is_some(), "no template keys: the engine's enable_thinking true clashes with off");
        assert!(qwen4_effort_problem(&json!({ "model": "qwen3.6:27b" })).is_none());
    }
}
