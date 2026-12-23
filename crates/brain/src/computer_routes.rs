// Group "everyday-writes" and "backup-writes": the writes of Settings' everyday helpers and This computer, as Bob's
// src/everyday-routes.js, server.js and checkins.js answer them:
//   POST /api/everyday/spending { remove }       take a line off the spending sheet (sealed with Bob's locked box)
//   POST /api/everyday/seen { dot }              the tray dot: the app shell's own business, answered ok
//   POST /api/everyday/focus { minutes } | { stop }  start or stop the focus timer
//   POST /api/everyday/profiles { add, passcode? } | { remove } | { rename, name } | { codeAsked } | { setCode } |
//        { clearCode }                           people on a shared computer (profiles.js), as the owner
//   POST /api/users/switch { who, code }         Switch user
//   POST /api/checkins { enabled, how, at, hours, own, checks } | { runNow }
//
// Backups are backup.rs, people people.rs and the check-ins themselves checkins.rs; these are only their settings.
// The focus timer counts here; holding check-ins and reminders back while it runs, and its summary in the chat, are
// the chat desk's, not wired yet.

use crate::config::Settings;
use crate::js::{self, get, truthy};
use crate::{people, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

fn data(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir")))
}

fn body(c: &Call) -> Value {
    match &c.body {
        Some(v @ Value::Object(_)) => v.clone(),
        _ => json!({}),
    }
}

fn everyday_not_here() -> Reply {
    Reply::err(403, "Everyday helpers only open on this replicant matrix itself.")
}

fn log(cfg: &Value, kind: &str, text: &str) {
    crate::logbook::log(cfg, kind, text);
}

// ---------------------------------------------------------------- the spending sheet (receipts.js)

/// POST /api/everyday/spending { remove }: removeRow, then saveSheet sealed with Bob's locked box.
pub fn post_spending(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    let cfg = b.cfg();
    let id = js::string_or_empty(body(c).get("remove").filter(|v| truthy(Some(v))));
    let rows = match crate::everyday::load_sheet(b, &cfg) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let left: Vec<Value> = rows.iter().filter(|r| r.get("id").and_then(Value::as_str) != Some(id.as_str())).cloned().collect();
    if left.len() == rows.len() {
        return Reply::err(400, "That line isn't on the sheet.");
    }
    if let Err(e) = save_sheet(b, &cfg, &left) {
        return Reply::err(500, &e);
    }
    log(&cfg, "settings", "spending sheet: a line taken off (your click)");
    Reply::ok(json!({ "count": left.len() }))
}

/// receipts.js saveSheet: the newest 5000 lines, never kept plain.
fn save_sheet(b: &Brain, cfg: &Value, rows: &[Value]) -> Result<(), String> {
    if let Some(r) = crate::agent::receipts::save_person_rows(cfg, rows) {
        return r;
    }
    let bx = b.locked_box();
    if !bx.ready() {
        return Err("Bob's locked box isn't open, so the sheet wasn't saved (it's never kept plain).".into());
    }
    let list: Vec<Value> = rows.iter().take(5000).cloned().collect();
    let iv: [u8; 12] = crate::agent::live::random_bytes(12).try_into().unwrap();
    let sealed = bx.seal_with_iv(&crate::saving::compact(&json!(list)), iv).ok_or("Bob's locked box isn't open, so the sheet wasn't saved (it's never kept plain).")?;
    let file = data(cfg).join("spending.json");
    let part = data(cfg).join("spending.json.part");
    std::fs::create_dir_all(data(cfg)).map_err(|e| e.to_string())?;
    std::fs::write(&part, crate::saving::compact(&json!({ "format": 1, "sheet": sealed }))).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &file).map_err(|e| e.to_string())
}

/// POST /api/everyday/seen { dot }: the window says whether something came in while nobody looked. The tray dot is
/// the app shell's.
pub fn post_seen(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- the focus timer (everyday.js Focus)

const MAX_FOCUS: f64 = 240.0;

#[derive(Clone)]
struct FocusRun {
    minutes: i64,
    until: f64,
}

fn focus_runs() -> &'static Mutex<HashMap<PathBuf, FocusRun>> {
    static F: std::sync::OnceLock<Mutex<HashMap<PathBuf, FocusRun>>> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

/// Focus.view at `now`. A timer whose time is up ends when it is next looked at (Node's tick every few seconds).
pub fn focus_view(cfg: &Value, now: f64) -> Value {
    let mut all = focus_runs().lock().unwrap();
    let key = data(cfg);
    if all.get(&key).is_some_and(|r| now >= r.until) {
        all.remove(&key);
    }
    match all.get(&key) {
        None => json!({ "on": false }),
        Some(r) => json!({ "on": true, "minutes": r.minutes, "until": js::iso_time(r.until), "leftSeconds": js::num(((r.until - now) / 1000.0).round().max(0.0)), "held": 0 }),
    }
}

/// POST /api/everyday/focus { minutes } | { stop: true }.
pub fn post_focus(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    let cfg = b.cfg();
    let body = body(c);
    let now = js::now_ms();
    if body.get("stop") == Some(&Value::Bool(true)) {
        focus_runs().lock().unwrap().remove(&data(&cfg));
        log(&cfg, "settings", "focus timer: stopped early (your click)");
        return Reply::ok(focus_view(&cfg, now));
    }
    if cfg.get("focusTimer") != Some(&Value::Bool(true)) {
        return Reply::err(400, "The focus timer is off. It's in Settings, 🗓 Everyday helpers.");
    }
    let m = js::round(js::number(body.get("minutes")));
    if !m.is_finite() || !(1.0..=MAX_FOCUS).contains(&m) {
        return Reply::err(400, &format!("Pick 1 to {MAX_FOCUS} minutes."));
    }
    focus_runs().lock().unwrap().insert(data(&cfg), FocusRun { minutes: m as i64, until: now + m * 60000.0 });
    log(&cfg, "settings", &format!("focus timer: {m} minutes (your click)"));
    Reply::ok(focus_view(&cfg, now))
}

// ---------------------------------------------------------------- people (people.rs)

/// POST /api/everyday/profiles.
pub fn post_profiles(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    let cfg = b.cfg();
    let body = body(c);
    let s = |k: &str| body.get(k).and_then(Value::as_str);
    let r = if s("add").is_some() {
        people::add(&cfg, body.get("add"), body.get("passcode"))
    } else if let Some(id) = s("remove") {
        people::remove(b, &cfg, id)
    } else if let Some(id) = s("rename") {
        people::rename(&cfg, id, body.get("name"))
    } else if body.get("codeAsked") == Some(&Value::Bool(true)) {
        people::code_asked(&cfg)
    } else if let Some(code) = s("setCode") {
        people::set_passcode(b, &cfg, code)
    } else if let Some(code) = s("clearCode") {
        people::clear_passcode(b, &cfg, code)
    } else {
        Err(Reply::err(400, "Nothing to do."))
    };
    match r {
        Err(r) => r,
        Ok(()) => Reply::ok(people::view(&b.cfg())),
    }
}

/// POST /api/users/switch { who, code }.
pub fn post_switch(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Users can only be switched on this computer itself.");
    }
    let body = body(c);
    let s = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("");
    people::switch(b, s("who"), s("code"))
}

// ---------------------------------------------------------------- check-ins (checkins.js CheckIns.change)

fn checkins_file(cfg: &Value) -> PathBuf {
    data(cfg).join("checkins.json")
}

pub(crate) fn checkins_state(cfg: &Value) -> Map<String, Value> {
    match std::fs::read_to_string(checkins_file(cfg)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

pub(crate) fn save_checkins_state(cfg: &Value, st: &Map<String, Value>) {
    let f = checkins_file(cfg);
    let _ = std::fs::create_dir_all(data(cfg));
    let tmp = data(cfg).join(format!("checkins.json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, crate::saving::spaced(&Value::Object(st.clone()), 2)).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// POST /api/checkins: change the settings (switching on, or a new time, counts from now), or Run now.
pub fn post_checkins(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Check-ins can only be changed on this computer itself.");
    }
    let body = body(c);
    if truthy(body.get("runNow")) {
        let ran = crate::checkins::run(b, crate::checkins::Run { force: true, own_only: false }, js::now_ms());
        let mut v = crate::everyday::checkins_view(&b.cfg(), &b.machine, js::now_ms());
        v["ran"] = ran;
        return Reply::ok(v);
    }
    let cfg = b.cfg();
    let before = crate::everyday::clean_checkins(cfg.get("checkins").filter(|v| truthy(Some(v))).unwrap_or(&json!({})));
    let mut merged = before.as_object().cloned().unwrap_or_default();
    for k in ["enabled", "how", "at", "hours", "own", "checks"] {
        if let Some(v) = body.get(k) {
            merged.insert(k.into(), v.clone());
        }
    }
    let mut checks = before["checks"].as_object().cloned().unwrap_or_default();
    if let Some(Value::Object(p)) = body.get("checks") {
        for (k, v) in p {
            checks.insert(k.clone(), v.clone());
        }
    }
    merged.insert("checks".into(), Value::Object(checks));
    let next = crate::everyday::clean_checkins(&Value::Object(merged));
    let mut s = Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&json!({ "checkins": next })) {
        return Reply::err(409, &e.to_string());
    }
    let cfg = s.cfg.clone();
    let now = js::now_ms();
    let timing = ["enabled", "how", "at", "hours"].iter().any(|k| before[*k] != next[*k]);
    let on = next["enabled"] == true;
    if timing && on {
        let mut st = checkins_state(&cfg);
        st.insert("enabledAt".into(), json!(js::iso_time(now)));
        st.insert("ownWaiting".into(), Value::Null);
        save_checkins_state(&cfg, &st);
    } else if on {
        // view's nextDue: switched on with no start time yet counts from now, once.
        let mut st = checkins_state(&cfg);
        let parsed = |k: &str| st.get(k).filter(|v| truthy(Some(v))).map(|v| crate::everyday::date_parse(&b.machine, &js::string(Some(v)))).filter(|t| t.is_finite() && *t != 0.0);
        if parsed("lastRun").is_none() && parsed("enabledAt").is_none() {
            st.insert("enabledAt".into(), json!(js::iso_time(now)));
            save_checkins_state(&cfg, &st);
        }
    }
    if before["enabled"] != next["enabled"] {
        let says = crate::everyday::checkins_view(&cfg, &b.machine, now)["says"].as_str().unwrap_or("").to_string();
        log(&cfg, "check-in", &if on { format!("check-ins on ({says})") } else { "check-ins off".into() });
    }
    Reply::ok(crate::everyday::checkins_view(&cfg, &b.machine, now))
}

// ---------------------------------------------------------------- backups (backup.js)

/// backup.js isInsideDir: the same folder or one inside it, letter case ignored.
pub fn is_inside_dir(root: &str, target: &str) -> bool {
    if root.is_empty() || target.is_empty() {
        return false;
    }
    let r = js::ps(&js::resolve(Path::new(root))).to_lowercase();
    let t = js::ps(&js::resolve(Path::new(target))).to_lowercase();
    t == r || t.starts_with(&format!("{r}{}", std::path::MAIN_SEPARATOR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_the_inn_is_refused() {
        assert!(is_inside_dir("/home/a/inn", "/home/a/inn"));
        assert!(is_inside_dir("/home/a/inn", "/home/a/INN/backups"));
        assert!(!is_inside_dir("/home/a/inn", "/home/a/inn2"));
        assert!(!is_inside_dir("", "/x"));
    }

    #[test]
    fn a_focus_timer_ends_when_its_time_is_up() {
        let cfg = json!({ "dataDir": "/nowhere/focus-test" });
        focus_runs().lock().unwrap().insert(data(&cfg), FocusRun { minutes: 1, until: 1000.0 + 60000.0 });
        assert_eq!(focus_view(&cfg, 1000.0)["leftSeconds"], json!(60));
        assert_eq!(focus_view(&cfg, 61000.0), json!({ "on": false }));
    }
}
