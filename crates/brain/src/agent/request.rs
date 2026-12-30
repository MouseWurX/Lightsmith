// One /v1/chat/completions body, as llamacpp.js post writes it: the model, the messages in the OpenAI shape
// (LlamaCpp.toOpenAI), the tools (only when there are any), stream, the reply limit (the chat memory the brain was
// loaded with, when Bob passed one), the family's sampling (model-family.js samplingFor) and its thinking switch
// (thinkKwargs). Keys in Node's order; whole numbers written as JS writes them (1, not 1.0).

use super::{unsupported, Built};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// The thinking setting of one request (Node's `think`): undefined (the brain's own), false, true, 'low', 'medium',
/// 'high', 'xhigh'. Each step of an Effort level asks for its own (flow.rs `effort_think`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Think {
    Own,
    Off,
    On,
    Low,
    Medium,
    High,
    XHigh,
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

/// samplingFor with the sampling set by hand: the Qwen3.6 presets from Settings (qwenPresets, when switched on), then
/// the config file's llamacpp.sampling by family and by brain. `false` there sends none; keys set by hand go over the
/// family's recommended ones. The temperature is cooled to the tool cap (llamacpp.toolTemp) when tools are offered,
/// unless the preset picked by hand set one.
pub fn sampling_with(lc: Option<&Value>, presets: Option<&Value>, model: &str, tools: bool, think: Think, coding: bool) -> Vec<(String, Value)> {
    let lc = lc.filter(|l| l.is_object());
    if lc.and_then(|l| l.get("sampling")) == Some(&Value::Bool(false)) {
        return Vec::new();
    }
    let fam = family_of(model).unwrap_or("");
    // model-family.js presetFor: no thinking = quick, thinking on a coding copy = coding, other thinking = thinking.
    let preset = (fam == "qwen3.5").then(|| if think == Think::Off { "quick" } else if coding { "coding" } else { "thinking" });
    let clean = presets.map(|p| crate::config::clean_presets(Some(p)));
    let mine: Option<&Value> = match (preset, &clean) {
        (Some(id), Some(c)) if c.get("on") == Some(&Value::Bool(true)) => c.get(id),
        _ => None,
    };
    if lc.is_none() && mine.is_none() {
        return sampling_for(model, tools, think, coding).into_iter().map(|(k, v)| (k.to_string(), js_number(v))).collect();
    }
    let mut base: Vec<(String, Value)> = sampling_for(model, false, think, coding).into_iter().map(|(k, v)| (k.to_string(), js_number(v))).collect();
    let by_hand = [mine, lc.and_then(|l| l.pointer("/sampling")).and_then(|s| s.get(fam)), lc.and_then(|l| l.pointer("/sampling")).and_then(|s| s.get(model))];
    for own in by_hand.into_iter().flatten() {
        for (k, v) in own.as_object().into_iter().flatten() {
            match base.iter_mut().find(|(b, _)| b == k) {
                Some(slot) => slot.1 = v.clone(),
                None => base.push((k.clone(), v.clone())),
            }
        }
    }
    let picked_temp = mine.and_then(|m| m.get("temperature")).is_some();
    if tools && !picked_temp {
        let cap = lc.and_then(|l| l.get("toolTemp")).and_then(Value::as_f64).unwrap_or(TOOL_TEMP);
        if let Some(slot) = base.iter_mut().find(|(k, _)| k == "temperature") {
            if let Some(t) = slot.1.as_f64() {
                slot.1 = js_number(t.min(cap));
            }
        }
    }
    base
}

/// samplingFor with no sampling set by hand.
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

/// model-family.js thinkKwargs, the part at the top of the request: Qwen 4 reads reasoning_effort there (inside
/// chat_template_kwargs alone the engine answers HTTP 500).
///
/// Every Qwen 4 request names its effort (owner, Dec 7 2026): one that names none thinks at its template's own level, high. How much
/// each step thinks is the Effort table (flow.rs `effort_think`; owner, Dec 14 2026). Qwen 4's template knows off, low,
/// high and xhigh only, so a caller's own setting, "on" and "medium" go as low. `body` refuses a Qwen 4 request without
/// one (`qwen4_effort_problem`).
pub fn think_top(family: Option<&str>, think: Think) -> Option<&'static str> {
    if family != Some("qwen4") {
        return None;
    }
    Some(match think {
        Think::Off => "off",
        Think::Own | Think::On | Think::Low | Think::Medium => "low",
        Think::High => "high",
        Think::XHigh => "xhigh",
    })
}

/// The reasoning_effort values a Qwen 4 request may carry: the ones its chat template knows. None is never sent.
pub const QWEN4_EFFORTS: [&str; 4] = ["off", "low", "high", "xhigh"];

/// What is wrong with a request body's thinking for Qwen 4, if anything: a Qwen 4 request with no reasoning_effort
/// (Qwen 4 then thinks high) or one its template doesn't know. Nothing for other brains.
pub fn qwen4_effort_problem(body: &Value) -> Option<String> {
    let model = body.get("model").and_then(Value::as_str).unwrap_or("");
    if family_of(model) != Some("qwen4") {
        return None;
    }
    match body.get("reasoning_effort").and_then(Value::as_str) {
        None => Some(format!("a Qwen 4 request ({model}) with no reasoning_effort, which would think high whatever the step")),
        Some(e) if !QWEN4_EFFORTS.contains(&e) => Some(format!("a Qwen 4 request ({model}) with reasoning_effort {e}; only off, low, high or xhigh are allowed")),
        Some(_) => None,
    }
}

/// model-family.js thinkKwargs (the chat_template_kwargs part).
pub fn think_kwargs(family: Option<&str>, think: Think) -> Option<Value> {
    if family == Some("qwen4") {
        return None;
    }
    if family == Some("gpt-oss") {
        return match think {
            Think::Off | Think::Low => Some(json!({ "reasoning_effort": "low" })),
            Think::High | Think::XHigh => Some(json!({ "reasoning_effort": "high" })),
            _ => None,
        };
    }
    (think == Think::Off).then(|| json!({ "enable_thinking": false }))
}

/// A built request with thinking switched off (llamacpp.js chatOnce: thinking that went round in circles is asked
/// again with thinking off), the same keys `body` sends for Think::Off.
pub fn think_off(body: &Value) -> Value {
    let mut b = body.clone();
    let family = family_of(b.get("model").and_then(Value::as_str).unwrap_or(""));
    if let Some(o) = b.as_object_mut() {
        o.remove("chat_template_kwargs");
        o.remove("reasoning_effort");
        if let Some(kw) = think_kwargs(family, Think::Off) {
            o.insert("chat_template_kwargs".into(), kw);
        }
        if let Some(e) = think_top(family, Think::Off) {
            o.insert("reasoning_effort".into(), json!(e));
        }
    }
    b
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
pub fn to_openai(messages: &[Value], think_back: Option<usize>) -> Built<Vec<Value>> {
    let mut out = Vec::with_capacity(messages.len());
    let kept = thinking_kept(messages, think_back);
    let mut pending: Vec<(String, Value)> = Vec::new();
    let mut n = 0;
    let s = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    for (at, m) in messages.iter().enumerate() {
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
            if let Some(r) = kept.get(&at) {
                a["reasoning_content"] = json!(r);
            }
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
            // Pictures go as OpenAI image parts (the engine needs the brain's picture reader, mmproj, for these).
            match m.get("images").and_then(Value::as_array).filter(|a| !a.is_empty()) {
                Some(pics) => {
                    let mut parts = vec![json!({ "type": "text", "text": content_or_empty(m) })];
                    for b in pics {
                        let b = crate::js::string(Some(b));
                        let ty = if b.starts_with("iVBOR") { "png" } else if b.starts_with("/9j") { "jpeg" } else { "webp" };
                        parts.push(json!({ "type": "image_url", "image_url": { "url": format!("data:image/{ty};base64,{b}") } }));
                    }
                    out.push(json!({ "role": role, "content": parts }));
                }
                None => {
                    let mut o = json!({ "role": role, "content": content_or_empty(m) });
                    if let Some(r) = kept.get(&at) {
                        o["reasoning_content"] = json!(r);
                    }
                    out.push(o)
                }
            }
        }
    }
    Ok(out)
}

/// Models handoff 202 (Dec 30 2026): Qwen 4's template writes an empty think block for an earlier reply that comes
/// back without its reasoning, and the model copies that and stops thinking (Unsloth: thinking skipped on 42% of turns
/// with it removed, 16% with it kept). So within the current job (the replies after the person's last message) each
/// reply goes back with the reasoning it was written with, which also keeps the prompt the engine already read the same.
/// Earlier jobs go without, as the template leaves them. `budget` is how many characters of reasoning may go back in
/// all: the newest replies keep theirs first.
///
/// The reasoning one reply carries, by its place in `messages`.
fn thinking_kept(messages: &[Value], budget: Option<usize>) -> std::collections::HashMap<usize, String> {
    let mut kept = std::collections::HashMap::new();
    let Some(mut left) = budget else { return kept };
    let job = messages.iter().rposition(|m| m.get("role").and_then(Value::as_str) == Some("user")).map_or(0, |i| i + 1);
    for at in (job..messages.len()).rev() {
        let m = &messages[at];
        let Some(r) = m.get("reasoning_content").and_then(Value::as_str).filter(|r| !r.trim().is_empty()) else { continue };
        if m.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let n = r.chars().count();
        if n > left {
            break;
        }
        left -= n;
        kept.insert(at, r.to_string());
    }
    kept
}

/// How much reasoning goes back with a request (`thinking_kept`): Qwen 4 on this computer's engine only, up to about a
/// quarter of the chat memory (four characters a token, so one character for each token loaded), or 32,000
/// characters when the memory isn't known. A cloud Qwen 4 gets none: unproven in our lab, as we have yet to test.
/// `llamacpp.thinkBack: false` in the config sends none, for the comparison Models asked for (docs/think-back-trial.md).
pub fn think_back(model: &str, loaded_ctx: Option<u64>, lc: Option<&Value>) -> Option<usize> {
    if family_of(model) != Some("qwen4") || model.starts_with("cloud:") || lc.and_then(|l| l.get("thinkBack")) == Some(&Value::Bool(false)) {
        return None;
    }
    Some(loaded_ctx.filter(|c| *c > 0).map_or(32_000, |c| c as usize))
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
    /// The engine serves one chat at a time (llamacpp.parallel is 1, the default): every request goes to slot 0, so
    /// the prompt cache it holds is the one reused (Bob PR 489, see one_slot).
    pub one_slot: bool,
    /// The config's llamacpp block, for sampling and a test seed set by hand.
    pub lc: Option<&'a Value>,
    /// The config's qwenPresets ("Qwen word settings": the three Qwen3.6 presets picked by hand, used when `on`).
    pub presets: Option<&'a Value>,
}

/// Bob PR 489 (Milestone 6, llamacpp.js post): `id_slot: 0` while the engine runs one slot (llamacpp.parallel 1, the
/// default; the engine launcher starts it with -np 1).
pub fn one_slot(cfg: &Value) -> bool {
    match cfg.pointer("/llamacpp/parallel") {
        None | Some(Value::Null) => true,
        v => crate::js::number(v) == 1.0,
    }
}

/// system-notes.js MID_SYSTEM_REFUSED: the engine's error when a chat template takes a system message only first.
pub fn mid_system_refused(why: &str) -> bool {
    // The engine's error comes cut short ("...must be at the beginnin..."), so the start of the sentence is enough.
    super::jsre::test(r"system message must be at|system message.{0,40}(only|first|begin)", "i", why)
}

/// system-notes.js foldSystem, on the request's messages: system messages before anything else are joined into the
/// first; a later one becomes a user note ("[Note from the system] ..."), joined to a plain user message beside it so
/// the roles still take turns. (Bob writes "Bob's own system".)
pub fn fold_system(messages: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen_other = false;
    let text = |m: &Value| m.get("content").and_then(Value::as_str).unwrap_or("").to_string();
    for m in messages {
        if m["role"] == "system" && !seen_other {
            if out.first().is_some_and(|f| f["role"] == "system") {
                let joined = format!("{}\n\n{}", text(&out[0]), text(m));
                out[0]["content"] = json!(joined.trim());
            } else {
                out.push(m.clone());
            }
            continue;
        }
        seen_other = true;
        let msg = if m["role"] == "system" { json!({ "role": "user", "content": format!("[Note from the system] {}", text(m)) }) } else { m.clone() };
        let plain = |x: &Value| x["role"] == "user" && x.get("content").is_some_and(Value::is_string);
        match out.last_mut() {
            Some(prev) if plain(prev) && plain(&msg) => {
                let joined = format!("{}\n\n{}", text(prev), text(&msg));
                prev["content"] = json!(joined);
            }
            _ => out.push(msg),
        }
    }
    out
}

/// How the turn note opens (prompt.rs turn_note).
pub const TURN_NOTE_START: &str = "Current date and time for ";

/// The line that closes the turn note inside a message.
pub const TURN_NOTE_END: &str = "\n[End of note. The user's message follows.]";

/// The user's words (or text a fact quotes) with the turn note's own opening and closing marked as quoted, so pasted
/// text can't pass for the app's note or end it early. Everything else stays letter for letter.
fn quote_marks(text: &str) -> String {
    let low = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (i, _) in low.match_indices('[') {
        if ["[note from the system", "[end of note"].iter().any(|m| low[i..].starts_with(m)) {
            out.push_str(&text[from..=i]);
            out.push_str("quoted: ");
            from = i + 1;
        }
    }
    out.push_str(&text[from..]);
    out
}

/// The turn note moves into the message it stands before, on the way to the engine. As its own system message it is
/// gone from that place on the next question, so the chat changes before the last user message. Models that can only
/// go back to the start of a user message or about one reading step (DeepSeek V4.1, Qwen 4) then read up to 2,048
/// tokens again. Inside the message, everything before it stays the same. Any other system message stays where it is.
pub fn note_in_message(messages: &mut Vec<Value>) {
    // Every message from the user, old ones too, so each reads the same on every question.
    for m in messages.iter_mut().filter(|m| m["role"] == "user") {
        match &mut m["content"] {
            Value::String(text) => *text = quote_marks(text),
            Value::Array(parts) => {
                for p in parts {
                    if let Some(text) = p["text"].as_str().map(quote_marks) {
                        p["text"] = json!(text);
                    }
                }
            }
            _ => {}
        }
    }
    // Earlier messages keep theirs (flow.rs puts them back), so each goes in as it did on its own question.
    for at in (1..messages.len()).rev() {
        let before = &messages[at - 1];
        let Some(note) = before["content"].as_str().filter(|c| messages[at]["role"] == "user" && before["role"] == "system" && c.starts_with(TURN_NOTE_START)) else { continue };
        let note = format!("[Note from the system]\n{}{TURN_NOTE_END}", quote_marks(note));
        match &mut messages[at]["content"] {
            Value::String(text) => *text = format!("{note}\n\n{text}"),
            Value::Array(parts) => parts.insert(0, json!({ "type": "text", "text": note })),
            _ => continue,
        }
        messages.remove(at - 1);
    }
}

/// llamacpp.js post: the body, key by key.
pub fn body(ask: &Ask) -> Built<Value> {
    let mut b = Map::new();
    b.insert("model".into(), json!(ask.model));
    b.insert("messages".into(), Value::Array(to_openai(ask.messages, think_back(ask.model, ask.loaded_ctx, ask.lc))?));
    if !ask.tools.is_empty() {
        b.insert("tools".into(), Value::Array(ask.tools.iter().map(super::tools::tidy_schema).collect()));
    }
    b.insert("stream".into(), json!(true));
    // Bob PR 489 (Milestone 6): the engine keeps and reuses the prompt it already read (cache_prompt), in the one slot
    // it has. With the tools frozen in order and the prompt's start kept the same, only the new turn is read again.
    b.insert("cache_prompt".into(), json!(true));
    if ask.one_slot {
        b.insert("id_slot".into(), json!(0));
    }
    if let Some(ctx) = ask.loaded_ctx.filter(|c| *c > 0) {
        b.insert("max_tokens".into(), json!(ctx));
    }
    for (k, v) in sampling_with(ask.lc, ask.presets, ask.model, !ask.tools.is_empty(), ask.think, ask.coding) {
        b.insert(k, v);
    }
    // Nov 24: llamacpp.testSeed in the config file, for test runs that must repeat: a fixed seed, no randomness.
    if let Some(seed) = ask.lc.and_then(|l| l.get("testSeed")).and_then(Value::as_i64) {
        b.insert("seed".into(), json!(seed));
        b.insert("temperature".into(), json!(0));
        b.insert("top_k".into(), json!(1));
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
        assert_eq!(think_kwargs(Some("qwen4"), Think::Off), None);
        assert_eq!(think_top(Some("qwen4"), Think::Off), Some("off"));
        assert_eq!(think_top(Some("qwen4"), Think::XHigh), Some("xhigh"));
        assert_eq!(think_top(Some("qwen4"), Think::High), Some("high"));
        assert_eq!(think_top(Some("qwen4"), Think::Medium), Some("low"));
        assert_eq!(think_top(Some("qwen4"), Think::Low), Some("low"));
        assert_eq!(think_top(Some("qwen4"), Think::On), Some("low"));
        assert_eq!(think_top(Some("qwen4"), Think::Own), Some("low"));
        assert_eq!(think_top(Some("qwen3.5"), Think::Off), None);
        assert_eq!(think_kwargs(Some("qwen3.5"), Think::Off), Some(json!({ "enable_thinking": false })));
    }

    /// Every thinking setting, on every spelling of a Qwen 4 name, sends one its template knows; a body without
    /// one, or with another, is caught.
    #[test]
    fn every_qwen4_request_names_its_effort() {
        for model in ["qwen4-35b-a3b", "Qwen4 9B", "qwen_4:27b", "hf.co/x/Qwen-4-35B-A3B-GGUF:Q4_K_M"] {
            for think in [Think::Own, Think::Off, Think::On, Think::Low, Think::Medium, Think::High, Think::XHigh] {
                let b = body(&Ask { model, messages: &[json!({ "role": "user", "content": "hi" })], tools: &[], loaded_ctx: None, think, coding: false, one_slot: true, lc: None, presets: None }).expect("builds");
                let e = b["reasoning_effort"].as_str().unwrap_or_else(|| panic!("{model} {think:?}: no reasoning_effort"));
                assert!(QWEN4_EFFORTS.contains(&e), "{model} {think:?}: {e}");
                assert_eq!(e == "off", think == Think::Off, "{model} {think:?}: {e}");
            }
        }
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b" })).is_some());
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b", "reasoning_effort": "medium" })).is_some());
        assert!(qwen4_effort_problem(&json!({ "model": "qwen4-35b-a3b", "reasoning_effort": "max" })).is_some());
        assert!(qwen4_effort_problem(&json!({ "model": "qwen3.6:27b" })).is_none());
    }

    fn job(think: &str) -> Vec<Value> {
        vec![
            json!({ "role": "user", "content": "first" }),
            json!({ "role": "assistant", "content": "old answer", "reasoning_content": "old thought" }),
            json!({ "role": "user", "content": "second" }),
            json!({ "role": "assistant", "content": "", "reasoning_content": think, "tool_calls": [{ "id": "a", "function": { "name": "calculate", "arguments": {} } }] }),
            json!({ "role": "tool", "tool_call_id": "a", "content": "4" }),
            json!({ "role": "assistant", "content": "Done.", "reasoning_content": "then answer" }),
        ]
    }

    #[test]
    fn qwen4_gets_its_reasoning_back_within_the_job_only() {
        let out = to_openai(&job("add them"), think_back("qwen4-35b-a3b", Some(32768), None)).unwrap();
        assert!(out[1].get("reasoning_content").is_none(), "an earlier job goes without");
        assert_eq!(out[3]["reasoning_content"], "add them");
        assert_eq!(out[5]["reasoning_content"], "then answer");
        // Other models, and a cloud Qwen 4, get none.
        for model in ["qwen3.6-35b-a3b", "gemma-4-27b", "cloud:qwen/qwen4-max"] {
            let out = to_openai(&job("add them"), think_back(model, Some(32768), None)).unwrap();
            assert!(out.iter().all(|m| m.get("reasoning_content").is_none()), "{model}");
        }
    }

    #[test]
    fn the_newest_reasoning_goes_back_first_when_it_is_long() {
        let long = "x".repeat(40);
        let out = to_openai(&job(&long), Some(30)).unwrap();
        assert_eq!(out[5]["reasoning_content"], "then answer");
        assert!(out[3].get("reasoning_content").is_none());
        assert_eq!(think_back("qwen4-35b-a3b", None, None), Some(32_000));
        assert_eq!(think_back("qwen4-35b-a3b", None, Some(&json!({ "thinkBack": false }))), None);
    }

    #[test]
    fn the_body_carries_it_for_qwen4() {
        let msgs = job("add them");
        let ask = Ask { model: "qwen4-35b-a3b", messages: &msgs, tools: &[], loaded_ctx: Some(32768), think: Think::High, coding: false, one_slot: true, lc: None, presets: None };
        assert_eq!(body(&ask).unwrap()["messages"][3]["reasoning_content"], "add them");
    }
}
