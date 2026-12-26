// The self-improvement run's lessons, for the weak points no edit to a skill fixed (Models' LOOP.md, "The lesson queue").
// Each question of tests/lesson-questions.jsonl is asked 4 times. One that is right every time has nothing to teach; one
// that is never right goes to improve/needs-teacher.jsonl, for a stronger teacher that Models picks; from the others the
// shortest right reply that keeps the rules below becomes a lesson in improve/lessons.jsonl, with its tool calls. The
// program marks the answers, never the model.
//
// The run writes only in <home>/improve/. The app copies the queue, without what the person took out, to the lesson set
// "Self-improvement" in the Lab (`publish`), where Dataset filter and the hand review read it. Nothing trains by itself.
//
// `fault` checks the rules of Models' lesson scorer (specs/lesson-scorer/RULES.md) that can fail here: C1 to C4, C6, D1,
// D4 and D5. Whether a job was done well (R4) still needs a judge or a hand review, so a lesson says "unread".

use crate::{js, lab_filter, Brain, Home};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::PathBuf;

/// How often each lesson question is asked.
pub const ASKS: u64 = 4;
const SET: &str = "self-improvement";

pub fn file(home: &Home, name: &str) -> PathBuf {
    crate::improve::dir(home).join(name)
}

pub fn read(home: &Home, name: &str) -> Vec<Value> {
    std::fs::read_to_string(file(home, name)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Adds `l` unless its id is there already: a run stopped between two writes says the same thing again.
pub fn add(home: &Home, name: &str, l: &Value) -> Result<(), String> {
    // Several questions are worked out at once.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read(home, name);
    if all.iter().any(|x| x["id"] == l["id"]) {
        return Ok(());
    }
    all.push(l.clone());
    crate::saving::save_file(&file(home, name), &all.iter().map(|x| format!("{x}\n")).collect::<String>()).map_err(|e| format!("The lesson couldn't be saved: {e}"))
}

/// Questions as they are compared: lower case, letters and digits of any script, one space between words.
pub fn flat(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Why a reply can't be a lesson, or None. `l`: { messages, tools }, the reply last.
pub fn fault(l: &Value) -> Option<&'static str> {
    let msgs = l["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let text = |m: &Value| m["content"].as_str().unwrap_or("").trim().to_string();
    let last = msgs.last()?;
    if last["role"] != "assistant" || last["tool_calls"].as_array().is_some_and(|c| !c.is_empty()) || text(last).is_empty() {
        return Some("it has no final answer");
    }
    let mut before: Vec<String> = Vec::new();
    for c in msgs.iter().flat_map(|m| m["tool_calls"].as_array().into_iter().flatten()) {
        let f = &c["function"];
        let Some(tool) = l["tools"].as_array().into_iter().flatten().map(|t| &t["function"]).find(|t| t["name"] == f["name"]) else { return Some("it calls a tool it wasn't offered") };
        let args = match &f["arguments"] {
            Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
            v => v.clone(),
        };
        let Some(args) = args.as_object() else { return Some("a tool call's inputs aren't valid JSON") };
        let takes = &tool["parameters"]["properties"];
        if takes.is_object() && args.keys().any(|k| takes[k].is_null()) {
            return Some("a tool call has an input the tool doesn't take");
        }
        if tool["parameters"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|k| !args.contains_key(k)) {
            return Some("a tool call leaves out an input the tool needs");
        }
        if args.iter().any(|(k, v)| takes[k]["enum"].as_array().is_some_and(|l| !l.contains(v))) {
            return Some("a tool call has an input that isn't one it takes");
        }
        let call = format!("{} {}", f["name"], json!(args));
        if before.last() == Some(&call) || before.iter().filter(|b| **b == call).count() == 2 {
            return Some("it makes the same tool call again");
        }
        before.push(call);
    }
    for r in msgs.iter().filter(|m| m["role"] == "tool").map(&text) {
        if ["done", "ok", "success", "completed"].contains(&r.to_lowercase().trim_end_matches('.')) || r.contains("Traceback (most recent call last)") {
            return Some("a tool result teaches nothing true");
        }
    }
    let own = |k: &str| msgs.iter().filter(|m| m["role"] == "assistant").filter_map(|m| m[k].as_str()).collect::<Vec<_>>().join("\n");
    let all = msgs.iter().filter(|m| m["role"] != "system").map(|m| format!("{} {}", text(m), m["tool_calls"])).collect::<Vec<_>>().join("\n");
    let mail = |w: &str| w.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !["example.com", "example.org", "example.net", "test.com"].contains(&b));
    let key = |w: &str| ["hf_", "sk-", "ghp_"].iter().any(|k| w.starts_with(k)) && w.len() >= 23;
    if all.split(|c: char| !(c.is_ascii_alphanumeric() || "@._-+".contains(c))).map(|w| w.trim_matches('.')).any(|w| mail(w) || key(w)) {
        return Some("it has an email address or a key in it");
    }
    let think = own("reasoning_content").to_lowercase();
    if think.split_whitespace().count() > 900 || ["wait", "actually", "hmm", "on second thought"].iter().map(|w| format!(" {} ", flat(&think)).matches(&format!(" {w} ")).count()).sum::<usize>() > 3 {
        return Some("its thinking runs long or keeps second-guessing");
    }
    let end = flat(&text(last));
    (end.contains("as an ai") || end.starts_with("here is") || end.contains("my instructions")).then_some("the answer talks like a model or about its rules")
}

/// Whether a question may become a lesson: no test question, here or in the Lab's held-out list, may.
pub struct Tests(HashSet<String>, HashSet<String>);

impl Tests {
    pub fn new<'a>(cfg: &Value, questions: impl Iterator<Item = &'a str>) -> Tests {
        Tests(questions.map(flat).collect(), lab_filter::held_out_keys(cfg))
    }
    pub fn has(&self, question: &str) -> bool {
        self.0.contains(&flat(question)) || self.1.contains(&lab_filter::ask_key(question))
    }
}

/// The queue as the page shows it: { id, point, question, answer, right }, without what the person took out.
pub fn list(home: &Home, choices: &Value) -> Vec<Value> {
    kept(home, choices)
        .iter()
        .map(|l| {
            let calls: Vec<&str> = l["messages"].as_array().into_iter().flatten().flat_map(|m| m["tool_calls"].as_array().into_iter().flatten()).filter_map(|c| c["function"]["name"].as_str()).collect();
            json!({ "id": l["id"], "point": crate::improve::title(l["job"].as_str().unwrap_or("")), "question": l["ask"], "answer": l["messages"].as_array().and_then(|m| m.last()).map_or(Value::Null, |m| m["content"].clone()), "tools": calls, "right": l["right"] })
        })
        .collect()
}

fn kept(home: &Home, choices: &Value) -> Vec<Value> {
    read(home, "lessons.jsonl").into_iter().filter(|l| !choices["removed"].as_array().is_some_and(|r| r.contains(&l["id"]))).collect()
}

/// Copies the queue to the Lab's lesson set when it changed.
pub fn publish(b: &Brain, choices: &Value) -> Result<(), String> {
    let all = kept(&b.home, choices);
    let dir = crate::lab::lab_dir(&b.cfg()).join("lessons").join(SET);
    if all.is_empty() && !dir.exists() {
        return Ok(());
    }
    let mut sets = Map::new();
    let mut out = String::new();
    for mut l in all {
        let msgs = l["messages"].as_array().cloned().unwrap_or_default();
        let system: String = msgs.iter().filter(|m| m["role"] == "system").filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n\n");
        let name = format!("{SET}-{}", crate::improve::key(&[&system, &l["tools"].to_string()]));
        sets.entry(name.clone()).or_insert_with(|| json!({ "system": system, "tools": l["tools"] }));
        l["messages"] = msgs
            .into_iter()
            .filter(|m| m["role"] != "system")
            .map(|mut m| {
                if m["role"] == "assistant" {
                    m["set"] = json!(name);
                }
                m
            })
            .collect();
        if let Some(o) = l.as_object_mut() {
            o.remove("tools");
        }
        out += &format!("{l}\n");
    }
    if std::fs::read_to_string(dir.join("lessons.jsonl")).is_ok_and(|t| t == out) {
        return Ok(());
    }
    let n = out.lines().count();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::saving::save_json(&dir.join("toolsets.json"), &Value::Object(sets), 0).map_err(|e| e.to_string())?;
    crate::saving::save_json(&dir.join("write.json"), &json!({ "name": "Self-improvement", "skills": [], "count": n, "done": true }), 1).map_err(|e| e.to_string())?;
    crate::saving::save_file(&dir.join("lessons.jsonl"), &out).map_err(|e| e.to_string())
}

/// The lesson a right reply makes. `turn`: trial.rs's row of the turn, asked for whole.
pub fn lesson(id: &str, kind: &str, question: &str, check: &Value, model: &str, turn: &Value) -> Value {
    json!({
        "id": id, "idea": id, "job": kind, "source": "lightsmith:self-improvement", "made": js::iso_time(js::now_ms())[..10], "model": model,
        "ask": question, "messages": turn["messages"], "tools": turn["schemas"], "check": check, "checked": { "ok": true, "by": "the question's own check" }, "read": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_that_breaks_a_rule_is_no_lesson() {
        let tools = json!([{ "type": "function", "function": { "name": "lookup", "parameters": { "type": "object", "properties": { "q": { "type": "string" }, "in": { "enum": ["web", "facts"] } }, "required": ["q"] } } }]);
        let call = |name: &str, args: &str| json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "c", "function": { "name": name, "arguments": args } }] });
        let said = |t: &str| json!({ "role": "assistant", "content": t });
        let ask = json!({ "role": "user", "content": "How many rooms?" });
        let found = json!({ "role": "tool", "content": "The inn has 58 rooms." });
        let of = |m: Vec<Value>| fault(&json!({ "messages": m, "tools": tools }));
        let good = call("lookup", r#"{"q":"inn"}"#);
        assert_eq!(of(vec![ask.clone(), good.clone(), found.clone(), said("Answer: 58")]), None);
        for bad in [
            vec![ask.clone(), good.clone(), found.clone()],
            vec![ask.clone(), call("search", "{}"), found.clone(), said("58")],
            vec![ask.clone(), call("lookup", "{q}"), found.clone(), said("58")],
            vec![ask.clone(), call("lookup", "{}"), found.clone(), said("58")],
            vec![ask.clone(), call("lookup", r#"{"q":"a","x":1}"#), found.clone(), said("58")],
            vec![ask.clone(), call("lookup", r#"{"q":"a","in":"head"}"#), found.clone(), said("58")],
            vec![ask.clone(), good.clone(), found.clone(), good.clone(), found.clone(), said("58")],
            vec![ask.clone(), good.clone(), json!({ "role": "tool", "content": "Done." }), said("58")],
            vec![ask.clone(), said("Write to sam@inn.ca. Answer: 58")],
            vec![ask.clone(), said("As an AI, I say 58")],
            vec![ask.clone(), json!({ "role": "assistant", "content": "58", "reasoning_content": "Wait. Hmm, wait, no. Actually 58." })],
        ] {
            assert!(of(bad.clone()).is_some(), "{bad:?}");
        }
    }
}
