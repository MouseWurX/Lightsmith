// How the model has evolved: one notice for each change that goes into use and one for each taken back, in one list, oldest
// first, in <home>/improve/history.json (owner, Dec 28, 2026: "i want it to go live every time its clearly better, but i
// should still be informed of the evolution").
//
// A notice informs and never asks: a quiet line in the open chat, once a window is open, and the whole list with an undo
// button in the Lab, Self-improvement. The app writes it. The run neither reads it nor waits for it. It holds counts from the
// hidden test, never a question or an answer.

use crate::improve_rules::sentence;
use crate::{improve, js, skill_versions, Brain, Home};
use serde_json::{json, Value};

const FILE: &str = "history.json";

fn changing(home: &Home, f: impl FnOnce(&mut Vec<Value>)) {
    let r = crate::saving::one_writer(&improve::dir(home).join(FILE), || {
        let mut l = list(home);
        f(&mut l);
        improve::write(home, FILE, &json!({ "list": l }))
    });
    // A notice that can't be written holds nothing up.
    if let Err(e) = r {
        eprintln!("The model's history couldn't be saved: {e}");
    }
}

pub fn list(home: &Home) -> Vec<Value> {
    improve::read(home, FILE)["list"].as_array().cloned().unwrap_or_default()
}

/// Adds a notice: { kind: "live" | "back", title, change, why, better, leaned, replaced, line } and what undoing needs
/// ({ skill, version } or { lora: the fingerprint }).
pub fn add(home: &Home, mut n: Value) {
    n["at"] = json!(js::now_ms() as i64);
    changing(home, |l| l.push(n));
}

/// What the hidden test said of a change, from the numbers the run left for the person: (what got better, what leaned the
/// wrong way). The first check is the weak point's own.
pub fn hidden(result: &Value) -> (String, String) {
    let checks = result["checks"].as_array().cloned().unwrap_or_default();
    let name = |c: &Value| improve::title(c["name"].as_str().unwrap_or(""));
    let better = checks.first().map_or(String::new(), |c| format!("{}, hidden test: {}", name(c), sentence(&c["is"])));
    let down: Vec<String> = checks.iter().filter(|c| c["is"]["broke"].as_u64() > c["is"]["fixed"].as_u64()).map(|c| format!("{} (fixed {}, broke {})", name(c), c["is"]["fixed"], c["is"]["broke"])).collect();
    let leaned = if checks.is_empty() { String::new() } else if down.is_empty() { "Nothing leaned the wrong way.".into() } else { format!("Leaned the wrong way, but not clearly: {}.", down.join(", ")) };
    (better, leaned)
}

/// Marks the notices of a skill's changes that are no longer in use: all after version `to`, or only `one`.
pub fn undone(home: &Home, skill: &str, to: Option<u64>, one: Option<u64>) {
    changing(home, |l| {
        for n in l.iter_mut().filter(|n| n["skill"] == skill) {
            let v = n["version"].as_u64().unwrap_or(0);
            match (to, one) {
                (Some(to), _) => n["undone"] = json!(v > to),
                (_, one) if one == Some(v) => n["undone"] = json!(true),
                _ => {}
            }
        }
    });
}

/// The list for the page, oldest first: each with the day it happened, and what its undo button sends, if it can be undone.
pub fn view(home: &Home, lora: &Value, day: impl Fn(i64) -> String) -> Vec<Value> {
    list(home).into_iter().map(|mut n| {
        n["when"] = json!(day(n["at"].as_i64().unwrap_or(0)));
        n["undo"] = match (n["skill"].as_str(), n["version"].as_u64()) {
            _ if n["kind"] != "live" || n["undone"] == true => Value::Null,
            (Some(skill), Some(v)) => {
                let now = skill_versions::list(home, skill)["now"].as_u64().unwrap_or(0);
                if v == now { json!({ "to": "skill", "body": { "skill": skill, "version": v.saturating_sub(1) } }) } else if v < now { json!({ "to": "skill", "body": { "skill": skill, "version": v, "only": true } }) } else { Value::Null }
            }
            _ if n["lora"].is_string() && lora["back"] == true && lora["sha256"] == n["lora"] => json!({ "to": "lora", "body": { "back": true } }),
            _ => Value::Null,
        };
        n
    }).collect()
}

/// Tells an open window about the changes it hasn't heard of: one quiet line each, in the open chat.
pub fn tell(b: &Brain) {
    if !list(&b.home).iter().any(|n| n["told"] != true) || b.desk().listeners() == 0 {
        return;
    }
    let mut lines = Vec::new();
    changing(&b.home, |l| {
        for n in l.iter_mut().filter(|n| n["told"] != true) {
            n["told"] = json!(true);
            lines.push(n["line"].clone());
        }
    });
    for line in lines {
        b.desk().broadcast(json!({ "type": "evolved", "text": line }));
    }
}
