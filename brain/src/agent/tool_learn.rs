//! tool-learn.js: "Learn from tool errors" (toolLearning, off by default). Two things, kept in
//! `<dataDir>/tool-learning.json`:
//!   1. Tool notes: when a tool fails and then works later in the same job, one line on what fixed it. The next time
//!      the tool is offered, the line is on its description, so the brain gets it right the first time.
//!   2. Scorecard: wins and misses for each tool. A tool that keeps failing says so on itself.
//! Nothing leaves the computer.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const FILE: &str = "tool-learning.json";
const NOTES_PER_TOOL: usize = 2;
const NOTE_MAX: usize = 160;
const SKIP: &[&str] = &["use_tools", "offer_setup", "bob_help"];
const OFTEN_FAILS: u64 = 3;

pub fn on(cfg: &Value) -> bool {
    cfg.get("toolLearning") == Some(&Value::Bool(true))
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Value {
    let read = std::fs::read_to_string(file(data_dir)).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
    match read {
        Some(j) if j.get("tools").is_some_and(Value::is_object) => j,
        _ => json!({ "tools": {} }),
    }
}

fn save(data_dir: &Path, j: &Value) {
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(file(data_dir), super::file_tools::json_spaced(j, 1));
}

fn is_miss(text: &str) -> bool {
    text.starts_with("Error:")
}

fn declined(text: &str) -> bool {
    super::jsre::test(r"said no|not now|^\(Not (?:run|done)", "i", text)
}

/// short: a value as text, cut to `n` characters with an ellipsis.
fn short(v: &Value, n: usize) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    } else {
        s
    }
}

/// whatChanged: what differs between the call that failed and the one that worked, in a few words.
pub fn what_changed(before: &Value, after: &Value) -> String {
    let empty = Map::new();
    let (b, a) = (before.as_object().unwrap_or(&empty), after.as_object().unwrap_or(&empty));
    let mut keys: Vec<&String> = b.keys().collect();
    for k in a.keys() {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let diff: Vec<&String> = keys.into_iter().filter(|k| b.get(*k) != a.get(*k)).collect();
    if diff.is_empty() {
        return "the same call worked on a second try".into();
    }
    diff.iter().take(3).map(|k| match a.get(*k) {
        Some(v) => format!("{k} {}", short(v, 50)),
        None => format!("no {k}"),
    }).collect::<Vec<_>>().join(", ")
}

/// What a made tool's score is kept under.
fn made_key(name: &str) -> String {
    format!("use_my_tool:{name}")
}

/// my_tools' score for one made tool ("; worked 3, failed 1"), or "" when it was never used with Tool learning on.
pub fn made_score(j: &Value, name: &str) -> String {
    let Some(t) = j.pointer("/tools").and_then(|x| x.get(made_key(name))) else { return String::new() };
    let n = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
    format!("; worked {}, failed {}", n("wins"), n("misses"))
}

/// learnedLine for a made tool: one that often fails is to be made again.
pub fn made_line(j: &Value, name: &str) -> String {
    line_for(j, &made_key(name), "make it again, better, with make_tool")
}

/// recordCall: one tool call finished. `fails` is the job's (ctx.toolFails): fails wait there until the same tool works.
pub fn record_call(cfg: &Value, data_dir: &Path, name: &str, args: &Value, text: &str, fails: &mut HashMap<String, (Value, String)>, now_ms: i64) {
    // A made tool keeps its own score (tool-learn.js: "use_my_tool:<name>").
    let made = args.get("name").filter(|n| name == "use_my_tool" && crate::js::truthy(Some(n))).map(|n| made_key(&crate::js::string(Some(n))));
    let name = made.as_deref().unwrap_or(name);
    if !on(cfg) || name.is_empty() || SKIP.contains(&name) || declined(text) {
        return;
    }
    let mut j = load(data_dir);
    let t = j["tools"].as_object_mut().expect("tools is an object").entry(name.to_string()).or_insert_with(|| json!({ "wins": 0, "misses": 0, "notes": [] }));
    let n = |t: &Value, k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
    if is_miss(text) {
        t["misses"] = json!(n(t, "misses") + 1);
        t["lastMiss"] = json!(now_ms);
        fails.insert(name.to_string(), (args.clone(), super::jsre::replace(r"^Error:\s*", "", text, "")));
    } else {
        t["wins"] = json!(n(t, "wins") + 1);
        if let Some((fargs, error)) = fails.remove(name) {
            let note = short(&json!(format!("\"{}\" was fixed by: {}.", short(&json!(error), 70), what_changed(&fargs, args))), NOTE_MAX);
            let head = note.split(" was fixed by").next().unwrap_or("").to_string();
            let mut notes = vec![json!(note)];
            for old in t.get("notes").and_then(Value::as_array).into_iter().flatten() {
                if old.as_str().is_some_and(|o| o.split(" was fixed by").next().unwrap_or("") != head) {
                    notes.push(old.clone());
                }
            }
            notes.truncate(NOTES_PER_TOOL);
            t["notes"] = Value::Array(notes);
        }
    }
    save(data_dir, &j);
}

fn often_fails(t: &Value) -> bool {
    let n = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
    n("misses") >= OFTEN_FAILS && n("misses") > n("wins")
}

/// learnedLine: the words added to a tool's description while the switch is on ("" when none).
pub fn learned_line(j: &Value, name: &str) -> String {
    line_for(j, name, "look into why")
}

fn line_for(j: &Value, name: &str, offer: &str) -> String {
    let Some(t) = j.pointer("/tools").and_then(|x| x.get(name)) else { return String::new() };
    let mut parts = Vec::new();
    let notes: Vec<&str> = t.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    if !notes.is_empty() {
        parts.push(format!("Last time: {}", notes.join(" ")));
    }
    if often_fails(t) {
        let n = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
        parts.push(format!("It often fails here ({} of {}): if it fails again, say so and offer to {offer}.", n("misses"), n("wins") + n("misses")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" {}", parts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fix_is_remembered_and_shown_on_the_tool() {
        let d = std::env::temp_dir().join(format!("ls-learn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let cfg = json!({ "toolLearning": true });
        let mut fails = HashMap::new();
        record_call(&cfg, &d, "read_file", &json!({ "path": "a.txt" }), "Error: ENOENT: no such file", &mut fails, 1);
        record_call(&cfg, &d, "read_file", &json!({ "path": "/home/a.txt" }), "hello", &mut fails, 2);
        let j = load(&d);
        assert_eq!(j["tools"]["read_file"]["wins"], 1);
        assert_eq!(j["tools"]["read_file"]["misses"], 1);
        assert_eq!(learned_line(&j, "read_file"), " Last time: \"ENOENT: no such file\" was fixed by: path /home/a.txt.");
        for _ in 0..3 {
            record_call(&cfg, &d, "calculate", &json!({}), "Error: bad", &mut fails, 3);
        }
        assert!(learned_line(&load(&d), "calculate").contains("It often fails here (3 of 3)"));
        // A made tool has its own score, shown by my_tools and in use_my_tool's description.
        for _ in 0..3 {
            record_call(&cfg, &d, "use_my_tool", &json!({ "name": "sum_up" }), "Error: sum_up failed: no", &mut fails, 3);
        }
        record_call(&cfg, &d, "use_my_tool", &json!({ "name": "sum_up" }), "3", &mut fails, 3);
        let j = load(&d);
        assert!(j["tools"].get("use_my_tool").is_none());
        assert_eq!(made_score(&j, "sum_up"), "; worked 1, failed 3");
        assert_eq!(made_score(&j, "other"), "");
        assert!(made_line(&j, "sum_up").ends_with("It often fails here (3 of 4): if it fails again, say so and offer to make it again, better, with make_tool."));
        // Off: nothing is kept.
        record_call(&json!({}), &d, "list_folder", &json!({}), "Error: x", &mut fails, 4);
        assert!(load(&d)["tools"].get("list_folder").is_none());
        assert_eq!(what_changed(&json!({ "a": 1 }), &json!({ "a": 1 })), "the same call worked on a second try");
        let _ = std::fs::remove_dir_all(&d);
    }
}
