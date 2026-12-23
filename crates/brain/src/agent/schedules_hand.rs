// The Schedules Hand (hands-schedules.js): "every Monday at 9 tidy my Downloads", "every 2 hours check the build".
// A schedule is a job in words. When it is due, the brain starts it in the "Schedules" chat as if it had been typed
// there, so every action inside it still needs an OK on a card (with nobody there to click, nothing happens), unless
// "Work without asking" is on. Adding one or switching one on always asks; switching one off never does.
//
// The schedules themselves are kept by crate::schedules; the ticker that starts due ones runs beside the chat desk
// (lib.rs Brain::desk), once a minute and once a second after start, for catch-ups.

use super::{Env, Os};
use crate::js;
use crate::schedules::Schedules;
use serde_json::{json, Value};

/// SCHEDULE_SESSION: the chat scheduled jobs run in.
pub const SESSION: &str = "schedules";

pub const TOOLS: &[&str] = &["schedule_job", "list_schedules", "change_schedule"];

fn os_key(os: Os) -> &'static str {
    match os {
        Os::Win => "win",
        Os::Mac => "mac",
        Os::Linux => "linux",
    }
}

fn machine(env: &Env) -> crate::Machine {
    env.machine.clone().unwrap_or_else(crate::Machine::test)
}

fn off(env: &Env) -> Result<(), String> {
    if crate::hands::hand_on(&env.cfg, "schedules", os_key(env.os)) {
        return Ok(());
    }
    let who = match env.cfg.get("userName").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "The user".into(),
    };
    Err(format!("The Schedules Hand is switched off. {who} can turn it on in Settings, Hands."))
}

/// whenFrom: the model's fields as a "when" (days by name or number, 0 = Sunday).
pub fn when_from(args: &Value) -> Result<Value, String> {
    const NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    let list: Vec<Value> = match args.get("days") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.clone(),
        Some(x) => vec![x.clone()],
    };
    let days: Vec<Value> = list
        .iter()
        .map(|x| match x {
            Value::Number(n) => n.as_f64().unwrap_or(-1.0),
            v => {
                let three: String = js::string(Some(v)).chars().take(3).collect::<String>().to_lowercase();
                NAMES.iter().position(|d| *d == three).map_or(-1.0, |p| p as f64)
            }
        })
        .filter(|d| (0.0..=6.0).contains(d))
        .map(|d| json!(d as i64))
        .collect();
    let mut w = json!({ "type": args.get("type").cloned().unwrap_or(Value::Null), "at": args.get("at").cloned().unwrap_or(Value::Null), "date": args.get("date").cloned().unwrap_or(Value::Null), "days": days });
    if let Some(e) = args.get("everyMinutes").filter(|v| !v.is_null()) {
        w["everyMinutes"] = json!(js::number(Some(e)));
    }
    crate::everyday::clean_when(&w)
}

fn when_text(m: &crate::Machine, iso: &Value) -> String {
    match iso.as_str().filter(|s| !s.is_empty()) {
        // Node 22 writes a plain space before AM or PM here.
        Some(s) => crate::routine_run::locale_string(m, crate::everyday::date_parse(m, s) as i64).replace('\u{202F}', " "),
        None => "none".into(),
    }
}

/// The card a schedule tool shows, or None when it needs none (switching off, listing). Err refuses the call.
pub fn check(env: &Env, name: &str, args: &Value, now: i64) -> Result<Option<String>, String> {
    off(env)?;
    let m = machine(env);
    let s = Schedules { cfg: &env.cfg, m: &m };
    match name {
        "schedule_job" => {
            let when = when_from(args)?;
            let task = js::trim(&js::string(args.get("task"))).to_string();
            if task.is_empty() {
                return Err("Say what the schedule should do.".into());
            }
            let free = super::tools::free_on(&env.cfg);
            Ok(Some(format!(
                "Add the schedule \"{}\": {}, Bob will: {}. It starts switched on. {}",
                js::slice(&js::string(args.get("name")), 80),
                crate::everyday::describe(&when),
                js::slice(&task, 300),
                if free { "While \"Work without asking\" is on, runs go ahead without asking." } else { "Each run still asks before every action." }
            )))
        }
        "change_schedule" => {
            let id = js::string(args.get("id"));
            let Some(e) = s.get(&id, now as f64) else { return Err("No schedule with that id.".into()) };
            let action = js::string(args.get("action"));
            if action == "off" {
                return Ok(None);
            }
            Ok(Some(format!("{} the schedule \"{}\" ({}).", if action == "remove" { "Remove" } else { "Switch on" }, js::string(e.get("name")), js::string(e.get("says")))))
        }
        _ => Ok(None),
    }
}

/// Runs a schedule tool (after its card, if it had one).
pub fn run(env: &Env, name: &str, args: &Value, now: i64) -> Result<String, String> {
    off(env)?;
    let m = machine(env);
    let s = Schedules { cfg: &env.cfg, m: &m };
    let now = now as f64;
    match name {
        "schedule_job" => {
            let task = js::slice(js::trim(&js::string(args.get("task"))), 2000);
            let e = s.add(&js::string(args.get("name")), json!({ "kind": "chat", "task": task }), &when_from(args)?, true, now)?;
            Ok(format!("Scheduled \"{}\" ({}). Next: {}. It can be switched off or removed in Settings, Hands.", js::string(e.get("name")), js::string(e.get("says")), when_text(&m, &e["nextDue"])))
        }
        "list_schedules" => {
            let l = s.list(now);
            if l.is_empty() {
                return Ok("No schedules yet.".into());
            }
            Ok(l.iter()
                .map(|e| {
                    let state = if js::truthy(e.get("enabled")) { format!("on, next {}", when_text(&m, &e["nextDue"])) } else { "off".into() };
                    let last = match e.get("lastResult").filter(|r| js::truthy(Some(r))) {
                        Some(r) => format!(", last run {}", if js::truthy(r.get("ok")) { "done" } else { "did not finish" }),
                        None => String::new(),
                    };
                    format!("- {}: \"{}\" ({}), {state}{last}", js::string(e.get("id")), js::string(e.get("name")), js::string(e.get("says")))
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "change_schedule" => {
            let id = js::string(args.get("id"));
            if js::string(args.get("action")) == "remove" {
                return Ok(if s.remove(&id, now) { "Removed." } else { "It was already gone." }.into());
            }
            let e = s.update(&id, &json!({ "enabled": js::string(args.get("action")) == "on" }), now)?;
            Ok(format!("\"{}\" is {}.", js::string(e.get("name")), if js::truthy(e.get("enabled")) { "on" } else { "off" }))
        }
        _ => Err(format!("{name} isn't a Schedules tool.")),
    }
}

/// runScheduled: the words a due schedule is started with in the Schedules chat, or None when it has nothing to do.
pub fn scheduled_text(e: &Value) -> Option<String> {
    let task = if e.pointer("/job/kind") == Some(&json!("chat")) { js::string(e.pointer("/job/task")) } else { String::new() };
    if task.is_empty() {
        return None;
    }
    Some(format!("(Scheduled job \"{}\", {}{}.) {task}", js::string(e.get("name")), js::string(e.get("says")), if js::truthy(e.get("late")) { ", catching up on a missed run" } else { "" }))
}

/// One tick of the schedule clock (schedules.js startTicker): each due schedule starts in the Schedules chat, and is
/// marked as run. Nothing is due while the Hand is off, and the owner's schedules wait while another profile is in
/// (profileNow), so they never run in that person's chats.
pub fn tick(desk: &super::live::Desk, cfg: &serde_json::Value, m: &crate::Machine, now: f64) -> usize {
    if js::truthy(cfg.get("profileNow")) {
        return 0;
    }
    let s = Schedules { cfg, m };
    let on = crate::hands::hand_on(cfg, "schedules", m.os());
    let mut n = 0;
    for e in s.due(now, on, &[]) {
        let id = js::string(e.get("id"));
        let (ok, note) = match scheduled_text(&e) {
            None => (false, "nothing to do".to_string()),
            Some(text) => {
                let r = desk.chat(&json!({ "sessionId": SESSION, "text": text }));
                desk.broadcast(json!({ "type": "schedule-run", "name": e["name"], "session": SESSION }));
                match (r.status == 200).then(|| r.body.get("jobId").and_then(Value::as_str).map(str::to_string)).flatten() {
                    Some(job) => (true, format!("started in the Schedules chat ({})", js::slice(&job, 8))),
                    None => (false, "the chat didn't take it".to_string()),
                }
            }
        };
        s.mark_ran(&id, ok, &note, now);
        n += 1;
    }
    n
}

/// GET /api/hands/schedules (schedulesView).
pub fn view(cfg: &Value, m: &crate::Machine, now: f64) -> Value {
    let s = Schedules { cfg, m };
    json!({ "on": crate::hands::hand_on(cfg, "schedules", m.os()), "list": s.list(now), "next": s.next_run(now), "windowsTask": cfg.get("scheduleTask") == Some(&json!(true)), "platform": m.platform })
}

/// POST /api/hands/schedules { id, on } | { remove }: the person's click is the OK. { windowsTask } is post_route's.
pub fn post(cfg: &Value, m: &crate::Machine, body: &Value, now: f64) -> Result<Value, String> {
    let s = Schedules { cfg, m };
    if js::truthy(body.get("remove")) {
        s.remove(&js::string(body.get("remove")), now);
        crate::logbook::log(cfg, "hands", "schedule removed (your click)");
    } else if js::truthy(body.get("id")) && body.get("on").is_some() {
        let on = body["on"] == true;
        s.update(&js::string(body.get("id")), &json!({ "enabled": on }), now)?;
        crate::logbook::log(cfg, "hands", &format!("schedule {} (your click)", if on { "on" } else { "off" }));
    }
    Ok(view(cfg, m, now))
}

pub fn get_route(b: &crate::Brain, _c: &crate::Call) -> crate::Reply {
    crate::Reply::ok(view(&b.cfg(), &b.machine, js::now_ms()))
}

pub fn post_route(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Schedules can only be changed on this computer itself.");
    }
    // Wake Lightsmith for schedules (wake_task.rs): the setting is saved only once Windows has the task.
    if let Some(on) = c.body.as_ref().and_then(|x| x.get("windowsTask")).map(|v| *v == true) {
        let done = crate::wake_task::set(b.outside.as_ref(), &b.machine, on, &|p| p.is_file()).and_then(|()| {
            crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "scheduleTask": on })).map_err(|e| format!("Couldn't save that ({e})."))
        });
        if let Err(e) = done {
            return crate::Reply::err(409, &e);
        }
        crate::logbook::log(&b.cfg(), "hands", &format!("Windows task \"{}\" {} (your click)", crate::wake_task::NAME, if on { "added" } else { "removed" }));
        return get_route(b, c);
    }
    match post(&b.cfg(), &b.machine, c.body.as_ref().unwrap_or(&Value::Null), js::now_ms()) {
        Ok(v) => crate::Reply::ok(v),
        Err(e) => crate::Reply::err(409, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_from_reads_days_by_name_and_number() {
        let w = when_from(&json!({ "type": "weekly", "at": "9:00", "days": ["Monday", "thu", 6, "nope"] })).unwrap();
        assert_eq!(w, json!({ "type": "weekly", "at": "09:00", "days": [1, 4, 6] }));
        let w = when_from(&json!({ "type": "interval", "everyMinutes": 120 })).unwrap();
        assert_eq!(crate::everyday::describe(&w), "every 2 hours");
        assert_eq!(when_from(&json!({ "type": "interval", "everyMinutes": 2 })).unwrap_err(), "Every so many minutes needs at least 5 minutes.");
    }

    #[test]
    fn a_due_schedule_says_what_it_is() {
        let e = json!({ "name": "Tidy", "says": "every day at 09:00", "late": true, "job": { "kind": "chat", "task": "tidy Downloads" } });
        assert_eq!(scheduled_text(&e).unwrap(), "(Scheduled job \"Tidy\", every day at 09:00, catching up on a missed run.) tidy Downloads");
        assert_eq!(scheduled_text(&json!({ "job": { "kind": "files" } })), None);
    }
}
