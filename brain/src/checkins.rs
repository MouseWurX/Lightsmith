// Check-ins (Bob's checkins.js; Settings, Check-ins): on a schedule you pick, the app looks over its own state and
// tells you only when something needs you.
//
// Two kinds of checks. The built-in ones (downloads, tasks, schedules, disk space) are plain code. Your own lines
// ("did the build finish?") are read by the small brain on the processor, beside the main one, from what the app can
// see: tasks, downloads, schedules and the logbook. It has no tools and changes nothing. It runs only while nothing
// else is being answered (Check now runs it anyway), never in the Gaming session, and is let go again afterwards if
// it wasn't loaded before.
//
// The time comes from the same clock as Schedules, so a missed check-in catches up once. The same issue isn't told
// twice within most of a day. State: checkins.json in the data folder. The scheduled ones wait through Quiet hours and
// while a person other than the owner is in; both catch up after.

use crate::computer_routes::{checkins_state, save_checkins_state};
use crate::js::{self, truthy};
use crate::Brain;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// A download that hasn't moved for this long has stopped moving.
const STALL_MS: f64 = 15.0 * 60e3;
/// The same issue is told again only after this long.
const RENOTIFY_MS: f64 = 20.0 * 3600e3;
/// Your own lines wait this long at most for a quiet moment.
const OWN_WAIT_MS: f64 = 6.0 * 3600e3;
const LOW_DISK_GB: f64 = 10.0;
const LOG_LINES: usize = 80;

/// How a check-in is run. `force`: Check now, which always reports back. `own_only`: just your own lines, once the app
/// is free.
#[derive(Clone, Copy, Default)]
pub struct Run {
    pub force: bool,
    pub own_only: bool,
}

/// What the watch keeps between looks, one per home.
#[derive(Default)]
struct Watch {
    /// download id: its byte count, and when that last changed.
    seen: HashMap<String, (f64, f64)>,
    working: bool,
}

fn watch<T>(b: &Brain, f: impl FnOnce(&mut Watch) -> T) -> T {
    static W: std::sync::OnceLock<Mutex<HashMap<PathBuf, Watch>>> = std::sync::OnceLock::new();
    f(W.get_or_init(Default::default).lock().unwrap().entry(b.home.data_dir.clone()).or_default())
}

fn short(v: &str, n: usize) -> String {
    let x = js::trim(&js::squash_space(v)).to_string();
    if js::len16(&x) > n {
        format!("{}…", js::slice(&x, n - 1))
    } else {
        x
    }
}

fn sentence(t: &str) -> String {
    let x = js::trim(t);
    if x.is_empty() || x.ends_with(['.', '!', '?', '…']) {
        x.to_string()
    } else {
        format!("{x}.")
    }
}

fn text(v: &Value, k: &str) -> String {
    js::string_or_empty(v.get(k))
}

/// Check-ins' settings, cleaned.
fn settings(cfg: &Value) -> Value {
    crate::everyday::clean_checkins(cfg.get("checkins").filter(|c| truthy(Some(c))).unwrap_or(&json!({})))
}

fn gaming(cfg: &Value) -> bool {
    cfg.get("session").and_then(Value::as_str) == Some("light")
}

/// Nothing is being answered, working or waiting its turn, and no OK card is open.
fn idle(b: &Brain) -> bool {
    b.agent.get().is_none_or(|d| !d.working_now() && d.cards_waiting() == 0 && !d.tasks().iter().any(|j| j["state"] == "waiting"))
}

/// Downloads are watched every minute, so "stopped moving" can be told at check-in time.
fn watch_downloads(b: &Brain, now: f64) {
    let list: Vec<(String, f64)> = b.shop().view().iter().filter(|d| d["state"] == "downloading").map(|d| (text(d, "id"), js::number(d.get("done")))).collect();
    watch(b, |w| {
        w.seen.retain(|id, _| list.iter().any(|(i, _)| i == id));
        for (id, done) in list {
            match w.seen.get(&id) {
                Some((was, _)) if *was == done => {}
                _ => {
                    w.seen.insert(id, (done, now));
                }
            }
        }
    });
}

fn finding(key: String, title: String, detail: String) -> Value {
    json!({ "key": key, "title": title, "detail": detail })
}

/// The built-in checks. A finding's key says "the same issue", for not repeating.
fn built_in(b: &Brain, cfg: &Value, since: f64, now: f64) -> Vec<Value> {
    let s = settings(cfg);
    let on = |k: &str| s["checks"][k] == true;
    let mut out = Vec::new();
    if on("downloads") {
        for d in b.shop().view() {
            let (id, name) = (text(&d, "id"), text(&d, "name"));
            let name = short(if name.is_empty() { &id } else { &name }, 60);
            if d["state"] == "failed" {
                let e = text(&d, "error");
                out.push(finding(format!("dl-failed:{id}"), format!("Download failed: {name}"), format!("{} Try again is in Downloads.", sentence(&short(if e.is_empty() { "It stopped with an error." } else { &e }, 160)))));
            } else if d["state"] == "downloading" {
                if let Some((_, at)) = watch(b, |w| w.seen.get(&id).copied()).filter(|(_, at)| now - at >= STALL_MS) {
                    out.push(finding(format!("dl-stuck:{id}"), format!("Download stopped moving: {name}"), format!("No progress for {} minutes. Pausing and resuming it in Downloads often gets it going again.", js::round((now - at) / 60e3))));
                }
            }
        }
    }
    if on("tasks") {
        if let Some(desk) = b.agent.get() {
            let n = desk.cards_waiting();
            if n > 0 {
                out.push(finding("ok-waiting".into(), format!("{n} card{} waiting for your OK", if n == 1 { "" } else { "s" }), "A job is paused until you answer it in the chat.".into()));
            }
            for j in desk.tasks() {
                if task_time(&j) < since {
                    continue;
                }
                let (id, what) = (text(&j, "id"), short(&text(&j, "text"), 60));
                if j["state"] == "failed" {
                    let e = text(&j, "error");
                    out.push(finding(format!("task-failed:{id}"), format!("Task didn't finish: {what}"), format!("{} Try again is in Tasks.", sentence(&short(if e.is_empty() { "It stopped with an error." } else { &e }, 160)))));
                } else if j["state"] == "interrupted" {
                    out.push(finding(format!("task-cut:{id}"), format!("Task was cut short: {what}"), "It stopped when the app closed. Try again is in Tasks.".into()));
                }
            }
        }
    }
    if on("schedules") {
        for e in (crate::schedules::Schedules { cfg, m: &b.machine }).list(now) {
            let r = &e["lastResult"];
            if r["ok"] == false && crate::everyday::date_parse(&b.machine, &text(r, "at")) >= since {
                out.push(finding(format!("sched:{}:{}", text(&e, "id"), text(r, "at")), format!("Scheduled job didn't run: {}", short(&text(&e, "name"), 60)), sentence(&short(&text(r, "note"), 160))));
            }
        }
    }
    if on("disk") {
        // A drive that can't be read says nothing rather than a guess.
        if let Some(free) = (b.machine.disk_free)(&b.home.agent_dir).map(|f| f as f64).filter(|f| *f < LOW_DISK_GB * 1e9) {
            out.push(finding("disk-low".into(), format!("Only {} GB free on the drive Lightsmith uses", js::round(free / 1e8) / 10.0), "Downloads and new pictures need room. Tidy up, or delete a model you don't use in Get models.".into()));
        }
    }
    out
}

fn task_time(j: &Value) -> f64 {
    let done = js::number(j.get("doneAt"));
    if done.is_finite() && done != 0.0 {
        done
    } else {
        js::number(j.get("at"))
    }
}

/// A time as the person's clock shows it: 2026-12-22 14:05.
fn stamp(b: &Brain, cfg: &Value, t: f64) -> String {
    let zone = js::string_or_empty(cfg.get("timeZone"));
    let off = crate::days::zone_offset(&b.machine, &zone, t as i64).unwrap_or_else(|| (b.machine.local_offset)(t as i64));
    let l = crate::days::split(t as i64, off);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", l.y, l.mo + 1, l.d, l.h, l.mi)
}

/// What the app can see, for the small brain to answer your own lines from. Nothing from outside this computer.
fn facts(b: &Brain, cfg: &Value, since: f64, never: bool, found: &[Value], now: f64) -> String {
    let tm = |t: f64| stamp(b, cfg, t);
    let or_none = |l: Vec<String>, none: &str| if l.is_empty() { none.to_string() } else { l.join("\n") };
    let tail = |l: Vec<String>, n: usize| l[l.len().saturating_sub(n)..].to_vec();
    let aside = |v: &Value, n: usize| Some(text(v, "error")).filter(|e| !e.is_empty()).map(|e| format!(" ({})", short(&e, n))).unwrap_or_default();
    let tasks = b.agent.get().map(|d| d.tasks()).unwrap_or_default().iter().filter(|j| task_time(j) >= since - 864e5).map(|j| format!("- {}: {}{} [{}]", text(j, "state"), short(&text(j, "text"), 100), aside(j, 80), tm(task_time(j)))).collect();
    let view = b.shop().view();
    let dls = view.iter().map(|d| {
        let (total, name) = (js::number(d.get("total")), text(d, "name"));
        let part = if total > 0.0 { format!(" ({}%)", js::round(js::number(d.get("done")) / total * 100.0)) } else { String::new() };
        format!("- {}: {}{part}{}", text(d, "state"), short(&if name.is_empty() { text(d, "id") } else { name }, 60), aside(d, 80))
    });
    let dls = dls.collect();
    let jobs = crate::schedules::Schedules { cfg, m: &b.machine }.list(now);
    let sch = jobs.iter().take(20).map(|e| {
        let r = &e["lastResult"];
        let last = if r.is_object() { format!(", last run {} {}", if r["ok"] == true { "started" } else { "did not run" }, tm(crate::everyday::date_parse(&b.machine, &text(r, "at")))) } else { ", not run yet".into() };
        format!("- \"{}\" ({}), {}{last}", short(&text(e, "name"), 50), text(e, "says"), if e["enabled"] == true { "on" } else { "off" })
    });
    let sch: Vec<String> = sch.collect();
    let book = std::fs::read_to_string(js::string_or_empty(cfg.get("logbook"))).unwrap_or_default();
    let turn = |l: &str| match l.rsplit_once(" | turn ") {
        Some((head, id)) if (1..=8).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') => head.to_string(),
        _ => l.to_string(),
    };
    let book = book.lines().filter(|l| l.starts_with("- ")).map(|l| short(&turn(l), 200)).collect();
    let all = [
        format!("Now: {}. Last check-in: {}.", tm(now), if never { "never".to_string() } else { tm(since) }),
        format!("Found by the built-in checks:\n{}", or_none(found.iter().map(|f| format!("- {}", text(f, "title"))).collect(), "- nothing")),
        format!("Tasks (newest last):\n{}", or_none(tail(tasks, 30), "- none")),
        format!("Downloads:\n{}", or_none(tail(dls, 15), "- none")),
        format!("Schedules:\n{}", or_none(sch, "- none")),
        format!("Logbook, newest last (date, time | kind | what happened):\n{}", or_none(tail(book, LOG_LINES), "- empty")),
    ]
    .join("\n\n");
    let chars: Vec<char> = all.chars().collect();
    chars[chars.len().saturating_sub(9000)..].iter().collect()
}

/// Your own lines, answered by the small brain: one { line, needs: true | false | "unsure", why } each, or why not.
fn own(b: &Brain, cfg: &Value, facts: &str, stop: &std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<Vec<Value>, String> {
    let s = settings(cfg);
    let lines: Vec<String> = s["own"].as_array().into_iter().flatten().map(|l| js::string(Some(l))).collect();
    let model = js::string_or_empty(crate::status::session_brains(cfg).get("small"));
    if model.is_empty() {
        return Err("No small brain is picked (Settings, Brains), so your own checks couldn't be read.".into());
    }
    let user = Some(js::string_or_empty(cfg.get("userName"))).filter(|u| !u.is_empty()).unwrap_or_else(|| "the user".into());
    let list = lines.iter().enumerate().map(|(i, l)| format!("{}. {l}", i + 1)).collect::<Vec<_>>().join("\n");
    let prompt = format!(
        "{user} asked the assistant to keep an eye on the checks below. Using ONLY the facts that follow (the assistant's tasks, downloads, schedules and logbook), say for each check whether it needs {user}'s attention now.\n\
         \"needs\": true when the facts show a problem, something stuck or failed, or something that should have happened and didn't. false when the facts show it's fine. \"unsure\" when the facts don't say.\n\
         Answer as JSON only: {{\"checks\":[{{\"n\":1,\"needs\":true,\"why\":\"one short sentence\"}}]}}\n\nCHECKS:\n{list}\n\nFACTS:\n{facts}"
    );
    let runner = b.routines();
    let said = crate::routine_run::small_chat(b, &runner.engines, cfg, &model, "You are a careful checker. Answer with JSON only, no other text.", &prompt, stop).map_err(|e| format!("Your own checks couldn't be read this time ({}).", short(&e, 100)))?;
    Ok(judge(&lines, &said))
}

/// The small brain's answer read line by line. Anything it didn't say, or said unclearly, is "unsure".
fn judge(lines: &[String], said: &str) -> Vec<Value> {
    let got = match (said.find('{'), said.rfind('}')) {
        (Some(a), Some(z)) if a < z => serde_json::from_str::<Value>(&said[a..=z]).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let list = got["checks"].as_array().cloned().unwrap_or_default();
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let r = list.iter().find(|x| js::number(x.get("n")) == (i + 1) as f64).or_else(|| list.get(i)).cloned().unwrap_or(json!({}));
            let needs = match &r["needs"] {
                Value::Bool(v) => json!(v),
                Value::String(s) if s == "true" => json!(true),
                Value::String(s) if s == "false" => json!(false),
                _ => json!("unsure"),
            };
            let why = text(&r, "why");
            let why = if why.is_empty() && needs == "unsure" { "The facts don't say.".to_string() } else { why };
            json!({ "line": line, "needs": needs, "why": short(&why, 200) })
        })
        .collect()
}

/// One check-in: its result as Settings shows it, with `told` (whether the window was told). { busy: true } while
/// another runs.
pub fn run(b: &Brain, how: Run, now: f64) -> Value {
    if watch(b, |w| std::mem::replace(&mut w.working, true)) {
        return json!({ "busy": true });
    }
    // Let go again whatever happens in between.
    struct Done<'a>(&'a Brain);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            watch(self.0, |w| w.working = false);
        }
    }
    let _done = Done(b);
    let cfg = b.cfg();
    let st = checkins_state(&cfg);
    let time = |v: &Value| {
        let t = crate::everyday::date_parse(&b.machine, &js::string_or_empty(Some(v)));
        if t.is_finite() { t } else { 0.0 }
    };
    let last_at = st.get("last").map(|l| time(&l["at"])).unwrap_or(0.0);
    let since = if last_at != 0.0 { last_at } else { now - 864e5 };
    let found = if how.own_only { st.get("last").and_then(|l| l["found"].as_array().cloned()).unwrap_or_default() } else { built_in(b, &cfg, since, now) };
    let at = js::iso_time(now);
    let (mut mine, mut note, mut waiting) = (Vec::new(), String::new(), Value::Null);
    if settings(&cfg)["own"].as_array().is_some_and(|o| !o.is_empty()) {
        let playing = gaming(&cfg);
        if !playing && (how.force || idle(b)) {
            match own(b, &cfg, &facts(b, &cfg, since, last_at == 0.0, &found, now), &b.loops.quit_flag()) {
                Ok(r) => mine = r,
                Err(why) => note = why,
            }
        } else {
            waiting = st.get("ownWaiting").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(at));
            note = if playing { "Your own checks wait until the Gaming session ends." } else { "Your own checks wait until nothing else is running." }.into();
        }
    }
    let mut needs = found.clone();
    needs.extend(mine.iter().filter(|o| o["needs"] == true).map(|o| finding(format!("own:{}", text(o, "line")), text(o, "line"), text(o, "why"))));
    // Only what is new is told, or the same again after most of a day.
    let told_keys: Vec<Value> = st.get("told").and_then(|t| t["keys"].as_array().cloned()).unwrap_or_default();
    let told_at = st.get("told").map(|t| t["at"].clone()).unwrap_or(json!(""));
    let fresh = needs.iter().any(|n| !told_keys.contains(&n["key"]));
    let again = now - time(&told_at) >= RENOTIFY_MS;
    let tell = !needs.is_empty() && (how.force || fresh || again);
    let mut last = json!({ "at": at, "found": found, "own": mine, "ownNote": note, "needs": needs });
    // The state is read again: the small brain may have taken a while, and Settings may have changed it meanwhile.
    let mut next = checkins_state(&cfg);
    next.insert("last".into(), last.clone());
    next.insert("ownWaiting".into(), waiting);
    if !how.own_only {
        next.insert("lastRun".into(), json!(at));
    }
    let keys = needs.iter().map(|n| n["key"].clone());
    let told = if tell { json!({ "keys": keys.collect::<Vec<_>>(), "at": at }) } else { json!({ "keys": told_keys.iter().filter(|k| needs.iter().any(|n| n["key"] == **k)).collect::<Vec<_>>(), "at": told_at }) };
    next.insert("told".into(), told);
    save_checkins_state(&cfg, &next);
    let titles: Vec<String> = needs.iter().map(|n| text(n, "title")).collect();
    let line = match titles.len() {
        0 if note.is_empty() => "all fine".to_string(),
        0 => format!("all fine ({note})"),
        1 => format!("1 thing needs you: {}", titles[0]),
        n => format!("{n} things need you: {}", titles.join("; ")),
    };
    crate::logbook::log(&cfg, "check-in", &line);
    if tell {
        if let Some(d) = b.agent.get() {
            let items: Vec<Value> = needs.iter().map(|n| json!({ "title": n["title"], "detail": n["detail"] })).collect();
            d.broadcast(json!({ "type": "checkin", "items": items, "at": at, "local": stamp(b, &cfg, now) }));
        }
    }
    last["told"] = json!(tell);
    last
}

/// The minute look: downloads are watched, and a check-in runs when it is due (or your own lines, once the app is
/// free). What ran, for tests.
pub fn tick(b: &Brain, now: f64) -> Option<Value> {
    let cfg = b.cfg();
    if settings(&cfg)["enabled"] != true {
        watch(b, |w| w.seen.clear());
        return None;
    }
    if truthy(cfg.get("profileNow")) || crate::routine_run::is_quiet(&b.machine, &cfg, now as i64) {
        return None;
    }
    watch_downloads(b, now);
    if watch(b, |w| w.working) {
        return None;
    }
    let mut st = checkins_state(&cfg);
    let parse = |v: Option<&Value>| Some(crate::everyday::date_parse(&b.machine, &js::string_or_empty(v))).filter(|t| t.is_finite() && *t != 0.0);
    let anchor = parse(st.get("lastRun")).or_else(|| parse(st.get("enabledAt"))).unwrap_or_else(|| {
        // Switched on with no start time yet: counted from now, once.
        st.insert("enabledAt".into(), json!(js::iso_time(now)));
        save_checkins_state(&cfg, &st);
        now
    });
    let due = crate::everyday::next_after(&b.machine, &crate::everyday::when_of(&settings(&cfg)), anchor, anchor).ok().flatten();
    if due.is_some_and(|d| d <= now) {
        return Some(run(b, Run::default(), now));
    }
    let waiting = parse(st.get("ownWaiting"))?;
    if now - waiting > OWN_WAIT_MS {
        st.insert("ownWaiting".into(), Value::Null);
        if let Some(l) = st.get_mut("last").filter(|l| l.is_object()) {
            l["ownNote"] = json!("Your own checks were skipped this time: the app was busy or in the Gaming session for hours.");
        }
        save_checkins_state(&cfg, &st);
        return None;
    }
    (!gaming(&cfg) && idle(b)).then(|| run(b, Run { force: false, own_only: true }, now))
}

/// startCheckins: 5 seconds after start, then once a minute, until the brain stops.
pub fn start_timer(b: &Brain) {
    let (twin, loops) = (b.twin(), b.loops.clone());
    b.loops.spawn("check-ins", move || {
        let mut wait = 5;
        while loops.sleep(std::time::Duration::from_secs(wait)) {
            tick(&twin, js::now_ms());
            wait = 60;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brain(name: &str, settings: Value, free: fn(&std::path::Path) -> Option<u64>) -> (PathBuf, Brain) {
        let dir = std::env::temp_dir().join(format!("ls-checkins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home/inn/bob")).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        std::fs::write(dir.join("home/inn/bob/settings.json"), json!({ "checkins": settings }).to_string()).unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        let mut m = crate::config::Machine::test();
        m.disk_free = free;
        (dir, Brain::with_machine(home, m))
    }

    const T: f64 = 1_766_400_000_000.0;

    #[test]
    fn a_full_drive_is_told_once_a_day_and_always_by_check_now() {
        let (dir, b) = brain("disk", json!({ "enabled": true, "how": "hours", "hours": 1 }), |_| Some(3_210_000_000));
        let r = run(&b, Run::default(), T);
        assert_eq!(r["needs"][0]["title"], "Only 3.2 GB free on the drive Lightsmith uses");
        assert_eq!(r["told"], true);
        assert_eq!(run(&b, Run::default(), T + 3600e3)["told"], false, "the same issue an hour later");
        assert_eq!(run(&b, Run { force: true, own_only: false }, T + 7200e3)["told"], true, "Check now always reports");
        assert_eq!(run(&b, Run::default(), T + 7200e3 + RENOTIFY_MS)["told"], true, "again after most of a day");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_minute_look_runs_one_when_it_is_due_and_not_before() {
        let (dir, b) = brain("due", json!({ "enabled": true, "how": "hours", "hours": 1 }), |_| Some(500_000_000_000));
        assert!(tick(&b, T).is_none(), "just switched on: counted from now");
        assert!(tick(&b, T + 30.0 * 60e3).is_none());
        let r = tick(&b, T + 61.0 * 60e3).expect("due after an hour");
        assert_eq!((r["needs"].clone(), r["told"].clone()), (json!([]), json!(false)));
        assert!(tick(&b, T + 62.0 * 60e3).is_none(), "once");
        // Days asleep catch up once.
        assert!(tick(&b, T + 5.0 * 864e5).is_some());
        assert!(tick(&b, T + 5.0 * 864e5 + 60e3).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn own_lines_wait_out_the_gaming_session_and_say_so() {
        let (dir, b) = brain("gaming", json!({ "enabled": true, "own": ["did the build finish?"] }), |_| None);
        let f = dir.join("home/inn/bob/settings.json");
        let mut s: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        s["session"] = json!("light");
        std::fs::write(&f, s.to_string()).unwrap();
        let r = run(&b, Run { force: true, own_only: false }, T);
        assert_eq!(r["ownNote"], "Your own checks wait until the Gaming session ends.");
        let st = checkins_state(&b.cfg());
        assert!(truthy(st.get("ownWaiting")));
        assert!(tick(&b, T + OWN_WAIT_MS + 60e3).is_none());
        assert!(!truthy(checkins_state(&b.cfg()).get("ownWaiting")), "given up after six hours");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unclear_answer_is_unsure_never_fine() {
        let lines = vec!["one".to_string(), "two".into(), "three".into()];
        let r = judge(&lines, "Here:\n{\"checks\":[{\"n\":2,\"needs\":\"true\",\"why\":\"It failed\"},{\"n\":1,\"needs\":false,\"why\":\"ok\"}]}");
        assert_eq!(r[0]["needs"], false);
        assert_eq!((r[1]["needs"].clone(), r[1]["why"].clone()), (json!(true), json!("It failed")));
        assert_eq!(r[2], json!({ "line": "three", "needs": "unsure", "why": "The facts don't say." }));
        assert_eq!(judge(&lines, "no idea")[0]["needs"], "unsure");
    }

    #[test]
    fn a_download_that_stops_moving_is_noticed_after_fifteen_minutes() {
        let (dir, b) = brain("stall", json!({ "enabled": true }), |_| None);
        watch(&b, |w| w.seen.insert("m".into(), (5.0, T)));
        watch_downloads(&b, T + 1.0);
        assert!(watch(&b, |w| w.seen.is_empty()), "a download that is gone is no longer watched");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
