// Self-improvement: the model works on its own weak points, in runs the person schedules. A weak point is one kind of
// practice question (the <kind> in p-<kind>-01); the worst comes first, its first fix is a small edit to the skill, and a
// finished one is not gone through again. This file holds the stack of work, the schedule, what waits for
// the person's yes, and the routes behind the Lab's Self-improvement page. improve_rules.rs says what is kept; improve_run.rs is the run itself, a program of
// its own (bob-core --improve) that the desktop's job queue (ops/job-queue) starts and stops.
//
// Who writes what, all in <home>/improve/ (closed to the assistant's file tools, run_tools.rs is_sensitive_in):
// - tests/ practice.jsonl, hidden.jsonl, rules.json, fixes.json: the question sets and rules (docs/improve-sets.md). Only read here.
// - choices.json: the person's: weak points left out, answers to proposals, the scheduled run.
// - record.json, work/, run.json, speed.json, hidden-results.json: the run's own. The last holds the numbers of the hidden tests
//   for the person; the model that writes the edits is told only how each came out. It writes nowhere else. A skill goes live only through `post_decide`,
//   which the page's button calls.
//
// The method and its numbers come from the Models project (their LOOP.md and RULES.md). Repairing the model's
// weights is done there, outside the app, and the stack says so. Lessons are in improve_lessons.rs.

use crate::improve_rules::{rules_of, sentence, Rules};
use crate::trial::{cases, Case};
use crate::{improve_lessons, js, skill_versions, skills, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Edits tried for one weak point before it needs lessons instead.
pub const TRIES: usize = 3;

pub fn dir(home: &Home) -> PathBuf {
    home.agent_dir.join("improve")
}

pub fn read(home: &Home, file: &str) -> Value {
    js::read_json(&dir(home).join(file)).filter(Value::is_object).unwrap_or(json!({}))
}

pub fn write(home: &Home, file: &str, v: &Value) -> Result<(), String> {
    let f = dir(home).join(file);
    std::fs::create_dir_all(dir(home)).and_then(|_| crate::saving::save_json(&f, v, 2)).map_err(|e| format!("{}: {e}", f.display()))
}

pub fn key(parts: &[&str]) -> String {
    crate::hash::sha256_hex(parts.join("\u{1f}").as_bytes())[..16].to_string()
}

// ---- the question sets and the rules ---------------------------------------------------------------------------------

pub struct Sets {
    pub practice: Vec<Case>,
    pub hidden: Vec<Case>,
    /// lesson-questions.jsonl: what lessons are made from.
    pub lessons: Vec<Case>,
    pub rules: Option<Rules>,
    /// fixes.json: what can go wrong with a change, and what helps (improve_needs.rs).
    pub fixes: Option<Value>,
    /// The files' fingerprints: another set makes a skill eligible again and a hidden set fresh again.
    pub practice_id: String,
    pub hidden_id: String,
}

/// The question sets. No practice set: nothing to run. No hidden set or rules yet: results are counted, nothing is proposed.
pub fn sets(home: &Home) -> Result<Sets, String> {
    let d = dir(home).join("tests");
    let text = |f: &str| std::fs::read_to_string(d.join(f)).map(|t| t.trim_start_matches('\u{feff}').to_string()).unwrap_or_default();
    let (p, h, r) = (text("practice.jsonl"), text("hidden.jsonl"), text("rules.json"));
    let (practice, hidden, lessons) = (cases(&p, "practice.jsonl")?, cases(&h, "hidden.jsonl")?, cases(&text("lesson-questions.jsonl"), "lesson-questions.jsonl")?);
    let mut ids = std::collections::HashSet::new();
    for c in practice.iter().chain(&hidden).chain(&lessons) {
        if c.check.is_none() || c.skill.is_empty() {
            return Err(format!("The question {} needs \"skill\" and \"check\".", c.id));
        }
        if !ids.insert(&c.id) {
            return Err(format!("Two questions have the id {}.", c.id));
        }
    }
    let rules = if r.trim().is_empty() { None } else { Some(rules_of(&serde_json::from_str::<Value>(&r).unwrap_or(Value::Null))?) };
    let f = text("fixes.json");
    let fixes = if f.trim().is_empty() { None } else { Some(serde_json::from_str::<Value>(&f).unwrap_or(Value::Null)) };
    fixes.as_ref().map_or(Ok(()), crate::improve_needs::table_ok)?;
    Ok(Sets { practice, hidden, lessons, rules, fixes, practice_id: key(&[&p]), hidden_id: key(&[&h]) })
}

// ---- the stack -------------------------------------------------------------------------------------------------------

pub fn model(cfg: &Value) -> String {
    cfg["models"]["bob"].as_str().unwrap_or("").trim().to_string()
}

/// What every result is kept under: the model's name and which file it is, so a repaired file under the same name counts as
/// another model.
pub fn model_id(cfg: &Value) -> String {
    let file = crate::library_facts::local_gguf(cfg, None).ok().map(PathBuf::from).and_then(|f| {
        let m = std::fs::metadata(&f).ok()?;
        Some(format!(" {} {} {:?}", f.file_name()?.to_string_lossy(), m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?))
    });
    model(cfg) + &file.unwrap_or_default()
}

/// A skill's present text as a whole file: the person's own, or the built-in one. None: no such skill.
pub fn skill_file(home: &Home, name: &str) -> Option<String> {
    skill_versions::own_text(home, name).or_else(|| skills::built_in_file(name).map(str::to_string))
}

/// The weak point a practice question belongs to: the <kind> in p-<kind>-01, or its skill when the id has none.
pub fn kind(c: &Case) -> &str {
    c.id.split_once('-').and_then(|(_, r)| r.rsplit_once('-')).map_or(c.skill.as_str(), |(k, _)| k)
}

/// "not-there" as "Not there".
pub fn title(kind: &str) -> String {
    let t = kind.replace('-', " ");
    let mut c = t.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The text a skill's next edit starts from: the version waiting for the person's yes, so that finds add up while it
/// waits, else the one in use.
pub fn base(home: &Home, record: &Value, choices: &Value, skill: &str) -> Option<String> {
    let live = skill_file(home, skill)?;
    Some(waiting(record, choices).iter().rev().find(|p| p["skill"] == skill && p["was"].as_str().is_some_and(|w| w.trim() == live.trim())).and_then(|p| p["text"].as_str().map(str::to_string)).unwrap_or(live))
}

/// Whether a weak point's state is an end: not gone through again unless something changed and its score fell.
pub fn finished(state: &str) -> bool {
    ["waiting for tap", "won", "needs lessons", "nothing wrong"].contains(&state)
}

/// The weak points there are questions for, in the file's order, each with its skill.
pub fn kinds(sets: &Sets) -> Vec<(&str, &str)> {
    let mut l: Vec<(&str, &str)> = Vec::new();
    for c in &sets.practice {
        if !l.iter().any(|x| x.0 == kind(c)) {
            l.push((kind(c), &c.skill));
        }
    }
    l
}

/// The work, in order: { kind, point?, title, state, says }. State: next (a run will do it), waiting (for the person's
/// yes), done, out (left out by the person), held (something is missing; `says` what).
pub fn stack(cfg: &Value, home: &Home, sets: &Sets) -> Vec<Value> {
    let (record, choices, model) = (read(home, "record.json"), read(home, "choices.json"), model_id(cfg));
    let mut out = Vec::new();
    let all = skills::all(home);
    let held = |r: &Rules, k: &str, skill: &str| {
        if !sets.hidden.iter().any(|c| c.skill == skill && kind(c) == k) {
            Some("Needs hidden questions of this kind (from the Models project).")
        } else if record["hiddenUses"][look_key(sets, skill)].as_u64().unwrap_or(0) >= r.hidden_uses {
            Some("The hidden test is worn out and needs new questions (from the Models project).")
        } else {
            None
        }
    };
    let checked = &record["check"];
    let fresh = checked["key"] == json!(check_key(&model, sets));
    if !sets.practice.is_empty() {
        let (state, says) = if fresh && checked["done"] == true { ("done", checked["says"].as_str().unwrap_or("").to_string()) } else if sets.rules.is_none() { ("held", "Needs the rules for a win (rules.json, from the Models project).".into()) } else { ("next", "The app against itself, to test the test. Then skills off against on.".into()) };
        out.push(json!({ "kind": "check", "title": "First checks", "state": state, "says": says }));
    }
    let mut points: Vec<(f64, Value)> = kinds(sets).into_iter().map(|(k, skill)| {
        let p = &record["points"][k];
        let (right, asked) = (p["right"].as_u64().unwrap_or(0), p["asked"].as_u64().unwrap_or(0));
        let score = if asked == 0 { String::new() } else { format!("{right} of {asked} answers right. ") };
        let tried = p["tried"].as_array().map_or(0, Vec::len);
        let known = skills::find(&all, skill).filter(|s| s.name == skill);
        // "won" is the run's word for a win; the person's answer decides what it is called here.
        let answer = p["proposal"].as_str().map(|id| choices["answers"][id]["install"].clone()).unwrap_or(Value::Null);
        let (state, says) = if choices["out"].as_array().is_some_and(|l| l.contains(&json!(k))) {
            ("out", "Left out.".to_string())
        } else if known.is_none() {
            ("held", format!("There is no skill named {skill}."))
        } else if known.is_some_and(|s| s.job.as_deref().is_some_and(|j| j != "bob")) {
            ("held", "The test runner uses the chat, which doesn't load this skill by itself yet.".into())
        } else if fresh && checked["broken"] == true {
            ("held", "On hold: the test gave the app a win against itself twice, so its results can't be trusted. Tell the Models project.".into())
        } else if sets.rules.as_ref().is_some_and(|r| due(p, &checks(&model, sets), sets, r).is_some() && held(r, k, skill).is_none()) {
            ("next", format!("{score}A promising edit gets another test, on questions it hasn't met."))
        } else if p["for"].as_str() == Some(checks(&model, sets).as_str()) && finished(p["state"].as_str().unwrap_or("")) {
            match p["state"].as_str().unwrap_or("") {
                "waiting for tap" if answer.is_null() => ("waiting", "A better version waits for your answer.".into()),
                "waiting for tap" if answer == true => ("done", "A better version is in use.".into()),
                "waiting for tap" => ("done", "You turned the better version down.".into()),
                "nothing wrong" => ("done", format!("{score}Nothing to fix.")),
                _ => ("lessons", format!("{score}No edit helped in {tried} tries, so it needs lessons.")),
            }
        } else if finished(p["state"].as_str().unwrap_or("")) && sets.rules.is_some() {
            ("next", format!("{score}The app, the model or the questions changed, so its score is measured again."))
        } else {
            match &sets.rules {
                None => ("held", "Needs the rules for a win (rules.json, from the Models project).".into()),
                Some(r) => match held(r, k, skill) {
                    Some(why) => ("held", format!("{score}{why}")),
                    None => ("next", format!("{score}{}", if tried == 0 { "Not tried yet.".to_string() } else { format!("{tried} of {TRIES} edits tried.") })),
                },
            }
        };
        // One that fell since the first version, or along the kept ones, goes before the others.
        let fell = record["front"][skill].as_array().is_some_and(|l| l.contains(&json!(k)));
        (if fell { -1.0 } else { 0.0 } + if asked == 0 { 2.0 } else { right as f64 / asked as f64 }, json!({ "kind": "point", "point": k, "skill": skill, "title": title(k), "state": state, "says": says }))
    }).collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.extend(points.into_iter().map(|p| p.1));
    let need: Vec<String> = out.iter().filter(|i| i["state"] == "lessons").filter_map(|i| i["title"].as_str().map(str::to_string)).collect();
    let n = improve_lessons::list(home, &choices).len();
    let hard = improve_lessons::read(home, "needs-teacher.jsonl").len();
    let have = format!("{n} lesson{} in the queue. {}", if n == 1 { "" } else { "s" }, if hard == 0 { String::new() } else { format!("{hard} question{} it never got right, for a stronger teacher.", if hard == 1 { "" } else { "s" }) });
    let left = lesson_questions(&model, &record, sets, &out).len();
    let (state, says) = if left > 0 {
        ("next", format!("For: {}. {left} questions to ask, {} times each. {have}", need.join(", "), improve_lessons::ASKS))
    } else if need.is_empty() {
        ("held", format!("Only for weak points that no edit fixed. There are none now. {have}"))
    } else if need.iter().any(|t| !sets.lessons.iter().any(|c| &title(kind(c)) == t)) {
        ("held", format!("For: {}. Needs lesson questions (from the Models project). {have}", need.join(", ")))
    } else {
        ("done", have)
    };
    out.push(json!({ "kind": "lessons", "title": "Queue of lessons", "state": state, "says": says.trim() }));
    out.push(json!({ "kind": "weights", "title": "Weight-space training", "state": "held", "says": "Done outside the app: the Models project makes a repaired model file, and the original stays. When you switch to it, the finished weak points are measured again." }));
    out
}

/// The promising edit of a weak point that can have another test: its place in `tried`. It needs a hidden set it hasn't met.
pub fn due(point: &Value, is: &str, sets: &Sets, rules: &Rules) -> Option<usize> {
    let state = point["state"].as_str().unwrap_or("");
    if point["for"] != json!(is) || !["open", "needs lessons"].contains(&state) || !point["trying"].is_null() {
        return None;
    }
    point["tried"].as_array()?.iter().position(|t| t["tier"] == "promising" && t["met"].as_array().is_some_and(|m| m.len() <= rules.more_tests && !m.contains(&json!(sets.hidden_id))))
}

/// How long the work ahead takes, in words, from the speed the runs have measured so far.
fn expected(home: &Home, model: &str, sets: &Sets, stack: &[Value]) -> String {
    let Some(r) = &sets.rules else { return String::new() };
    let speed = read(home, "speed.json");
    let (n, secs) = (speed["answers"].as_f64().unwrap_or(0.0), speed["secs"].as_f64().unwrap_or(0.0));
    let first = stack.iter().any(|i| i["kind"] == "check" && i["state"] == "next");
    let (p, h) = (sets.practice.len() as u64, sets.hidden.len() as u64);
    let checks = p * r.practice_rounds * 3 + h * CHECK_ROUNDS * 2;
    if speed["model"] != json!(model) || n < 20.0 || secs <= 0.0 {
        return format!("How long a run takes isn't known yet: the first one measures how fast your model answers.{}", if first { format!(" The first checks are up to {checks} answers.") } else { String::new() });
    }
    let time = |answers: u64| {
        let m = answers as f64 * secs / n / 60.0;
        if m < 90.0 { format!("{} minutes", m.ceil()) } else { format!("{:.1} hours", m / 60.0) }
    };
    let kinds = kinds(sets).len().max(1) as u64;
    // Practice, then the weak point's hidden questions; the other kinds only after a win.
    let (own, early) = (h / kinds, r.aim_rounds.iter().take(2).sum::<u64>());
    let dud = p / kinds * r.practice_rounds + own * early;
    let good = dud + (h - own) * r.other_rounds.iter().sum::<u64>();
    format!("At {:.0} answers an hour, measured on this PC: {}an edit that goes nowhere takes up to {}, one that helps about {}.", n * 3600.0 / secs, if first { format!("the first checks take up to {}, ", time(checks)) } else { String::new() }, time(dud), time(good))
}

/// Rounds of the whole hidden set in the first checks, skills off against on.
pub const CHECK_ROUNDS: u64 = 4;

/// The edits a run tried, the newest first, with what it kept from the hidden test for the person.
fn tries(record: &Value, results: &Value) -> Vec<Value> {
    let mut l: Vec<Value> = record["points"].as_object().into_iter().flatten().flat_map(|(k, p)| p["tried"].as_array().into_iter().flatten().filter(|t| t["edit"] != "").map(|t| {
        let is = t["tier"].as_str().unwrap_or("dropped");
        // The fix it needs is its label.
        let word = match (is, t["needs"]["label"].as_str()) { ("needs a fix", Some(l)) => format!("Needs {}", with_article(l)), _ => title(is) };
        json!({ "point": title(k), "edit": t["edit"], "tier": is, "word": word, "at": t["at"], "says": t["result"], "hidden": told(&results[t["change"].as_str().unwrap_or("")]) })
    })).collect();
    l.extend(results.as_object().into_iter().flat_map(|o| o.values()).filter(|r| r["point"].is_null()).map(|r| json!({ "point": r["title"], "edit": "", "tier": r["tier"], "word": if r["title"] == "Falling along the kept versions" { "Hint".into() } else { title(r["tier"].as_str().unwrap_or("")) }, "at": r["at"], "says": "", "hidden": told(r) })));
    l.sort_by_key(|t| -t["at"].as_i64().unwrap_or(0));
    l
}
/// "skill edit" as "a skill edit"; "training" stays.
pub fn with_article(fix: &str) -> String {
    if ["skill edit", "fact"].contains(&fix) { format!("a {fix}") } else { fix.to_string() }
}
/// How often the first label given to a held change named the fix that worked, once some are finished.
fn right_labels(record: &Value) -> String {
    let done: Vec<&Value> = record["points"].as_object().into_iter().flatten().flat_map(|p| p.1["tried"].as_array().into_iter().flatten()).map(|t| &t["needs"]).filter(|n| !n["worked"].is_null()).collect();
    let right = done.iter().filter(|n| n["worked"] == n["said"][0]).count();
    if done.is_empty() { String::new() } else { format!("The first fix named for a held change was right in {right} of {}.", done.len()) }
}
/// A hidden test's numbers in words: each check by its name.
fn told(r: &Value) -> Vec<String> {
    r["checks"].as_array().into_iter().flatten().map(|c| format!("{}: {}", title(c["name"].as_str().unwrap_or("")), sentence(&c["is"]))).collect()
}

/// The lesson questions still to ask, for the weak points `stack` says need lessons.
pub fn lesson_questions<'s>(model: &str, record: &Value, sets: &'s Sets, stack: &[Value]) -> Vec<&'s Case> {
    sets.lessons.iter().filter(|c| stack.iter().any(|i| i["state"] == "lessons" && i["point"] == kind(c)) && record["lessons"][key(&[model, &c.line])].is_null()).collect()
}

/// What a skill's looks at its hidden questions are counted under.
pub fn look_key(sets: &Sets, skill: &str) -> String {
    format!("{} {skill}", sets.hidden_id)
}

/// What a weak point's score holds for: another model, app or question set, and it is measured again.
pub fn checks(model: &str, sets: &Sets) -> String {
    key(&[model, build(), &sets.practice_id])
}

/// This program's own fingerprint: the run is the same program as the app's brain.
pub fn build() -> &'static str {
    static B: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    B.get_or_init(|| std::env::current_exe().ok().and_then(|p| crate::hash::sha256_file(&p).ok()).unwrap_or_default())
}

pub fn check_key(model: &str, sets: &Sets) -> String {
    key(&["check", model, &sets.practice_id, &sets.hidden_id])
}

/// The person's own skill files, whole, as the tests load them.
pub fn own_skills(home: &Home) -> Vec<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(skills::folder(home)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))).collect();
    files.sort();
    files.iter().filter_map(|p| std::fs::read_to_string(p).ok()).filter(|t| skills::parse(t).is_some()).collect()
}

/// Proposals with no answer yet, oldest first.
pub fn waiting(record: &Value, choices: &Value) -> Vec<Value> {
    record["proposals"].as_array().into_iter().flatten().filter(|p| choices["answers"][p["id"].as_str().unwrap_or("")].is_null()).cloned().collect()
}

// ---- the job queue ---------------------------------------------------------------------------------------------------

/// The job queue's folder, as its runner wrote it down when it started. None: no queue on this computer.
fn queue_dir(m: &Machine) -> Option<PathBuf> {
    let f = Path::new(m.env.get("LOCALAPPDATA")?).join("Lightsmith").join("job-queue.txt");
    let d = PathBuf::from(std::fs::read_to_string(f).ok()?.trim());
    d.join("jobs").is_dir().then_some(d)
}

/// The scheduled run as the queue has it: { id, start, end, state, says }. Null: none.
fn scheduled(m: &Machine, choices: &Value) -> Value {
    let job = &choices["job"];
    let (Some(id), Some(q)) = (job["id"].as_str(), queue_dir(m)) else { return Value::Null };
    let has = |f: &str| q.join(f).join(format!("{id}.json")).is_file();
    let status = js::read_json(&q.join("status.json")).unwrap_or(Value::Null);
    let ended = |f: &str, k: &str| js::read_json(&q.join(f).join(format!("{id}.json"))).and_then(|v| v[k].as_str().map(str::to_string)).unwrap_or_default();
    let (state, says) = if has("running") {
        ("running", String::new())
    } else if has("jobs") {
        let why = status["next"].as_array().into_iter().flatten().find(|x| x["id"] == id).and_then(|x| x["why"].as_str()).unwrap_or("").to_string();
        ("waiting", why)
    } else if has("done") {
        ("done", ended("done", "result"))
    } else if has("failed") {
        ("failed", ended("failed", "result"))
    } else if has("rejected") {
        ("failed", ended("rejected", "refused"))
    } else {
        return Value::Null;
    };
    // The queue acts on Cancel at its next look.
    let says = if ["running", "waiting"].contains(&state) && q.join("cancel").join(id).exists() { "being cancelled, a few seconds.".into() } else { says };
    let n = |k: &str| job[k].as_i64().unwrap_or(0);
    json!({ "id": id, "when": hours_text(m, n("start"), n("end")), "state": state, "says": says })
}

/// Local time `ms` as 2026-12-26T02:00:00-06:00, and as 20261226-020000.
fn local_text(m: &Machine, ms: i64) -> (String, String) {
    let off = (m.local_offset)(ms);
    let (y, mo, d, h, mi) = crate::zone::civil(ms + off * 60_000);
    let s = ms.div_euclid(1000).rem_euclid(60);
    (format!("{y}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}{}{:02}:{:02}", if off < 0 { '-' } else { '+' }, off.abs() / 60, off.abs() % 60), format!("{y}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"))
}

/// "Sun, Dec 27" for the local day `ms` falls in.
fn day_text(m: &Machine, ms: i64) -> String {
    let l = ms + (m.local_offset)(ms) * 60_000;
    let (_, mo, d, _, _) = crate::zone::civil(l);
    let week = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][l.div_euclid(86_400_000).rem_euclid(7) as usize];
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(mo - 1) as usize];
    format!("{week}, {month} {d}")
}

/// "Sun, Dec 27, 2 AM to 8 AM".
fn hours_text(m: &Machine, start: i64, end: i64) -> String {
    let hour = |ms: i64| {
        let h = crate::zone::civil(ms + (m.local_offset)(ms) * 60_000).3;
        format!("{} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    };
    format!("{}, {} to {}", day_text(m, start), hour(start), hour(end))
}

/// The queue's job file for one run. The person's press on Schedule is its go.
fn job_file(m: &Machine, home: &Home, exe: &Path, gguf_gb: f64, start: i64, end: i64, now: i64) -> (String, Value) {
    let (at, stamp) = local_text(m, now);
    let safe = |p: &Path| p.to_string_lossy().replace('%', "%%");
    let minutes = (end - start) / 60_000;
    // What doesn't fit the card stays in RAM; the runner refuses to start what the PC has no room for.
    let ram = (gguf_gb - 12.0).max(0.0).ceil() + 6.0;
    (
        format!("{stamp}-self-improvement"),
        json!({
            "name": "self-improvement", "project": "Lightsmith", "thread": "Self-improvement (scheduled in the app)", "queued_by": "Lightsmith",
            "command": format!("\"{}\" --improve \"{}\" \"{}\"", safe(exe), safe(&home.agent_dir), safe(&home.config_file)),
            "workdir": dir(home).to_string_lossy(), "gpu": true, "away_only": true, "ram_gb": ram, "disk_gb": 1,
            "not_before": local_text(m, start).0, "until": local_text(m, end).0,
            "max_minutes": minutes + 5, "est_minutes": minutes, "heartbeat_minutes": 40,
            "go": { "by": "the owner", "at": at, "note": "Pressed Schedule in Lightsmith for this run" }
        }),
    )
}

// ---- routes (group "lab-writes"; changes from this computer only) -----------------------------------------------------

/// GET /api/improve: the page.
pub fn get_improve(b: &Brain, _c: &Call) -> Reply {
    let (cfg, home) = (b.cfg(), &b.home);
    let (record, choices) = (read(home, "record.json"), read(home, "choices.json"));
    let (items, problem) = match sets(home) {
        Ok(s) if s.practice.is_empty() => (stack(&cfg, home, &s), "There are no practice questions yet. They come from the Models project and go in the improve/tests folder of the data folder.".to_string()),
        Ok(s) => (stack(&cfg, home, &s), String::new()),
        Err(e) => (vec![], e),
    };
    let results = read(home, "hidden-results.json");
    let estimate = sets(home).map(|s| expected(home, &model_id(&cfg), &s, &items)).unwrap_or_default();
    let proposals: Vec<Value> = waiting(&record, &choices)
        .into_iter()
        .map(|mut p| {
            let steps = p["steps"].as_array().cloned().unwrap_or_default();
            p["steps"] = json!(steps.iter().map(|s| json!({ "point": s["point"], "edit": s["edit"], "says": sentence(&s["practice"]), "hidden": told(&results[s["change"].as_str().unwrap_or("")]) })).collect::<Vec<_>>());
            p
        })
        .collect();
    let changed: Vec<Value> = std::fs::read_dir(skills::folder(home).join("versions")).into_iter().flatten().flatten().filter_map(|e| Some(e.path().file_stem()?.to_str()?.to_string())).filter(|n| skills::parse(&skill_file(home, n).unwrap_or_default()).is_some()).map(|n| { let v = skill_versions::list(home, &n); json!({ "skill": n, "versions": v["versions"], "now": v["now"] }) }).collect();
    let mut run = read(home, "run.json");
    let job = scheduled(&b.machine, &choices);
    // A run that was stopped can't say so itself.
    if run["state"] == "running" && job["state"] != "running" {
        run["state"] = json!("stopped");
    }
    let now = js::now_ms() as i64;
    let days: Vec<String> = (0..7).map(|d| day_text(&b.machine, now + d * 86_400_000)).collect();
    let small_hours = crate::zone::civil(now + (b.machine.local_offset)(now) * 60_000).3 < 2;
    Reply::ok(json!({ "days": days, "day": if small_hours { 0 } else { 1 }, "model": model(&cfg), "skillsOn": skills::on(&cfg), "queue": queue_dir(&b.machine).is_some(), "stack": items, "problem": problem, "job": job, "run": run, "proposals": proposals, "estimate": estimate, "tries": tries(&record, &results), "beside": format!("{} {}", record["check"]["rerun"].as_str().unwrap_or(""), right_labels(&record)).trim(), "lessons": improve_lessons::list(home, &choices), "changed": changed, "folder": dir(home).join("tests").to_string_lossy() }))
}

fn no(why: &str) -> Reply {
    Reply::ok(json!({ "ok": false, "why": why }))
}
fn done(r: Result<(), String>) -> Reply {
    r.map_or_else(|e| no(&e), |_| Reply::ok(json!({ "ok": true })))
}
fn changing(home: &Home, f: impl FnOnce(&mut Value) -> Result<(), String>) -> Result<(), String> {
    crate::saving::one_writer(&dir(home).join("choices.json"), || {
        let mut v = read(home, "choices.json");
        f(&mut v)?;
        write(home, "choices.json", &v)
    })
}

/// POST /api/improve/schedule { days, from, to }: one run, `days` from today, from hour `from` to hour `to` (0 to 23; an
/// end at or before the start is the next day's). { cancel: true } takes the scheduled run out of the queue, or stops it.
pub fn post_schedule(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only this computer can schedule a run.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let Some(q) = queue_dir(&b.machine) else { return no("The job queue isn't running on this computer. It is what stops a run when you use the PC (Windows only; ops/job-queue).") };
    let job = scheduled(&b.machine, &read(&b.home, "choices.json"));
    let live = ["running", "waiting"].contains(&job["state"].as_str().unwrap_or(""));
    if body["cancel"] == true {
        return match job["id"].as_str().filter(|_| live) {
            Some(id) => done(std::fs::write(q.join("cancel").join(id), "").map_err(|e| e.to_string())),
            None => no("No run is scheduled."),
        };
    }
    if live {
        return no("A run is already scheduled. Cancel it first.");
    }
    let hour = |k: &str| body[k].as_i64().filter(|h| (0..24).contains(h));
    let (Some(days), Some(from), Some(to)) = (body["days"].as_i64().filter(|d| (0..60).contains(d)), hour("from"), hour("to")) else { return no("Pick a day and the hours.") };
    let now = js::now_ms() as i64;
    let off = (b.machine.local_offset)(now) * 60_000;
    let midnight = (now + off).div_euclid(86_400_000) * 86_400_000 + days * 86_400_000;
    // Wall-clock hours of that day, whatever the clocks do in between.
    let at = |ms: i64| ms - (b.machine.local_offset)(ms - off) * 60_000;
    let (start, end) = (at(midnight + from * 3_600_000), at(midnight + (to + if to <= from { 24 } else { 0 }) * 3_600_000));
    if end <= now {
        return no("Those hours have passed.");
    }
    let cfg = b.cfg();
    match sets(&b.home) {
        Err(e) => return no(&e),
        Ok(s) if !stack(&cfg, &b.home, &s).iter().any(|i| i["state"] == "next") => return no("There is nothing in the stack a run can do."),
        _ => {}
    }
    let gguf = match crate::library_facts::here_of(b, None) {
        Ok(h) => h.gguf,
        Err(e) => return no(&e),
    };
    let gb = std::fs::metadata(&gguf).map_or(0.0, |m| m.len() as f64 / (1u64 << 30) as f64);
    let Ok(exe) = std::env::current_exe() else { return no("The program's own path couldn't be read.") };
    let (id, file) = job_file(&b.machine, &b.home, &exe, gb, start, end, now);
    done(std::fs::create_dir_all(dir(&b.home)).map_err(|e| e.to_string()).and_then(|_| {
        // Written beside and renamed, so the runner never reads half a file.
        let f = q.join("jobs").join(format!("{id}.json"));
        let part = f.with_extension("part");
        std::fs::write(&part, format!("{file:#}")).and_then(|_| std::fs::rename(&part, &f)).map_err(|e| format!("The run couldn't be put in the job queue: {e}"))?;
        changing(&b.home, |v| {
            v["job"] = json!({ "id": id, "start": start, "end": end });
            Ok(())
        })
    }))
}

/// POST /api/improve/decide { id, install }: the person's answer to a proposal. Only this puts a rewritten skill in use.
pub fn post_decide(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only this computer can answer.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = body["id"].as_str().unwrap_or("").to_string();
    let record = read(&b.home, "record.json");
    let Some(install) = body["install"].as_bool() else { return no("Say install true or false.") };
    done(changing(&b.home, |v| {
        let p = waiting(&record, v).into_iter().find(|p| p["id"] == json!(id)).ok_or("That proposal isn't waiting any more.")?;
        if install {
            let name = p["skill"].as_str().unwrap_or("");
            if skill_file(&b.home, name).unwrap_or_default().trim() != p["was"].as_str().unwrap_or("").trim() {
                return Err("This skill was changed after the test, so the result doesn't hold for it. Turn the proposal down; the next run starts from the present version.".into());
            }
// Each win is a version of its own, so one can be undone and the others kept.
            let mut from = skill_file(&b.home, name).unwrap_or_default();
            for step in p["steps"].as_array().into_iter().flatten() {
                let text = step["text"].as_str().unwrap_or("");
                skill_versions::install_edit(&b.home, name, Some(&from), text, &format!("Self-improvement: {}", step["point"].as_str().unwrap_or("")), js::now_ms() as i64)?;
                from = text.to_string();
            }
        }
        if !v["answers"].is_object() {
            v["answers"] = json!({});
        }
        v["answers"][&id] = json!({ "install": install, "at": js::now_ms() as i64 });
        Ok(())
    }))
}

/// POST /api/improve/skill { point, out }: leave a weak point out of the runs, or take it back in. { skill, version }: put
/// one of a skill's saved versions in use; with `only`, take back that version's edit and keep the later ones. { lesson }:
/// take a lesson out of the queue.
pub fn post_skill(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only this computer can change skills.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    if let Some(v) = body["version"].as_u64() {
        let name = body["skill"].as_str().unwrap_or("");
        if skills::find(&skills::all(&b.home), name).is_none_or(|s| s.name != name) {
            return no("There is no such skill.");
        }
        if body["only"] == true {
            let text = skill_file(&b.home, name).unwrap_or_default();
            return done(skill_versions::undo_only(&b.home, name, v as usize, &text, js::now_ms() as i64));
        }
        return done(skill_versions::go_back(&b.home, name, Some(v as usize)));
    }
    if let Some(id) = body["lesson"].as_str() {
        let r = changing(&b.home, |v| {
            if !v["removed"].is_array() {
                v["removed"] = json!([]);
            }
            v["removed"].as_array_mut().into_iter().for_each(|l| l.push(json!(id)));
            Ok(())
        });
        return done(r.and_then(|_| improve_lessons::publish(b, &read(&b.home, "choices.json"))));
    }
    let (Some(out), Some(point)) = (body["out"].as_bool(), body["point"].as_str().filter(|p| !p.is_empty())) else { return no("Say what to change.") };
    done(changing(&b.home, |v| {
        let mut l: Vec<Value> = v["out"].as_array().cloned().unwrap_or_default();
        l.retain(|x| x != &json!(point));
        if out {
            l.push(json!(point));
        }
        v["out"] = json!(l);
        Ok(())
    }))
}

/// The Lab timer's look: one reminder for each new proposal, so a run's result reaches the person. Nothing otherwise.
pub fn tick(b: &Brain) {
    let (record, choices) = (read(&b.home, "record.json"), read(&b.home, "choices.json"));
    // A run may still add to what it found.
    if scheduled(&b.machine, &choices)["state"] == "running" {
        return;
    }
    let _ = improve_lessons::publish(b, &choices);
    let new: Vec<Value> = waiting(&record, &choices).into_iter().filter(|p| !choices["told"].as_array().is_some_and(|l| l.contains(&p["id"]))).collect();
    if new.is_empty() {
        return;
    }
    let names: Vec<&str> = new.iter().filter_map(|p| p["title"].as_str()).collect();
    let text = format!("Self-improvement found a better version of: {}. It waits for your answer in the Lab, Self-improvement.", names.join(", "));
    let now = js::now_ms() as i64;
    let told = changing(&b.home, |v| {
        let mut l = v["told"].as_array().cloned().unwrap_or_default();
        l.extend(new.iter().map(|p| p["id"].clone()));
        v["told"] = json!(l);
        Ok(())
    });
    if told.is_ok() {
        let f = crate::reminders::file(&b.home.data_dir);
        crate::saving::one_writer(&f, || {
            if let Some(mut l) = crate::reminders::load(&f) {
                l.push(json!({ "text": text, "at": now, "local": local_text(&b.machine, now).0[..16] }));
                let _ = crate::reminders::save(&f, &l);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn home(tag: &str) -> Home {
        let d = std::env::temp_dir().join(format!("ls-improve-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("improve/tests")).unwrap();
        std::fs::create_dir_all(d.join("inn/bob")).unwrap();
        Home { config_file: d.join("config.json"), agent_dir: d.clone(), inn_dir: d.join("inn"), data_dir: d.join("inn/bob") }
    }
    fn q(id: &str, skill: &str) -> String {
        json!({ "id": id, "skill": skill, "date": "2026-12-26", "question": "2+2?", "check": { "kind": "number", "answer": 4 } }).to_string() + "\n"
    }
    fn put(h: &Home, f: &str, t: &str) {
        std::fs::write(dir(h).join("tests").join(f), t).unwrap();
    }
    const RULES: &str = include_str!("../tests/lab/improve-rules.json");
    fn state(h: &Home, kind: &str) -> String {
        let s = sets(h).unwrap();
        stack(&json!({ "models": { "bob": "m" } }), h, &s).into_iter().find(|i| i["kind"] == kind || i["point"] == kind).unwrap()["state"].as_str().unwrap().to_string()
    }
    fn post(b: &Brain, f: fn(&Brain, &Call) -> Reply, body: Value) -> Value {
        f(b, &Call { method: "POST".into(), body: Some(body), local: true, ..Default::default() }).body
    }

    #[test]
    fn a_day_and_its_hours_in_words() {
        // 2026-12-27T08:00:00Z.
        assert_eq!(hours_text(&Machine { local_offset: |_| -360, ..Machine::test() }, 1_798_358_400_000, 1_798_380_000_000), "Sun, Dec 27, 2 AM to 8 AM");
    }

    #[test]
    fn a_repaired_file_under_the_same_name_is_another_model() {
        let h = home("file");
        let f = h.agent_dir.join("m.gguf");
        let cfg = json!({ "models": { "bob": "m" }, "llamacpp": { "models": { "m": { "gguf": f } } } });
        assert_eq!(model_id(&cfg), "m");
        std::fs::write(&f, "1234").unwrap();
        let was = model_id(&cfg);
        assert_eq!(was, model_id(&cfg));
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000)).unwrap();
        assert!(was != model_id(&cfg) && was != "m", "same name and size");
        let _ = std::fs::remove_dir_all(&h.agent_dir);
    }

    #[test]
    fn a_finished_weak_point_is_left_until_something_changes() {
        let h = home("stack");
        let _ = std::fs::create_dir_all(dir(&h).join("tests"));
        put(&h, "practice.jsonl", &(q("p-sums-01", "chat") + &q("p-sums-02", "chat") + &q("p-not-there-01", "chat") + &q("p-odd-01", "coding")));
        assert_eq!((state(&h, "check"), state(&h, "sums")), ("held".into(), "held".into()));
        put(&h, "rules.json", RULES);
        assert_eq!((state(&h, "check"), state(&h, "sums")), ("next".into(), "held".into()), "no hidden questions yet");
        put(&h, "hidden.jsonl", &(q("h-sums-01", "chat") + &q("h-not-there-01", "chat")));
        assert_eq!((state(&h, "sums"), state(&h, "not-there"), state(&h, "odd")), ("next".into(), "next".into(), "held".into()));
        let s = sets(&h).unwrap();
        assert_eq!(s.rules.as_ref().unwrap().aim_rounds, [2, 2, 2, 2]);
        let is = checks("m", &s);
        let point = |state: &str, for_: &str, right: u64| json!({ "state": state, "for": for_, "right": right, "asked": 4, "tried": [1, 2, 3], "proposal": "a" });
        write(&h, "record.json", &json!({ "points": { "sums": point("needs lessons", &is, 2), "not-there": point("open", &is, 1) } })).unwrap();
        assert_eq!((state(&h, "sums"), state(&h, "not-there")), ("lessons".into(), "next".into()));
        let order: Vec<String> = stack(&json!({ "models": { "bob": "m" } }), &h, &s).iter().filter_map(|i| i["point"].as_str().map(str::to_string)).collect();
        assert_eq!(order, ["not-there", "sums", "odd"], "the worst first, the unmeasured last");
        write(&h, "record.json", &json!({ "points": { "sums": point("needs lessons", "another app", 2), "not-there": point("waiting for tap", &is, 1) } })).unwrap();
        assert_eq!((state(&h, "sums"), state(&h, "not-there")), ("next".into(), "waiting".into()));
        write(&h, "choices.json", &json!({ "answers": { "a": { "install": false } } })).unwrap();
        assert_eq!(state(&h, "not-there"), "done");
        // A promising edit is tested again once there are hidden questions it hasn't met, at most twice more.
        let lean = |met: Value| json!({ "points": { "sums": { "state": "needs lessons", "for": is, "right": 2, "asked": 4, "tried": [{ "edit": "x", "tier": "promising", "met": met }] } } });
        for (met, want) in [(json!([s.hidden_id]), "lessons"), (json!(["an older set"]), "next"), (json!(["1", "2", "3"]), "lessons")] {
            write(&h, "record.json", &lean(met)).unwrap();
            assert_eq!(state(&h, "sums"), want);
        }
        let ahead = |h: &Home| expected(h, "m", &s, &stack(&json!({ "models": { "bob": "m" } }), h, &s));
        assert!(ahead(&h).contains("isn't known yet"));
        write(&h, "speed.json", &json!({ "model": "m", "answers": 100, "secs": 6000 })).unwrap();
        assert!(ahead(&h).starts_with("At 60 answers an hour") && ahead(&h).contains("first checks take up to 40 minutes"), "{}", ahead(&h));
        // A worn-out hidden test, or a test that can't be trusted, holds what is left.
        write(&h, "record.json", &json!({ "hiddenUses": { look_key(&s, "chat"): 5 } })).unwrap();
        assert_eq!(state(&h, "sums"), "held");
        write(&h, "record.json", &json!({ "check": { "key": check_key("m", &s), "done": true, "broken": true, "says": "x" } })).unwrap();
        assert_eq!((state(&h, "check"), state(&h, "sums")), ("done".into(), "held".into()));
        assert_eq!((state(&h, "weights"), state(&h, "lessons")), ("held".into(), "held".into()));
        put(&h, "hidden.jsonl", &q("p-sums-01", "chat"));
        assert!(sets(&h).is_err(), "an id in both sets");
        // The assistant's file tools can't read the questions.
        let shut = |f: &str| crate::agent::run_tools::is_sensitive_in(&json!({ "agentDir": h.agent_dir, "dataDir": h.data_dir }), &h.config_file, &h.agent_dir.join(f));
        assert!(shut("improve/tests/hidden.jsonl") && !shut("notes.txt"));
        let _ = std::fs::remove_dir_all(&h.agent_dir);
    }

    #[test]
    fn a_run_goes_in_the_queue_only_when_scheduled_and_a_skill_live_only_on_a_yes() {
        let h = home("routes");
        let local = h.agent_dir.join("local");
        let q_ = h.agent_dir.join("queue");
        for d in ["jobs", "running", "done", "failed", "rejected", "cancel"] {
            std::fs::create_dir_all(q_.join(d)).unwrap();
        }
        let gguf = h.agent_dir.join("m.gguf");
        std::fs::write(&gguf, "x").unwrap();
        std::fs::write(&h.config_file, json!({ "models": { "bob": "m" }, "llamacpp": { "models": { "m": { "gguf": gguf } } } }).to_string()).unwrap();
        let mut m = Machine::test();
        m.env.insert("LOCALAPPDATA".into(), local.to_string_lossy().into());
        let b = Brain::with_machine(h.clone(), m);
        assert!(post(&b, post_schedule, json!({ "days": 1, "from": 2, "to": 8 }))["why"].as_str().unwrap().contains("job queue"));
        std::fs::create_dir_all(local.join("Lightsmith")).unwrap();
        std::fs::write(local.join("Lightsmith/job-queue.txt"), q_.to_string_lossy().as_ref()).unwrap();
        assert!(post(&b, post_schedule, json!({ "days": 1, "from": 2, "to": 8 }))["why"].as_str().unwrap().contains("nothing in the stack"));
        put(&h, "practice.jsonl", &q("p-sums-01", "chat"));
        put(&h, "rules.json", RULES);
        let was = skill_file(&h, "chat").unwrap();
        let text = "---\nname: chat\njob: bob\n---\nBe brief.";
        write(&h, "record.json", &json!({ "proposals": [{ "id": "a", "skill": "chat", "title": "Chat", "was": was, "text": text, "steps": [{ "point": "Sums", "edit": "Added: x", "practice": {}, "text": text }] }] })).unwrap();

        let r = post(&b, post_schedule, json!({ "days": 1, "from": 22, "to": 6 }));
        assert_eq!(r["ok"], true, "{r}");
        let f = std::fs::read_dir(q_.join("jobs")).unwrap().next().unwrap().unwrap().path();
        let j: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert!(j["away_only"] == true && j["max_minutes"] == 485 && j["not_before"].as_str().unwrap().contains("T22:00:00") && j["until"].as_str().unwrap().contains("T06:00:00"), "{j}");
        assert!(post(&b, post_schedule, json!({ "days": 2, "from": 2, "to": 8 }))["why"].as_str().unwrap().contains("already"));
        let page = get_improve(&b, &Call::default()).body;
        assert!(page["job"]["when"].as_str().unwrap().ends_with("10 PM to 6 AM") && page["days"].as_array().unwrap().len() == 7, "{page}");
        assert_eq!((&page["job"]["state"], page["proposals"].as_array().unwrap().len()), (&json!("waiting"), 1));
        assert_eq!(post(&b, post_schedule, json!({ "cancel": true }))["ok"], true);
        assert!(q_.join("cancel").join(f.file_stem().unwrap()).is_file());

        // One reminder, once; the skill is untouched until the yes, and a yes counts once.
        tick(&b);
        tick(&b);
        assert_eq!(crate::reminders::load(&crate::reminders::file(&h.data_dir)).unwrap().len(), 1);
        assert_eq!(skill_file(&h, "chat").unwrap(), was);
        assert_eq!(post(&b, post_decide, json!({ "id": "a", "install": true }))["ok"], true);
        assert_eq!(skill_file(&h, "chat").unwrap(), text);
        assert_eq!(post(&b, post_decide, json!({ "id": "a", "install": true }))["ok"], false);
        assert_eq!(post(&b, post_skill, json!({ "skill": "chat", "version": 0 }))["ok"], true);
        assert_eq!(skill_file(&h, "chat").unwrap(), was);
        let away = post_decide(&b, &Call { body: Some(json!({ "id": "a", "install": true })), ..Default::default() });
        assert_eq!(away.status, 403);
        assert_eq!(post(&b, post_skill, json!({ "point": "sums", "out": true }))["ok"], true);
        assert_eq!(state(&h, "sums"), "out");
        let _ = std::fs::remove_dir_all(&h.agent_dir);
    }
}
