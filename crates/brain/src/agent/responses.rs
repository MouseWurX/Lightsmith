// OpenAI's Responses API, for a chat head on the user's own OpenAI key. OpenAI's models from GPT-6 on take function
// tools in Chat Completions only with reasoning off, and the newest have no such setting, so a head that uses tools goes
// this way (OpenAI's model pages, checked Dec 22 2026). Bob used Chat Completions. Sending, stopping and the key are
// remote.rs's. Nothing is kept at OpenAI for the app (`store: false`): the whole chat goes with each request.

use super::remote::Remote;
use super::stream::{note_written, Fail, Streamed};
use serde_json::{json, Map, Value};

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// The body for POST {base}/responses.
pub fn request(body: &Value, r: &Remote) -> Value {
    let mut b = Map::new();
    b.insert("model".into(), json!(r.model));
    let mut input: Vec<Value> = Vec::new();
    // A call with no result, or a result with no call, is refused: each call gets one.
    let mut open: Vec<String> = Vec::new();
    let close = |input: &mut Vec<Value>, open: &mut Vec<String>| {
        for id in open.drain(..) {
            input.push(json!({ "type": "function_call_output", "call_id": id, "output": "(no result: the step was stopped)" }));
        }
    };
    for (i, m) in body["messages"].as_array().into_iter().flatten().enumerate() {
        match m["role"].as_str().unwrap_or("") {
            "system" if i == 0 => {
                b.insert("instructions".into(), json!(text_of(&m["content"])));
            }
            "system" => input.push(json!({ "role": "developer", "content": text_of(&m["content"]) })),
            "assistant" => {
                close(&mut input, &mut open);
                let t = text_of(&m["content"]);
                if !t.trim().is_empty() {
                    input.push(json!({ "role": "assistant", "content": t }));
                }
                for c in m["tool_calls"].as_array().into_iter().flatten() {
                    let id = text_of(&c["id"]);
                    input.push(json!({ "type": "function_call", "call_id": id, "name": c["function"]["name"], "arguments": text_of(&c["function"]["arguments"]) }));
                    open.push(id);
                }
            }
            "tool" => {
                let id = text_of(&m["tool_call_id"]);
                match open.iter().position(|x| *x == id) {
                    Some(at) => {
                        open.remove(at);
                        input.push(json!({ "type": "function_call_output", "call_id": id, "output": text_of(&m["content"]) }));
                    }
                    None => input.push(json!({ "role": "developer", "content": format!("[Result of an earlier step]\n{}", text_of(&m["content"])) })),
                }
            }
            _ => match m["content"].as_array() {
                Some(parts) => {
                    let parts: Vec<Value> = parts
                        .iter()
                        .map(|p| match p.pointer("/image_url/url") {
                            Some(u) => json!({ "type": "input_image", "image_url": u }),
                            None => json!({ "type": "input_text", "text": text_of(&p["text"]) }),
                        })
                        .collect();
                    input.push(json!({ "role": "user", "content": parts }));
                }
                None => input.push(json!({ "role": "user", "content": text_of(&m["content"]) })),
            },
        }
    }
    close(&mut input, &mut open);
    b.insert("input".into(), Value::Array(input));
    let tools: Vec<Value> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let f = &t["function"];
            json!({ "type": "function", "name": f["name"], "description": f["description"].as_str().unwrap_or(""), "parameters": f["parameters"], "strict": false })
        })
        .collect();
    if !tools.is_empty() {
        b.insert("tools".into(), Value::Array(tools));
    }
    b.insert("reasoning".into(), json!({ "effort": r.extra.effort.unwrap_or("medium") }));
    b.insert("max_output_tokens".into(), json!(r.extra.max_tokens.unwrap_or(32_000)));
    b.insert("stream".into(), json!(true));
    b.insert("store".into(), json!(false));
    Value::Object(b)
}

/// Reads one line of the reply's events.
pub fn line(line: &str, out: &mut Streamed, calls: &mut Vec<(Option<String>, String, String)>, on_content: &mut dyn FnMut(&str), on_reasoning: &mut dyn FnMut(&str)) -> Result<(), Fail> {
    let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
    let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
    let said = |v: &Value| v.as_str().map(str::to_string).unwrap_or_else(|| "the reply broke off".into());
    let kind = ev["type"].as_str().unwrap_or("");
    match kind {
        "response.output_text.delta" | "response.refusal.delta" | "response.reasoning_summary_text.delta" => {
            let t = ev["delta"].as_str().unwrap_or("");
            if t.is_empty() {
                return Ok(());
            }
            if kind.contains("reasoning") {
                out.reasoning.push_str(t);
                on_reasoning(t);
            } else {
                out.content.push_str(t);
                on_content(t);
            }
            if note_written(out, t) {
                out.looped = true;
                out.done = true;
                out.finish = "length".into();
                return Err(Fail::Stopped);
            }
        }
        "response.output_item.done" if ev["item"]["type"] == "function_call" => {
            let i = &ev["item"];
            calls.push((i["call_id"].as_str().map(str::to_string), text_of(&i["name"]), text_of(&i["arguments"])));
        }
        "response.completed" | "response.incomplete" | "response.failed" => {
            out.usage = ev["response"].get("usage").filter(|u| u.is_object()).cloned();
            if kind == "response.failed" {
                return Err(Fail::Server(said(&ev["response"]["error"]["message"])));
            }
            out.done = true;
            out.finish = if kind == "response.incomplete" {
                if ev["response"]["incomplete_details"]["reason"] == "content_filter" {
                    return Err(Fail::Server("the service's content filter stopped this reply".into()));
                }
                "length"
            } else if calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            }
            .into();
        }
        "error" => return Err(Fail::Server(said(if ev["message"].is_string() { &ev["message"] } else { &ev["error"]["message"] }))),
        _ => {}
    }
    Ok(())
}
