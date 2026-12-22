//! The tool call log (Bob's tool-record.js; Settings, Tools, Tool call log, on by default): one entry per tool call,
//! word for word, written by the app and never by the model, so "why did you do that?" is answered from what really
//! happened. `tool_record` reads it: by tool, by worked or missed, by job, or by words.
//!
//! One file on this computer, <data>/tool-record.jsonl, the newest 500 entries. E-mail is never kept, nor another
//! person's job. Switching it off deletes the file (settings_write.rs). When the live tool shapes change, the log
//! starts fresh and the old one moves to <data>/tool-record-archive/.

use super::jsre;
use crate::days;
use crate::js;
use crate::Machine;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

const KEEP: usize = 500;
const ASK: usize = 400;
const ARGS: usize = 2000;
const RESULT: usize = 1000;
const THOUGHT: usize = 800;
const PLAN: usize = 6;
const NOT_KEPT: &[&str] = &["read_email", "manage_email", "tool_record"];
/// Raised when tool wording or inputs change for every model (Bob's tool-sets.js TOOL_SHAPES).
const TOOL_SHAPES: u32 = 4;
const FAMILIES: &[&str] = &["gpt-oss", "qwen2.5", "qwen3", "qwen3-coder", "qwen3.5"];

pub fn on(cfg: &Value) -> bool {
    cfg.get("toolRecord") != Some(&Value::Bool(false))
}

fn file(data: &Path) -> PathBuf {
    data.join("tool-record.jsonl")
}

/// Which tool shapes are live, as a short stamp.
fn shape_stamp(cfg: &Value) -> String {
    let live: Vec<&str> = if cfg.get("toolSets") == Some(&Value::Bool(false)) { vec![] } else { FAMILIES.iter().copied().filter(|f| cfg.get("toolSets").and_then(|s| s.get(*f)) != Some(&Value::Bool(false))).collect() };
    format!("{TOOL_SHAPES}-{}", if live.is_empty() { "bob".to_string() } else { live.join("+") })
}

/// New tool shapes: the log so far goes to the archive. A log with no stamp yet just gets one.
fn new_shape_check(data: &Path, stamp: &str, day: &str) -> std::io::Result<()> {
    let sf = data.join("tool-record.shape");
    let was = std::fs::read_to_string(&sf).unwrap_or_default().trim().to_string();
    if was == stamp {
        return Ok(());
    }
    let f = file(data);
    if !was.is_empty() && f.exists() {
        let dir = data.join("tool-record-archive");
        std::fs::create_dir_all(&dir)?;
        let base = format!("tool-record-{day}-shape-{}", jsre::replace(r"[^\w+.-]", "g", &was, "_"));
        let to = (1..).map(|n| dir.join(if n == 1 { format!("{base}.jsonl") } else { format!("{base}-{n}.jsonl") })).find(|p| !p.exists()).expect("a free name");
        std::fs::rename(&f, to)?;
    }
    std::fs::write(sf, format!("{stamp}\n"))
}

fn clip(s: &str, n: usize) -> String {
    if js::len16(s) > n { format!("{}…", js::slice(s, n)) } else { s.to_string() }
}

fn tail(s: &str, n: usize) -> String {
    let t = js::trim(s);
    let len = js::len16(t);
    if len > n { format!("…{}", js::slice_from(t, len - n)) } else { t.to_string() }
}

/// What a call was made in: the job, the message it answers, and the model's thinking just before it.
pub struct Call<'a> {
    pub job: &'a str,
    pub turn: &'a str,
    pub ask: &'a str,
    pub thought: &'a str,
    pub now: i64,
}

/// The fixed entry for one call.
fn entry_of(name: &str, args: &Value, text: &str, c: &Call) -> Value {
    let ok = if jsre::test(r"^The user said no|said no to this", "i", text) { json!("declined") } else { json!(!jsre::test(r"^Error:|^\(?Not run:", "", text)) };
    let plan: Vec<String> = super::guards::asked_steps(c.ask).iter().take(PLAN).map(|s| clip(s, 120)).collect();
    json!({
        "at": c.now, "job": c.job, "turn": c.turn, "ask": clip(c.ask, ASK), "plan": plan, "tool": name,
        "args": clip(&args.as_str().map_or_else(|| args.to_string(), str::to_string), ARGS),
        "ok": ok, "result": clip(text, RESULT), "thought": tail(c.thought, THOUGHT)
    })
}

/// Adds one entry, after every tool call. A log that can't be written never breaks a job.
pub fn keep(cfg: &Value, data: &Path, m: Option<&Machine>, name: &str, args: &Value, text: &str, c: &Call) {
    if !on(cfg) || name.is_empty() || NOT_KEPT.contains(&name) {
        return;
    }
    let f = file(data);
    let _ = std::fs::create_dir_all(data);
    let _ = new_shape_check(data, &shape_stamp(cfg), &day(m, c.now)[..10]);
    let line = format!("{}\n", entry_of(name, args, text, c));
    let _ = crate::saving::one_writer(&f, || -> std::io::Result<()> {
        std::fs::OpenOptions::new().create(true).append(true).open(&f)?.write_all(line.as_bytes())?;
        if std::fs::metadata(&f)?.len() as usize > KEEP * 6000 {
            let all = read(data);
            let from = all.len().saturating_sub(KEEP);
            std::fs::write(&f, all[from..].iter().map(|e| format!("{e}\n")).collect::<String>())?;
        }
        Ok(())
    });
}

fn read(data: &Path) -> Vec<Value> {
    let text = std::fs::read(file(data)).unwrap_or_default();
    let mut all: Vec<Value> = String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    // The file is let grow past 500 between trims; only the newest 500 are read.
    all.drain(..all.len().saturating_sub(KEEP));
    all
}

fn s(e: &Value, k: &str) -> String {
    js::string_or_empty(e.get(k))
}

/// The entries asked for, newest first. job: "this" (the current one), "last" (the one before), or an id.
fn find(data: &Path, args: &Value, job_now: &str) -> Vec<Value> {
    let mut all = read(data);
    let given = |k: &str| s(args, k);
    let job = given("job");
    let want = match job.as_str() {
        "this" => job_now.to_string(),
        "last" => all.iter().rev().map(|e| s(e, "job")).find(|j| !j.is_empty() && j != job_now).unwrap_or_default(),
        _ => job.clone(),
    };
    if !job.is_empty() {
        // An id may be given as the log shows it, by its first 8 characters.
        all.retain(|e| !want.is_empty() && (s(e, "job") == want || (want.len() >= 8 && s(e, "job").starts_with(&want))));
    }
    let tool = given("tool");
    if !tool.is_empty() {
        all.retain(|e| s(e, "tool") == tool || s(e, "tool").starts_with(&format!("{tool}:")));
    }
    match given("outcome").as_str() {
        "missed" => all.retain(|e| e["ok"] == false),
        "worked" => all.retain(|e| e["ok"] == true),
        _ => {}
    }
    let words = given("words").to_lowercase();
    if !words.is_empty() {
        all.retain(|e| ["ask", "args", "result", "thought"].map(|k| s(e, k)).join(" ").to_lowercase().contains(&words));
    }
    let n = js::number(args.get("last"));
    let n = if n.is_nan() || n == 0.0 { 5 } else { n.clamp(1.0, 10.0) as usize };
    all.reverse();
    all.truncate(n);
    all
}

/// "2026-03-14 09:26" on this computer's clock (UTC where it isn't known).
fn day(m: Option<&Machine>, ms: i64) -> String {
    let l = days::split(ms, m.map_or(0, |m| (m.local_offset)(ms)));
    format!("{} {:02}:{:02}", days::ymd(&l), l.h, l.mi)
}

fn show(e: &Value, m: Option<&Machine>) -> String {
    let how = match &e["ok"] {
        Value::Bool(true) => "worked",
        Value::String(_) => "the user said no",
        _ => "missed",
    };
    let job = s(e, "job");
    let mut out = vec![format!("— {} · {} · {how}{}", day(m, js::number(e.get("at")) as i64), s(e, "tool"), if job.is_empty() { String::new() } else { format!(" · job {}", js::slice(&job, 8)) })];
    if !s(e, "ask").is_empty() {
        out.push(format!("Asked: {}", s(e, "ask")));
    }
    let plan: Vec<&str> = e["plan"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !plan.is_empty() {
        out.push(format!("Steps read from the ask: {}", plan.join(" / ")));
    }
    let thought = s(e, "thought");
    out.push(format!("Thinking just before: {}", if thought.is_empty() { "(none saved)" } else { &thought }));
    out.push(format!("Inputs: {}", s(e, "args")));
    out.push(format!("Result: {}", s(e, "result")));
    out.join("\n")
}

pub fn run(cfg: &Value, data: &Path, m: Option<&Machine>, args: &Value, job_now: &str) -> String {
    if !on(cfg) {
        return "The tool call log is off (Settings, Tools, Tool call log), so there's nothing saved to look at.".into();
    }
    let found = find(data, args, job_now);
    if found.is_empty() {
        let (tool, outcome) = (s(args, "tool"), s(args, "outcome"));
        let of = if tool.is_empty() { String::new() } else { format!(" for {tool}") };
        let that = if outcome.is_empty() || outcome == "any" { String::new() } else { format!(" that {outcome}") };
        return format!("Nothing in the tool record{of}{that}. Say so; don't guess a reason.");
    }
    let n = found.len();
    format!("The tool record (saved by the app as it happened, {n} entr{}, newest first):\n{}", if n == 1 { "y" } else { "ies" }, found.iter().map(|e| show(e, m)).collect::<Vec<_>>().join("\n"))
}

pub fn summary(args: &Value) -> String {
    let (tool, outcome) = (s(args, "tool"), s(args, "outcome"));
    format!("record: {}{}", if tool.is_empty() { "tools" } else { &tool }, if outcome.is_empty() || outcome == "any" { String::new() } else { format!(" ({outcome})") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(job: &'static str, now: i64) -> Call<'static> {
        Call { job, turn: "t", ask: "Read my file", thought: "The path is on the desktop.", now }
    }

    #[test]
    fn calls_are_kept_and_found_again() {
        let d = std::env::temp_dir().join(format!("ls-record-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let cfg = json!({});
        let t = 1_773_480_360_000;
        keep(&cfg, &d, None, "read_file", &json!({ "path": "/a" }), "Error: no such file", &at("job-one-1", t));
        keep(&cfg, &d, None, "read_file", &json!({ "path": "/b" }), "hello", &at("job-two-2", t + 1));
        keep(&cfg, &d, None, "write_file", &json!({}), "The user said no. Do not try again.", &at("job-two-2", t + 2));
        keep(&cfg, &d, None, "read_email", &json!({}), "Dear you", &at("job-two-2", t + 3));
        keep(&json!({ "toolRecord": false }), &d, None, "read_file", &json!({}), "x", &at("job-two-2", t + 4));
        let ask = |a: Value| run(&cfg, &d, None, &a, "job-two-2");
        let missed = ask(json!({ "outcome": "missed" }));
        assert_eq!(missed, "The tool record (saved by the app as it happened, 1 entry, newest first):\n— 2026-03-14 09:26 · read_file · missed · job job-one-\nAsked: Read my file\nThinking just before: The path is on the desktop.\nInputs: {\"path\":\"/a\"}\nResult: Error: no such file");
        assert!(ask(json!({ "job": "this" })).contains("2 entries") && ask(json!({ "job": "this" })).contains("the user said no"));
        assert!(ask(json!({ "job": "last" })).contains("job job-one-"));
        assert!(ask(json!({ "words": "HELLO" })).contains("worked"));
        assert_eq!(ask(json!({ "tool": "print", "outcome": "worked" })), "Nothing in the tool record for print that worked. Say so; don't guess a reason.");
        assert!(!std::fs::read_to_string(file(&d)).unwrap().contains("Dear you"));
        // Other tool shapes: a fresh log, the old one kept in the archive.
        keep(&json!({ "toolSets": false }), &d, None, "calculate", &json!({}), "2", &at("j", t));
        assert_eq!(read(&d).len(), 1);
        assert!(d.join("tool-record-archive/tool-record-2026-03-14-shape-4-gpt-oss+qwen2.5+qwen3+qwen3-coder+qwen3.5.jsonl").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
