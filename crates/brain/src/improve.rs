// Self-improvement: the model gets better at its work in stages, in runs the person schedules. First its skills
// (skills.rs), one after another, never the same one again; once none are left, small patches to its weights; then the
// lessons it needs for its weak points. This file holds the stack of work, the schedule, the win rules, what waits for
// the person's yes, and the routes behind the Lab's Self-improvement page. improve_run.rs is the run itself, a program of
// its own (bob-core --improve) that the desktop's job queue (ops/job-queue) starts and stops.
//
// Who writes what, all in <home>/improve/:
// - tests/ practice.jsonl, hidden.jsonl, rules.json: the question sets (docs/improve-sets.md). Only read here.
// - choices.json: the person's: skills left out, answers to proposals, the scheduled run.
// - record.json, work/, run.json: the run's own. It writes nowhere else. A skill goes live only through `post_decide`,
//   which the page's button calls.
//
// Stages 2 and 3 wait for their methods from the Models project (the model, the layers, how a patch is made; the lesson
// recipe), so they are in the stack and say what they wait for.

use crate::trial::{cases, Case};
use crate::{js, skill_versions, skills, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Rewrites tried for one skill before it counts as worked through.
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

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub min_net: i64,
    pub max_p: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub practice: Bar,
    pub hidden: Bar,
    /// The most tokens the new version may take, times the old one's.
    pub max_slower: f64,
    /// Looks after which a hidden set is worn out.
    pub hidden_uses: u64,
}

pub struct Sets {
    pub practice: Vec<Case>,
    pub hidden: Vec<Case>,
    pub rules: Option<Rules>,
    /// The files' fingerprints: another set makes a skill eligible again and a hidden set fresh again.
    pub practice_id: String,
    pub hidden_id: String,
}

fn rules_of(v: &Value) -> Option<Rules> {
    let bar = |k: &str| Some(Bar { min_net: v[k]["min_net"].as_i64().filter(|n| *n > 0)?, max_p: v[k]["max_p"].as_f64().filter(|p| (0.0..=1.0).contains(p))? });
    Some(Rules { practice: bar("practice")?, hidden: bar("hidden")?, max_slower: v["max_slower"].as_f64().filter(|x| *x > 0.0)?, hidden_uses: v["hidden_uses"].as_u64()? })
}

/// The question sets. No practice set: nothing to run. No hidden set or rules yet: results are counted, nothing is proposed.
pub fn sets(home: &Home) -> Result<Sets, String> {
    let d = dir(home).join("tests");
    let text = |f: &str| std::fs::read_to_string(d.join(f)).map(|t| t.trim_start_matches('\u{feff}').to_string()).unwrap_or_default();
    let (p, h, r) = (text("practice.jsonl"), text("hidden.jsonl"), text("rules.json"));
    let (practice, hidden) = (cases(&p, "practice.jsonl")?, cases(&h, "hidden.jsonl")?);
    let mut ids = std::collections::HashSet::new();
    for c in practice.iter().chain(&hidden) {
        if c.check.is_none() || c.skill.is_empty() {
            return Err(format!("The question {} needs \"skill\" and \"check\".", c.id));
        }
        if !ids.insert(&c.id) {
            return Err(format!("Two questions have the id {}.", c.id));
        }
    }
    let rules = if r.trim().is_empty() { None } else { Some(serde_json::from_str::<Value>(&r).ok().as_ref().and_then(rules_of).ok_or("rules.json isn't as docs/improve-sets.md describes it.")?) };
    Ok(Sets { practice, hidden, rules, practice_id: key(&[&p]), hidden_id: key(&[&h]) })
}

/// The chance of at least `better` of the changed answers being better by luck alone (one-sided sign test).
pub fn luck(better: u64, worse: u64) -> f64 {
    let n = better + worse;
    let ln = |k: u64| (1..=k).map(|i| (i as f64).ln()).sum::<f64>();
    (better..=n).map(|k| (ln(n) - ln(k) - ln(n - k) - n as f64 * std::f64::consts::LN_2).exp()).sum::<f64>().min(1.0)
}

/// Old against new over the same questions: each is (right, tokens).
pub fn compare(pairs: &[((bool, u64), (bool, u64))]) -> Value {
    let count = |f: &dyn Fn(&((bool, u64), (bool, u64))) -> bool| pairs.iter().filter(|p| f(p)).count() as u64;
    let (better, worse) = (count(&|p| !p.0 .0 && p.1 .0), count(&|p| p.0 .0 && !p.1 .0));
    let (was, now) = pairs.iter().fold((0, 0), |a, p| (a.0 + p.0 .1, a.1 + p.1 .1));
    json!({ "of": pairs.len(), "before": count(&|p| p.0 .0), "after": count(&|p| p.1 .0), "better": better, "worse": worse, "luck": luck(better, worse), "tokensBefore": was, "tokensAfter": now })
}

pub fn wins(c: &Value, bar: &Bar, max_slower: f64) -> bool {
    let n = |k: &str| c[k].as_f64().unwrap_or(0.0);
    n("better") - n("worse") >= bar.min_net as f64 && n("luck") <= bar.max_p && n("tokensAfter") <= n("tokensBefore") * max_slower
}

// ---- the stack -------------------------------------------------------------------------------------------------------

pub fn model(cfg: &Value) -> String {
    cfg["models"]["bob"].as_str().unwrap_or("").trim().to_string()
}

/// A skill's present text as a whole file: the person's own, or the built-in one. None: no such skill.
pub fn skill_file(home: &Home, name: &str) -> Option<String> {
    skill_versions::own_text(home, name).or_else(|| skills::built_in_file(name).map(str::to_string))
}

/// What a skill's record is kept under: the same model, questions and text are never gone through again.
pub fn skill_key(model: &str, sets: &Sets, text: &str) -> String {
    key(&[model, &sets.practice_id, text.trim()])
}

/// The work, in order: { kind, skill?, title, state, says }. State: next (a run will do it), waiting (for the person's
/// yes), done, out (left out by the person), held (something is missing; `says` what).
pub fn stack(cfg: &Value, home: &Home, sets: &Sets) -> Vec<Value> {
    let (record, choices, model) = (read(home, "record.json"), read(home, "choices.json"), model(cfg));
    let mut out = Vec::new();
    let all = skills::all(home);
    let mut names: Vec<&str> = Vec::new();
    for c in &sets.practice {
        if !names.contains(&c.skill.as_str()) {
            names.push(&c.skill);
        }
    }
    if !names.is_empty() {
        let done = record["check"]["key"] == json!(check_key(home, &model, sets));
        out.push(json!({ "kind": "check", "title": "Do skills help at all?", "state": if done { "done" } else { "next" }, "says": if done { sentence(&record["check"]["result"]) } else { "Every practice question with skills off, then on.".into() } }));
    }
    let proposals = waiting(&record, &choices);
    let hidden_worn = |r: &Rules, name: &str| record["hiddenUses"][look_key(sets, name)].as_u64().unwrap_or(0) >= r.hidden_uses;
    for name in names {
        let mut item = json!({ "kind": "skill", "skill": name });
        let Some(s) = skills::find(&all, name).filter(|s| s.name == name) else {
            item["title"] = json!(name);
            item["state"] = json!("held");
            item["says"] = json!("There is no skill of this name.");
            out.push(item);
            continue;
        };
        item["title"] = json!(s.title);
        let text = skill_file(home, name).unwrap_or_default();
        let r = &record["skills"][skill_key(&model, sets, &text)];
        let tries = r["tries"].as_array().map_or(0, Vec::len);
        let (state, says) = if choices["out"].as_array().is_some_and(|l| l.contains(&json!(name))) {
            ("out", "Left out.".to_string())
        } else if proposals.iter().any(|p| p["skill"] == name) {
            ("waiting", "A better version waits for your answer.".into())
        } else if r["done"].is_string() {
            ("done", r["done"].as_str().unwrap_or("").to_string())
        } else if s.job.as_deref().is_some_and(|j| j != "bob") {
            ("held", "The test runner uses the chat, which doesn't load this skill by itself yet.".into())
        } else {
            match &sets.rules {
                None => ("held", "Needs the rules for a win (rules.json, from Models).".into()),
                Some(_) if !sets.hidden.iter().any(|c| c.skill == name) => ("held", "Needs hidden questions for this skill (from Models).".into()),
                Some(r) if hidden_worn(r, name) => ("held", "The hidden test is worn out and needs new questions (from Models).".into()),
                Some(_) => ("next", format!("Rewrite it from its wrong answers: try {} of {TRIES}.", tries + 1)),
            }
        };
        item["state"] = json!(state);
        item["says"] = json!(says);
        out.push(item);
    }
    let left = out.iter().any(|i| i["kind"] == "skill" && i["state"] == "next");
    let after = if left { "Comes once there is no skill left to work on. " } else { "" };
    out.push(json!({ "kind": "weights", "title": "Weight-space training", "state": "held", "says": format!("{after}Waits for the method from Models. A patch will be a separate add-on, never a change to a model file.") }));
    out.push(json!({ "kind": "lessons", "title": "Weak points and a queue of lessons", "state": "held", "says": "Comes after weight-space training. Waits for the lesson recipe from Models." }));
    out
}

/// What a skill's looks at its hidden questions are counted under.
pub fn look_key(sets: &Sets, skill: &str) -> String {
    format!("{} {skill}", sets.hidden_id)
}

pub fn check_key(home: &Home, model: &str, sets: &Sets) -> String {
    key(&[model, &sets.practice_id, &own_skills(home).join("\u{1f}")])
}

/// The person's own skill files, whole, as the tests load them.
pub fn own_skills(home: &Home) -> Vec<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(skills::folder(home)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))).collect();
    files.sort();
    files.iter().filter_map(|p| std::fs::read_to_string(p).ok()).filter(|t| skills::parse(t).is_some()).collect()
}

/// Proposals with no answer yet, oldest first.
fn waiting(record: &Value, choices: &Value) -> Vec<Value> {
    record["proposals"].as_array().into_iter().flatten().filter(|p| choices["answers"][p["id"].as_str().unwrap_or("")].is_null()).cloned().collect()
}

/// A comparison in words.
pub fn sentence(c: &Value) -> String {
    let n = |k: &str| c[k].as_u64().unwrap_or(0);
    if n("of") == 0 {
        return String::new();
    }
    let luck = c["luck"].as_f64().unwrap_or(1.0);
    let sure = if n("better") + n("worse") == 0 { "No answer changed.".to_string() } else { format!("{} better, {} worse; by luck alone this good a result comes {} in 100 times.", n("better"), n("worse"), if luck < 0.01 { "less than 1".into() } else { format!("{:.0}", luck * 100.0) }) };
    format!("{} of {} right before, {} after. {sure}", n("before"), n("of"), n("after"))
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
        Ok(s) if s.practice.is_empty() => (stack(&cfg, home, &s), "There are no practice questions yet. They come from Models and go in the improve/tests folder of the data folder.".to_string()),
        Ok(s) => (stack(&cfg, home, &s), String::new()),
        Err(e) => (vec![], e),
    };
    let proposals: Vec<Value> = waiting(&record, &choices)
        .into_iter()
        .map(|mut p| {
            p["practiceSays"] = json!(sentence(&p["practice"]));
            p["hiddenSays"] = json!(sentence(&p["hidden"]));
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
    Reply::ok(json!({ "days": days, "day": if small_hours { 0 } else { 1 }, "model": model(&cfg), "skillsOn": skills::on(&cfg), "queue": queue_dir(&b.machine).is_some(), "stack": items, "problem": problem, "job": job, "run": run, "proposals": proposals, "changed": changed, "folder": dir(home).join("tests").to_string_lossy() }))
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
            skill_versions::install(&b.home, name, p["text"].as_str().unwrap_or(""), &format!("Self-improvement. {}", sentence(&p["hidden"])), js::now_ms() as i64)?;
        }
        if !v["answers"].is_object() {
            v["answers"] = json!({});
        }
        v["answers"][&id] = json!({ "install": install, "at": js::now_ms() as i64 });
        Ok(())
    }))
}

/// POST /api/improve/skill { skill, out }: leave a skill out of the runs, or take it back in. { skill, version }: put one
/// of its saved versions in use.
pub fn post_skill(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only this computer can change skills.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let name = body["skill"].as_str().unwrap_or("").to_string();
    if skills::find(&skills::all(&b.home), &name).is_none_or(|s| s.name != name) {
        return no("There is no such skill.");
    }
    if let Some(v) = body["version"].as_u64() {
        return done(skill_versions::go_back(&b.home, &name, Some(v as usize)));
    }
    let Some(out) = body["out"].as_bool() else { return no("Say what to change.") };
    done(changing(&b.home, |v| {
        let mut l: Vec<Value> = v["out"].as_array().cloned().unwrap_or_default();
        l.retain(|x| x != &json!(name));
        if out {
            l.push(json!(name));
        }
        v["out"] = json!(l);
        Ok(())
    }))
}

/// The Lab timer's look: one reminder for each new proposal, so a run's result reaches the person. Nothing otherwise.
pub fn tick(b: &Brain) {
    let (record, choices) = (read(&b.home, "record.json"), read(&b.home, "choices.json"));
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
    const RULES: &str = r#"{"practice":{"min_net":2,"max_p":0.3},"hidden":{"min_net":1,"max_p":0.6},"max_slower":1.5,"hidden_uses":2}"#;
    fn state(h: &Home, kind: &str) -> String {
        let s = sets(h).unwrap();
        stack(&json!({ "models": { "bob": "m" } }), h, &s).into_iter().find(|i| i["kind"] == kind || i["skill"] == kind).unwrap()["state"].as_str().unwrap().to_string()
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
    fn luck_is_the_sign_tests() {
        assert!((luck(15, 5) - 0.0207).abs() < 1e-4);
        assert_eq!(luck(0, 0), 1.0);
        assert!((luck(600, 600) - 0.51).abs() < 0.01);
    }

    #[test]
    fn a_skill_gone_through_is_not_gone_through_again_until_something_changes() {
        let h = home("stack");
        put(&h, "practice.jsonl", &(q("p1", "chat") + &q("p2", "math") + &q("p3", "coding")));
        assert_eq!((state(&h, "check"), state(&h, "chat")), ("next".into(), "held".into()));
        put(&h, "rules.json", RULES);
        assert_eq!(state(&h, "chat"), "held", "no hidden questions yet");
        put(&h, "hidden.jsonl", &(q("h1", "chat") + &q("h2", "math")));
        assert_eq!((state(&h, "chat"), state(&h, "math"), state(&h, "coding")), ("next".into(), "next".into(), "held".into()));
        let s = sets(&h).unwrap();
        let k = skill_key("m", &s, &skill_file(&h, "chat").unwrap());
        write(&h, "record.json", &json!({ "skills": { k: { "done": "No better version found." } } })).unwrap();
        assert_eq!((state(&h, "chat"), state(&h, "math")), ("done".into(), "next".into()));
        // Another text, or other questions: eligible again.
        skill_versions::install(&h, "chat", "---\nname: chat\njob: bob\n---\nBe brief.", "by hand", 1).unwrap();
        assert_eq!(state(&h, "chat"), "next");
        skill_versions::go_back(&h, "chat", None).unwrap();
        assert_eq!(state(&h, "chat"), "done");
        // A worn-out hidden test holds what is left.
        write(&h, "record.json", &json!({ "hiddenUses": { look_key(&s, "chat"): 2 } })).unwrap();
        assert_eq!(state(&h, "chat"), "held");
        assert_eq!((state(&h, "weights"), state(&h, "lessons")), ("held".into(), "held".into()));
        put(&h, "hidden.jsonl", &q("p1", "chat"));
        assert!(sets(&h).is_err(), "an id in both sets");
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
        put(&h, "practice.jsonl", &q("p1", "chat"));
        let was = skill_file(&h, "chat").unwrap();
        let text = "---\nname: chat\njob: bob\n---\nBe brief.";
        write(&h, "record.json", &json!({ "proposals": [{ "id": "a", "skill": "chat", "title": "Chat", "was": was, "text": text }] })).unwrap();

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
        assert_eq!(post(&b, post_skill, json!({ "skill": "chat", "out": true }))["ok"], true);
        assert_eq!(state(&h, "chat"), "out");
        let _ = std::fs::remove_dir_all(&h.agent_dir);
    }
}
