// Tool calls a model wrote as text instead of as real calls (llamacpp.js textCalls, looksLikeTextCall, cleanHarmony),
// as Bob PR 489 hardened them (Dec 2026): Qwen 4 and Qwen3-Coder's XML form with any spacing and multi-line values,
// gpt-oss's Harmony form, and JSON calls anywhere in the reply (a stray </think>, a sentence around it, a fence).
// Before this the Rust brain stopped the turn with "not ported yet" whenever a reply started like a call.

use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

/// TEXT_CALL_START: a reply that starts like a call.
fn starts_like_call(t: &str) -> bool {
    t.starts_with('{') || t.starts_with("```") || t.starts_with("<tool_call>") || t.starts_with("<|")
}

static CALL_INSIDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<tool_call>|<function\s*=|<\|\s*(?:channel|message|start)\s*\|>").unwrap());

/// looksLikeTextCall: a reply that starts like a call, or says something short (400 characters at most) and then
/// writes one, is held back while it streams.
pub fn looks_like_text_call(text: &str) -> bool {
    let t = text.trim_start();
    if t.is_empty() {
        return false;
    }
    if starts_like_call(t) {
        return true;
    }
    CALL_INSIDE.find(t).is_some_and(|m| m.start() > 0 && t[..m.start()].chars().count() <= 400)
}

static HARMONY_FINAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<\|channel\|>final<\|message\|>([\s\S]*?)(?:<\|(?:end|return)\|>|$)").unwrap());
static HARMONY_ANALYSIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<\|channel\|>analysis<\|message\|>[\s\S]*?<\|end\|>").unwrap());
static HARMONY_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<\|[a-z]+\|>").unwrap());

/// cleanHarmony: the final channel of a gpt-oss reply, or the reply with Harmony's tags taken out.
pub fn clean_harmony(text: &str) -> String {
    if let Some(c) = HARMONY_FINAL.captures(text) {
        return c[1].trim().to_string();
    }
    let t = text.replace("<|start|>assistant", "");
    let t = HARMONY_ANALYSIS.replace_all(&t, "");
    HARMONY_TAG.replace_all(&t, "").trim().to_string()
}

/// A JSON object or list starting at `start` (a byte index at '{' or '['), and where it ends; strings and escapes are
/// honoured, so a brace inside a quoted value doesn't end it.
fn scan_json(text: &str, start: usize) -> Option<(Value, usize)> {
    let mut stack: Vec<u8> = Vec::new();
    let (mut in_str, mut esc) = (false, false);
    for (i, ch) in text.bytes().enumerate().skip(start) {
        if in_str {
            if esc {
                esc = false;
            } else if ch == b'\\' {
                esc = true;
            } else if ch == b'"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            b'"' => in_str = true,
            b'{' | b'[' => stack.push(ch),
            b'}' | b']' => {
                let open = stack.pop()?;
                if (ch == b'}') != (open == b'{') {
                    return None;
                }
                if stack.is_empty() {
                    return serde_json::from_str(&text[start..=i]).ok().map(|v| (v, i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Every {"name": ...} object anywhere in the text (also a list of them), whatever prose or stray tags surround it.
fn json_objects(text: &str, add: &mut dyn FnMut(&str, Value)) {
    let (mut scans, mut i) = (0, 0);
    let b = text.as_bytes();
    while i < b.len() && scans < 64 {
        if b[i] != b'{' && b[i] != b'[' {
            i += 1;
            continue;
        }
        let Some((v, end)) = scan_json(text, i) else {
            i += 1;
            continue;
        };
        scans += 1;
        i = end;
        let list = match v {
            Value::Array(a) => a,
            o => vec![o],
        };
        for c in list {
            if let Some(name) = c.get("name").and_then(Value::as_str) {
                let args = c.get("arguments").or_else(|| c.get("parameters")).or_else(|| c.pointer("/function/arguments")).cloned().unwrap_or(json!({}));
                add(name, args);
            }
        }
    }
}

fn unxml(s: &str) -> String {
    static ENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&(#x?[0-9a-f]+|[a-z]+);").unwrap());
    ENT.replace_all(s, |c: &regex::Captures| {
        let k = c[1].to_lowercase();
        match k.as_str() {
            "lt" => "<".into(),
            "gt" => ">".into(),
            "amp" => "&".into(),
            "quot" => "\"".into(),
            "apos" => "'".into(),
            _ if k.starts_with("#x") => u32::from_str_radix(&k[2..], 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_string()),
            _ if k.starts_with('#') => k[1..].parse::<u32>().ok().and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_string()),
            _ => c[0].to_string(),
        }
    })
    .into_owned()
}

fn param_value(raw: &str) -> Value {
    static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?\d+(?:\.\d+)?$").unwrap());
    let v = unxml(raw);
    let v = v.trim();
    if v.starts_with('{') || v.starts_with('[') {
        if let Ok(o) = serde_json::from_str::<Value>(v) {
            return o;
        }
    }
    if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false") {
        return Value::Bool(v.eq_ignore_ascii_case("true"));
    }
    if v == "null" {
        return Value::Null;
    }
    if NUM.is_match(v) {
        if let Ok(n) = serde_json::from_str::<Value>(v) {
            return n;
        }
    }
    Value::String(v.to_string())
}

static FN_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<\s*function\s*=\s*["']?([\w.:-]+)["']?\s*>"#).unwrap());
static FN_STOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<\s*/\s*function\s*>|<\s*/\s*tool_call\s*>|<\s*function\s*=|<\s*tool_call\s*>").unwrap());
static PARAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<\s*parameter\s*=\s*["']?([\w.:-]+)["']?\s*>"#).unwrap());
static PARAM_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<\s*/\s*parameter\s*>|<\s*parameter\s*=").unwrap());

/// Qwen's XML form: <function=name><parameter=key>value</parameter></function>. Spaces and newlines around the names,
/// and values that run over several lines, are all read.
fn xml_calls(text: &str, add: &mut dyn FnMut(&str, Value)) {
    let mut at = 0;
    while let Some(m) = FN_OPEN.captures_at(text, at) {
        let whole = m.get(0).unwrap();
        let rest = &text[whole.end()..];
        let body = match FN_STOP.find(rest) {
            Some(s) => &rest[..s.start()],
            None => rest,
        };
        let mut args = Map::new();
        let mut p_at = 0;
        while let Some(p) = PARAM.captures_at(body, p_at) {
            let start = p.get(0).unwrap().end();
            let end = PARAM_END.find_at(body, start).map(|e| e.start()).unwrap_or(body.len());
            args.insert(p[1].to_string(), param_value(&body[start..end]));
            p_at = end;
        }
        add(&m[1], Value::Object(args));
        at = whole.end() + body.len();
        if at >= text.len() {
            break;
        }
    }
}

static HARMONY_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"to\s*=\s*functions\.\s*([\w.:-]+)[^<]*?(?:<\|constrain\|>\s*\w+\s*)?<\|message\|>([\s\S]*?)(?:<\|call\|>|<\|end\|>|<\|start\|>|$)").unwrap()
});
static XML_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<\s*tool_call\s*>|<\s*function\s*=").unwrap());

/// textCalls: the calls written in `content` to tools in `names` (each name with its arguments), and the words the
/// reply keeps; None when it holds none.
pub fn text_calls(content: &str, names: &HashSet<String>) -> Option<(Vec<(String, Value)>, String)> {
    let text = content.trim();
    if text.is_empty() {
        return None;
    }
    let found: std::cell::RefCell<Vec<(String, Value)>> = Default::default();
    let mut add = |name: &str, args: Value| {
        if !names.contains(name) {
            return;
        }
        let a = match args {
            Value::String(s) => serde_json::from_str::<Value>(&s).ok(),
            v => Some(v),
        };
        found.borrow_mut().push((name.to_string(), a.filter(Value::is_object).unwrap_or(json!({}))));
    };
    let any = || !found.borrow().is_empty();
    // gpt-oss (Harmony): "to=functions.NAME ... <|message|>{...}<|call|>", with or without spaces around "="
    for c in HARMONY_CALL.captures_iter(text) {
        add(&c[1], Value::String(c[2].trim().to_string()));
    }
    if any() {
        return Some((found.take(), String::new()));
    }
    // Qwen's XML form (Qwen 4, Qwen3-Coder), inside <tool_call> tags or on its own; words before the call stay the reply.
    xml_calls(text, &mut add);
    if any() {
        let kept = XML_START.find(text).filter(|m| m.start() > 0).map(|m| text[..m.start()].trim().to_string()).unwrap_or_default();
        return Some((found.take(), kept));
    }
    // JSON calls anywhere: a <tool_call> block with a stray </think> before it, a sentence around it, a fence, or bare
    let body = text.strip_prefix("```json").or_else(|| text.strip_prefix("```JSON")).or_else(|| text.strip_prefix("```")).unwrap_or(text);
    let body = body.trim_end().strip_suffix("```").unwrap_or(body);
    json_objects(body, &mut add);
    if any() {
        Some((found.take(), String::new()))
    } else {
        None
    }
}

/// A reply that still holds an unexecuted call written as XML (brain-run-on.js, Bob PR 489's leak guard).
pub fn leaked_xml(content: &str) -> bool {
    static LEAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<\s*tool_call|<\s*function\s*=").unwrap());
    LEAK.is_match(content)
}

/// The hidden note a leaked call is asked again with (twice at most).
pub const LEAK_NOTE: &str = "Your last reply contained unexecuted XML tags. Emit valid tool calls now without extra prose.";

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> HashSet<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn qwen_xml_with_any_spacing_and_multi_line_values() {
        let n = names(&["run_command", "write_file"]);
        let (c, t) = text_calls("I'll build it.\n<tool_call>\n<function=run_command>\n<parameter=cmd>\ncargo build\n--release\n</parameter>\n</function>\n</tool_call>", &n).unwrap();
        assert_eq!(t, "I'll build it.");
        assert_eq!(c, vec![("run_command".to_string(), json!({ "cmd": "cargo build\n--release" }))]);
        let (c, _) = text_calls("</think>< function = write_file >< parameter = path >a.txt</ parameter ><parameter=n>3<parameter=ok>true</function>", &n).unwrap();
        assert_eq!(c[0].1, json!({ "path": "a.txt", "n": 3, "ok": true }));
        let (c, _) = text_calls("<function=write_file><parameter=text>a &lt; b &amp;&amp; c</parameter></function><function=run_command><parameter=cmd>ls</parameter></function>", &n).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].1["text"], "a < b && c");
        assert!(text_calls("<function=delete_everything><parameter=x>1</parameter></function>", &n).is_none(), "only offered tools");
    }

    #[test]
    fn json_calls_anywhere_and_harmony() {
        let n = names(&["read_file"]);
        let (c, _) = text_calls("</think>\n<tool_call>\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"a {b}.md\"}}\n</tool_call>", &n).unwrap();
        assert_eq!(c[0].1, json!({ "path": "a {b}.md" }));
        let (c, _) = text_calls("```json\n[{\"name\":\"read_file\",\"parameters\":{\"path\":\"x\"}}]\n```", &n).unwrap();
        assert_eq!(c[0].1["path"], "x");
        let (c, t) = text_calls("<|start|>assistant<|channel|>commentary to = functions.read_file <|constrain|>json<|message|>{\"path\":\"y\"}<|call|>", &n).unwrap();
        assert_eq!((c[0].1["path"].as_str(), t.as_str()), (Some("y"), ""));
        assert!(text_calls("Just words, {not a call}.", &n).is_none());
    }

    #[test]
    fn what_is_held_back_while_it_streams() {
        assert!(looks_like_text_call("{\"name\""));
        assert!(looks_like_text_call("  <tool_call>"));
        assert!(looks_like_text_call("Let me look.\n<function=read_file>"));
        assert!(!looks_like_text_call("A plain answer."));
        assert!(!looks_like_text_call(&format!("{}<tool_call>", "x".repeat(401))));
        assert!(leaked_xml("text < function=read_file>"));
        assert_eq!(clean_harmony("<|channel|>analysis<|message|>hmm<|end|><|start|>assistant<|channel|>final<|message|>Hello<|return|>"), "Hello");
    }
}
