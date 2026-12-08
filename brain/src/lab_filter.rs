// The lesson filter, the hand review and the training guards (Lightsmith only; no Bob counterpart). Lab gap list items
// 7, 8 and 9 (Bob repo, app/model-lab/tutorials/gaps.md).
//
// - The filter scores every lesson of a set with a list of checks (`CHECKS`) and shows passed, failed and not-scored
//   counts. A lesson passes only when every check passes. Today only "Clean tool calls" has a rule (Clean's own rule
//   from clean-lessons.mjs: a lesson that calls a tool its own tool list doesn't offer fails). "Job done well" and
//   "Right answer" are plug-in points that answer "not scored" until the Models project sends their rules.
// - The hand review marks a lesson right or wrong. A wrong mark fails the lesson; a right mark passes a lesson the
//   checks could not score (a failed check still fails it). The marks live in <lab>/lesson-reviews/<set>.json, and a
//   copy in Clean's own form ({ wrong: [{ folder, idea, why }] }) in <set>.clean.json, which Clean then reads.
// - Guards: a NEVER-TRAIN file in a set's folder (the tag step outputs already use) marks the set "never train"; and
//   a lesson whose first ask matches a held-out test job (<lab>/guards/held-out.jsonl) fails the filter. Both stop the
//   training starts that take a lesson set (Forge plan, Make a brain recipes, the protocol's Pairs step).
//
// Matching a held-out job is a placeholder rule until Models sends theirs: the first user message, lower-cased, runs
// of non-word characters as one space, the first 200 characters (the same key Clean uses to find repeated prompts).
//
// Group "lab-filter" (off by default). This computer only, like the set viewer.

use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_jobs::{body, find_set, not_local, read_jsonl};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The filter's counts, written into the set's folder each time the set is scored ({ passed, failed, unscored, total,
/// at, rulesReady }), for the run lineage's ledger to read. Left out of the set's content id.
pub const SUMMARY: &str = "filter.json";

/// The tag file that marks a folder "never train" (also written by lab_steps.rs for study-only step outputs).
pub const NEVER_TRAIN: &str = "NEVER-TRAIN";

/// What one check says about one lesson.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Pass,
    Fail(String),
    /// The check has no rule yet, or can't read this lesson.
    Unscored(String),
}

/// One check of the filter. `ready` is false while its rule is still to come from the Models project.
pub struct Check {
    pub id: &'static str,
    pub label: &'static str,
    pub ready: bool,
    pub judge: fn(&Value, &Tools) -> Verdict,
}

/// The filter's checks, in the order the page shows them. Models' rules plug in here.
pub const CHECKS: &[Check] = &[
    Check { id: "tools", label: "Clean tool calls", ready: true, judge: clean_tool_calls },
    Check { id: "job", label: "Job done well", ready: false, judge: rule_to_come },
    Check { id: "answer", label: "Right answer", ready: false, judge: rule_to_come },
];

const TO_COME: &str = "Rule not added yet: it comes from the Models project.";

fn rule_to_come(_: &Value, _: &Tools) -> Verdict {
    Verdict::Unscored(TO_COME.into())
}

/// The tool lists of a set (its toolsets*.json files, merged): list name to the names of the tools it offers.
#[derive(Default)]
pub struct Tools(HashMap<String, HashSet<String>>);

impl Tools {
    pub fn read(dir: &Path) -> Tools {
        let mut out = HashMap::new();
        let mut names: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        for n in names.iter().filter(|n| n.starts_with("toolsets") && n.ends_with(".json")) {
            let Some(Value::Object(sets)) = js::read_json_strict(&dir.join(n)) else { continue };
            for (k, v) in sets {
                let offered = v.get("tools").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.get("function").and_then(|f| f.get("name")).and_then(Value::as_str)).map(str::to_string).collect();
                out.insert(k, offered);
            }
        }
        Tools(out)
    }
}

/// clean-lessons.mjs's rule: every tool call of an answer names a tool its own tool list (the message's `set`) offers.
/// A lesson with tool calls whose tool list isn't in the folder can't be checked.
fn clean_tool_calls(l: &Value, tools: &Tools) -> Verdict {
    let mut unknown = false;
    for m in l.get("messages").and_then(Value::as_array).into_iter().flatten().filter(|m| m.get("role") == Some(&json!("assistant"))) {
        let calls: Vec<&Value> = m.get("tool_calls").and_then(Value::as_array).into_iter().flatten().collect();
        if calls.is_empty() {
            continue;
        }
        let set = m.get("set").and_then(Value::as_str).unwrap_or("");
        let Some(offered) = tools.0.get(set) else {
            unknown = true;
            continue;
        };
        for c in calls {
            let name = c.get("function").and_then(|f| f.get("name")).and_then(Value::as_str).unwrap_or("");
            if !offered.contains(name) {
                return Verdict::Fail(format!("Calls {}, which its tool list doesn't offer.", if name.is_empty() { "a tool with no name" } else { name }));
            }
        }
    }
    if unknown {
        Verdict::Unscored("Its tool list isn't in the set's folder, so its tool calls can't be checked.".into())
    } else {
        Verdict::Pass
    }
}

// ---------------------------------------------------------------- guards

/// Why a set is marked never train ("" when the tag file says nothing), or None when it isn't.
pub fn never_train(set_dir: &Path) -> Option<String> {
    let f = set_dir.join(NEVER_TRAIN);
    js::exists(&f).then(|| std::fs::read_to_string(&f).map(|t| t.trim().to_string()).unwrap_or_default())
}

/// The held-out test jobs' list: <lab>/guards/held-out.jsonl.
pub fn held_out_file(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("guards").join("held-out.jsonl")
}

/// The first user message of a lesson (or a held-out line's `prompt`/`ask`, for a list written by hand).
fn first_ask(l: &Value) -> String {
    if let Some(m) = l.get("messages").and_then(Value::as_array).and_then(|a| a.iter().find(|m| m.get("role") == Some(&json!("user")))) {
        return js::string_or_empty(m.get("content"));
    }
    ["prompt", "ask"].iter().find_map(|k| l.get(*k).and_then(Value::as_str)).unwrap_or("").to_string()
}

/// clean-lessons.mjs norm: lower case, runs of non-word characters as one space, trimmed, 200 characters at most.
pub fn ask_key(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            out.push(c);
            gap = false;
        } else {
            gap = true;
        }
    }
    out.chars().take(200).collect::<String>().trim_end().to_string()
}

/// The keys of the held-out test jobs (empty when there's no list yet).
pub fn held_out_keys(cfg: &Value) -> HashSet<String> {
    read_jsonl(&held_out_file(cfg)).iter().map(|l| ask_key(&first_ask(l))).filter(|k| !k.is_empty()).collect()
}

/// What stops a set being taught: its never-train mark, and lessons that match a held-out test job. Training starts
/// add these to their problems.
pub fn train_problems(cfg: &Value, name: &str, lessons_file: &Path) -> Vec<String> {
    let dir = lessons_file.parent().unwrap_or(Path::new(""));
    let mut out = vec![];
    if let Some(why) = never_train(dir) {
        out.push(format!("{name} is marked never train{}. Pick another set, or clear the mark in Dataset filter.", if why.is_empty() { String::new() } else { format!(" ({})", js::slice(&why, 200)) }));
    }
    let keys = held_out_keys(cfg);
    if !keys.is_empty() {
        let n = read_jsonl(lessons_file).iter().filter(|l| keys.contains(&ask_key(&first_ask(l)))).count();
        if n > 0 {
            out.push(format!("{name} has {n} lesson{} that match{} a held-out test job. Held-out jobs are for testing only: remove {} first (Dataset filter shows which).", plural(n), if n == 1 { "es" } else { "" }, if n == 1 { "it" } else { "them" }));
        }
    }
    out
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

// ---------------------------------------------------------------- hand review

fn review_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("lesson-reviews")
}

/// The hand review of a set: idea to { mark: "right" | "wrong", why, at }.
pub fn review_of(cfg: &Value, set_id: &str) -> Map<String, Value> {
    match js::read_json_strict(&review_dir(cfg).join(format!("{set_id}.json"))) {
        Some(Value::Object(mut o)) => match o.remove("marks") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

/// Clean's form of a set's hand review (<lab>/lesson-reviews/<set>.clean.json), when it marks any lesson wrong.
pub fn clean_review_file(cfg: &Value, set_id: &str) -> Option<PathBuf> {
    let f = review_dir(cfg).join(format!("{set_id}.clean.json"));
    js::exists(&f).then_some(f)
}

fn write_atomic(f: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = PathBuf::from(format!("{}.part", f.display()));
    std::fs::write(&part, text)?;
    std::fs::rename(&part, f)
}

fn save_review(cfg: &Value, set_id: &str, marks: &Map<String, Value>) -> std::io::Result<()> {
    let dir = review_dir(cfg);
    write_atomic(&dir.join(format!("{set_id}.json")), &(serde_json::to_string_pretty(&json!({ "set": set_id, "marks": marks })).unwrap_or_default() + "\n"))?;
    let wrong: Vec<Value> = marks
        .iter()
        .filter(|(_, m)| m.get("mark") == Some(&json!("wrong")))
        .map(|(idea, m)| json!({ "folder": set_id, "idea": idea, "why": js::or(m.get("why").filter(|w| truthy(Some(w))), &json!("Marked wrong by hand.")) }))
        .collect();
    let clean = dir.join(format!("{set_id}.clean.json"));
    if wrong.is_empty() {
        match std::fs::remove_file(&clean) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        write_atomic(&clean, &(serde_json::to_string_pretty(&json!({ "wrong": wrong })).unwrap_or_default() + "\n"))
    }
}

// ---------------------------------------------------------------- scoring

/// A lesson's key: its idea, or its place in the file when it has none.
fn key_of(l: &Value, i: usize) -> String {
    match l.get("idea").filter(|v| truthy(Some(v))) {
        Some(v) => js::string(Some(v)),
        None => format!("#{}", i + 1),
    }
}

fn verdict_json(v: &Verdict) -> Value {
    match v {
        Verdict::Pass => json!({ "state": "passed" }),
        Verdict::Fail(w) => json!({ "state": "failed", "why": w }),
        Verdict::Unscored(w) => json!({ "state": "unscored", "why": w }),
    }
}

/// One lesson scored: each check, the hand mark, the held-out guard, and the outcome with its reasons.
pub fn score(l: &Value, i: usize, tools: &Tools, marks: &Map<String, Value>, held: &HashSet<String>) -> Value {
    let key = key_of(l, i);
    let verdicts: Vec<(&Check, Verdict)> = CHECKS.iter().map(|c| (c, (c.judge)(l, tools))).collect();
    let mark = marks.get(&key).cloned().unwrap_or(Value::Null);
    let mark_word = mark.get("mark").and_then(Value::as_str).unwrap_or("");
    let held_out = !held.is_empty() && held.contains(&ask_key(&first_ask(l)));
    let mut fails: Vec<String> = vec![];
    if held_out {
        fails.push("Matches a held-out test job.".into());
    }
    if mark_word == "wrong" {
        let why = mark.get("why").and_then(Value::as_str).filter(|w| !w.is_empty()).unwrap_or("no reason given");
        fails.push(format!("Marked wrong by hand: {why}"));
    }
    fails.extend(verdicts.iter().filter_map(|(c, v)| if let Verdict::Fail(w) = v { Some(format!("{}: {w}", c.label)) } else { None }));
    let unscored = verdicts.iter().any(|(_, v)| matches!(v, Verdict::Unscored(_)));
    let state = if !fails.is_empty() {
        "failed"
    } else if mark_word == "right" || !unscored {
        "passed"
    } else {
        "unscored"
    };
    let msgs = l.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
    let answer = msgs.iter().rev().find(|m| m.get("role") == Some(&json!("assistant")) && truthy(m.get("content"))).map(|m| js::string_or_empty(m.get("content"))).unwrap_or_default();
    let answer = answer.rsplit("</think>").next().unwrap_or("").trim().to_string();
    let calls: Vec<Value> = msgs.iter().flat_map(|m| m.get("tool_calls").and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|c| c.get("function").and_then(|f| f.get("name")).cloned()).collect();
    let mut checks = Map::new();
    for (c, v) in &verdicts {
        checks.insert(c.id.into(), verdict_json(v));
    }
    json!({
        "key": key, "job": js::or(l.get("job"), &json!("")), "ask": js::slice(&first_ask(l), 1500), "answer": js::slice(&answer, 3000),
        "tools": calls, "checks": checks, "mark": mark_word, "why": mark.get("why").cloned().unwrap_or(json!("")),
        "heldOut": held_out, "state": state, "reasons": fails,
    })
}

/// The lessons of a set that pass the filter, in file order (for jobs that teach only passed lessons, such as heal).
pub fn passed_lessons(cfg: &Value, set_id: &str) -> Option<Vec<Value>> {
    let set = find_set(cfg, set_id)?;
    let sid = js::string(set.get("id"));
    let file = PathBuf::from(js::string(set.get("file")));
    let tools = Tools::read(file.parent().unwrap_or(Path::new("")));
    let (marks, held) = (review_of(cfg, &sid), held_out_keys(cfg));
    Some(read_jsonl(&file).into_iter().enumerate().filter(|(i, l)| score(l, *i, &tools, &marks, &held)["state"] == "passed").map(|(_, l)| l).collect())
}

fn checks_view() -> Value {
    Value::Array(CHECKS.iter().map(|c| json!({ "id": c.id, "label": c.label, "ready": c.ready, "note": if c.ready { "" } else { TO_COME } })).collect())
}

/// The sets as the filter lists them, each with its never-train mark.
fn sets_view(cfg: &Value) -> Vec<Value> {
    crate::lab::lesson_sets(cfg)
        .into_iter()
        .map(|s| {
            let dir = PathBuf::from(js::string(s.get("file"))).parent().map(Path::to_path_buf).unwrap_or_default();
            let nt = never_train(&dir);
            json!({ "id": s["id"], "name": s["name"], "count": s["count"], "neverTrain": nt.is_some(), "neverTrainWhy": nt.unwrap_or_default() })
        })
        .collect()
}

/// POST /api/lab/filter { id?, show?, from?, limit? }: with no id, the sets and the checks; with one, that set scored.
/// `show` is "all" (default), "passed", "failed", "unscored" or "unreviewed" (no hand mark yet).
pub fn filter(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let bd = body(c);
    let held = held_out_keys(&cfg);
    let mut out = json!({ "sets": sets_view(&cfg), "checks": checks_view(), "heldOutJobs": held.len(), "heldOutFile": js::ps(&held_out_file(&cfg)) });
    let id = js::string_or_empty(get(&bd, "id"));
    if id.is_empty() {
        return Reply::ok(out);
    }
    let Some(set) = find_set(&cfg, &id) else {
        return Reply::err(400, "That lesson set isn't here any more.");
    };
    let sid = js::string(set.get("id"));
    let file = PathBuf::from(js::string(set.get("file")));
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let tools = Tools::read(&dir);
    let marks = review_of(&cfg, &sid);
    let all: Vec<Value> = read_jsonl(&file).iter().enumerate().map(|(i, l)| score(l, i, &tools, &marks, &held)).collect();
    let count = |st: &str| all.iter().filter(|x| x["state"] == st).count();
    let show = js::str_in(get(&bd, "show"), &["all", "passed", "failed", "unscored", "unreviewed"]).unwrap_or("all");
    let hit: Vec<&Value> = all.iter().filter(|x| show == "all" || (show == "unreviewed" && x["mark"] == "") || x["state"] == show).collect();
    let from = (js::number(get(&bd, "from")).max(0.0) as usize).min(hit.len());
    let limit = { let n = js::number(get(&bd, "limit")); if n.is_finite() && n >= 1.0 { (n as usize).min(200) } else { 20 } };
    let nt = never_train(&dir);
    let o = out.as_object_mut().unwrap();
    o.insert("set".into(), json!({ "id": sid, "name": set["name"], "neverTrain": nt.is_some(), "neverTrainWhy": nt.unwrap_or_default() }));
    o.insert("counts".into(), json!({
        "total": all.len(), "passed": count("passed"), "failed": count("failed"), "unscored": count("unscored"),
        "heldOut": all.iter().filter(|x| x["heldOut"] == true).count(),
        "right": all.iter().filter(|x| x["mark"] == "right").count(), "wrong": all.iter().filter(|x| x["mark"] == "wrong").count(),
    }));
    let summary = json!({ "passed": count("passed"), "failed": count("failed"), "unscored": count("unscored"), "total": all.len(), "at": js::iso_time(js::now_ms()), "rulesReady": CHECKS.iter().all(|c| c.ready) });
    if let Err(e) = write_atomic(&dir.join(SUMMARY), &(serde_json::to_string_pretty(&summary).unwrap_or_default() + "\n")) {
        return Reply::err(500, &e.to_string());
    }
    o.insert("show".into(), json!(show));
    o.insert("found".into(), json!(hit.len()));
    o.insert("from".into(), json!(from));
    o.insert("lessons".into(), Value::Array(hit.into_iter().skip(from).take(limit).cloned().collect()));
    Reply::ok(out)
}

/// POST /api/lab/filter/mark { id, key, mark: "right" | "wrong" | "clear", why? }: the hand review of one lesson.
pub fn mark(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let bd = body(c);
    let Some(set) = find_set(&cfg, &js::string_or_empty(get(&bd, "id"))) else {
        return Reply::err(400, "That lesson set isn't here any more.");
    };
    let sid = js::string(set.get("id"));
    let key = js::string_or_empty(get(&bd, "key"));
    if key.is_empty() {
        return Reply::err(400, "Say which lesson.");
    }
    let Some(word) = js::str_in(get(&bd, "mark"), &["right", "wrong", "clear"]) else {
        return Reply::err(400, "Mark it right or wrong, or clear the mark.");
    };
    let mut marks = review_of(&cfg, &sid);
    if word == "clear" {
        marks.shift_remove(&key);
    } else {
        let why = js::slice(js::trim(&js::string_or_empty(get(&bd, "why"))), 500);
        marks.insert(key.clone(), json!({ "mark": word, "why": why, "at": js::iso_time(js::now_ms()) }));
    }
    if let Err(e) = save_review(&cfg, &sid, &marks) {
        return Reply::err(500, &e.to_string());
    }
    Reply::ok(json!({ "ok": true, "key": key, "mark": if word == "clear" { "" } else { word }, "right": marks.values().filter(|m| m["mark"] == "right").count(), "wrong": marks.values().filter(|m| m["mark"] == "wrong").count() }))
}

/// POST /api/lab/filter/never-train { id, on, why? }: marks a set never train (writes NEVER-TRAIN in its folder), or
/// clears the mark.
pub fn never_train_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let bd = body(c);
    let Some(set) = find_set(&cfg, &js::string_or_empty(get(&bd, "id"))) else {
        return Reply::err(400, "That lesson set isn't here any more.");
    };
    let dir = PathBuf::from(js::string(set.get("file"))).parent().map(Path::to_path_buf).unwrap_or_default();
    let f = dir.join(NEVER_TRAIN);
    let on = get(&bd, "on") == Some(&json!(true));
    let r = if on {
        let why = js::slice(js::trim(&js::string_or_empty(get(&bd, "why"))), 500);
        let text = if why.is_empty() { "Never teach this set. Study or test it only.".to_string() } else { why };
        write_atomic(&f, &(text + "\n"))
    } else {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    if let Err(e) = r {
        return Reply::err(500, &e.to_string());
    }
    Reply::ok(json!({ "ok": true, "id": set["id"], "neverTrain": on }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Tools {
        let mut m = HashMap::new();
        m.insert("main".to_string(), ["web_search".to_string()].into_iter().collect());
        Tools(m)
    }

    #[test]
    fn ask_key_is_cleans_norm() {
        assert_eq!(ask_key("  What's the  WEATHER, today?! "), "what s the weather today");
        assert_eq!(ask_key("---"), "");
        assert_eq!(ask_key(&"a".repeat(300)).len(), 200);
    }

    #[test]
    fn tool_calls_must_be_offered() {
        let good = json!({ "messages": [{ "role": "assistant", "set": "main", "tool_calls": [{ "function": { "name": "web_search" } }] }] });
        let bad = json!({ "messages": [{ "role": "assistant", "set": "main", "tool_calls": [{ "function": { "name": "read_file" } }] }] });
        let lost = json!({ "messages": [{ "role": "assistant", "set": "other", "tool_calls": [{ "function": { "name": "x" } }] }] });
        let none = json!({ "messages": [{ "role": "assistant", "content": "hi" }] });
        assert_eq!(clean_tool_calls(&good, &tools()), Verdict::Pass);
        assert!(matches!(clean_tool_calls(&bad, &tools()), Verdict::Fail(w) if w.contains("read_file")));
        assert!(matches!(clean_tool_calls(&lost, &tools()), Verdict::Unscored(_)));
        assert_eq!(clean_tool_calls(&none, &tools()), Verdict::Pass);
    }

    #[test]
    fn outcomes_from_checks_marks_and_held_out() {
        let l = json!({ "idea": "a", "messages": [{ "role": "user", "content": "Hello there" }, { "role": "assistant", "content": "<think>x</think> Hi" }] });
        let none = Map::new();
        let held = HashSet::new();
        // Two checks have no rule yet, so an unmarked lesson isn't scored.
        let s = score(&l, 0, &tools(), &none, &held);
        assert_eq!(s["state"], "unscored");
        assert_eq!(s["answer"], "Hi");
        // A right mark passes it; a wrong mark fails it.
        let mut marks = Map::new();
        marks.insert("a".into(), json!({ "mark": "right" }));
        assert_eq!(score(&l, 0, &tools(), &marks, &held)["state"], "passed");
        marks.insert("a".into(), json!({ "mark": "wrong", "why": "made up" }));
        let s = score(&l, 0, &tools(), &marks, &held);
        assert_eq!(s["state"], "failed");
        assert_eq!(s["reasons"][0], "Marked wrong by hand: made up");
        // A held-out match fails it even when marked right.
        marks.insert("a".into(), json!({ "mark": "right" }));
        let held: HashSet<String> = [ask_key("hello, THERE")].into_iter().collect();
        let s = score(&l, 0, &tools(), &marks, &held);
        assert_eq!((s["state"].as_str(), s["heldOut"].as_bool()), (Some("failed"), Some(true)));
        // A lesson with no idea is keyed by its place.
        assert_eq!(score(&json!({ "messages": [] }), 4, &tools(), &none, &HashSet::new())["key"], "#5");
    }
}
