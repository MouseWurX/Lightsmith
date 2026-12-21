// The schedules the Schedules Hand keeps (schedules.js Schedules): "every Monday at 9:00 tidy Downloads", "every 2
// hours check the build". They live in the data folder's schedules.json and the brain runs them itself while it is
// open (the ticker in agent/schedules_hand.rs). The clock itself (cleanWhen, nextAfter, describe) is everyday.rs's.
//
// Missed runs (the app was closed, the computer asleep) catch up once: the entry is due once, and after it runs the
// next time counts from the run, so a week away gives one catch-up, not seven.
//
// Node's Windows Task Scheduler opt-in (installer\bob-schedule.ps1, which wakes Bob.exe) is not ported: Lightsmith's
// program is a different one, and the route answers so.

use crate::config::Machine;
use crate::everyday::{clean_when, date_parse, describe, next_after};
use crate::js::{self, truthy};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const MAX_SCHEDULES: usize = 100;

fn file(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string(cfg.get("dataDir"))).join("schedules.json")
}

fn to_ms(m: &Machine, v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) if !s.is_empty() => date_parse(m, s),
        _ => f64::NAN,
    }
}

fn first_time(list: &[f64]) -> f64 {
    list.iter().copied().find(|x| *x != 0.0 && !x.is_nan()).unwrap_or(f64::NAN)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The schedules of one home, on one computer's clock.
pub struct Schedules<'a> {
    pub cfg: &'a Value,
    pub m: &'a Machine,
}

impl Schedules<'_> {
    fn log(&self, text: &str) {
        crate::logbook::log(self.cfg, "schedules", text);
    }

    fn read(&self) -> Vec<Value> {
        let Ok(raw) = std::fs::read_to_string(file(self.cfg)) else { return vec![] };
        match serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
            Ok(j) => j.get("schedules").and_then(Value::as_array).map(|a| a.iter().filter(|e| truthy(Some(e)) && truthy(e.get("id")) && truthy(e.get("when"))).cloned().collect()).unwrap_or_default(),
            Err(_) => {
                // A broken file is kept to one side (never deleted) and the list starts empty.
                let f = file(self.cfg);
                let _ = std::fs::rename(&f, format!("{}.broken-{}", f.display(), js::now_ms() as i64));
                self.log("schedules.json could not be read; kept a copy and started an empty list");
                vec![]
            }
        }
    }

    fn write(&self, list: &[Value], now: f64) -> Result<(), String> {
        let f = file(self.cfg);
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let out: Vec<Value> = list
            .iter()
            .map(|e| {
                let mut o = e.clone();
                o["nextDue"] = json!(self.next(e, now).map(js::iso_time).unwrap_or_default());
                o
            })
            .collect();
        let text = serde_json::to_string_pretty(&json!({ "version": 1, "schedules": out })).map_err(|e| e.to_string())?;
        let tmp = format!("{}.{}.tmp", f.display(), std::process::id());
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
    }

    /// When an entry is next due: the first time after its last run (or after it was switched on). In the past means it
    /// was missed, and it stays due (once) until it runs.
    fn next(&self, e: &Value, now: f64) -> Option<f64> {
        if !truthy(e.get("enabled")) || truthy(e.get("done")) {
            return None;
        }
        let anchor = first_time(&[to_ms(self.m, e.get("lastRun")), to_ms(self.m, e.get("enabledAt")), to_ms(self.m, e.get("createdAt")), now]);
        next_after(self.m, &e["when"], anchor, anchor).ok().flatten()
    }

    fn shown(&self, e: &Value, now: f64) -> Value {
        let mut o = e.clone();
        o["nextDue"] = json!(self.next(e, now).map(js::iso_time).unwrap_or_default());
        o["says"] = json!(describe(&e["when"]));
        o
    }

    /// Every entry with nextDue (ISO, or '' when it won't run again) and its "when" in words.
    pub fn list(&self, now: f64) -> Vec<Value> {
        self.read().iter().map(|e| self.shown(e, now)).collect()
    }

    pub fn get(&self, id: &str, now: f64) -> Option<Value> {
        self.list(now).into_iter().find(|e| e["id"] == id)
    }

    pub fn add(&self, name: &str, job: Value, when: &Value, enabled: bool, now: f64) -> Result<Value, String> {
        let mut list = self.read();
        if list.len() >= MAX_SCHEDULES {
            return Err(format!("Bob keeps at most {MAX_SCHEDULES} schedules. Remove one first."));
        }
        let nm = js::slice(js::trim(&one_line(name)), 80);
        if nm.is_empty() {
            return Err("Give the schedule a name.".into());
        }
        if !job.is_object() {
            return Err("Say what Bob should do.".into());
        }
        let when = clean_when(when)?;
        let at = js::iso_time(now);
        let id = js::slice(&crate::agent::live::new_uuid(), 8);
        let e = json!({ "id": id, "name": nm, "job": job, "when": when, "enabled": enabled, "createdAt": at, "enabledAt": if enabled { at.clone() } else { String::new() }, "lastRun": "", "lastResult": null, "runs": 0 });
        list.push(e);
        self.write(&list, now)?;
        self.log(&format!("added \"{nm}\" ({}){}", describe(&when), if enabled { ", switched on" } else { ", switched off" }));
        self.get(&id, now).ok_or_else(|| "That schedule is gone.".to_string())
    }

    /// A change: name, job, when or enabled. A new time, or switching on, counts from now (no catch-up at once).
    pub fn update(&self, id: &str, patch: &Value, now: f64) -> Result<Value, String> {
        let mut list = self.read();
        let at = js::iso_time(now);
        let Some(e) = list.iter_mut().find(|x| x["id"] == id) else { return Err("That schedule is gone.".into()) };
        if let Some(n) = patch.get("name").filter(|v| !v.is_null()) {
            let nm = js::slice(js::trim(&one_line(&js::string(Some(n)))), 80);
            if nm.is_empty() {
                return Err("Give the schedule a name.".into());
            }
            e["name"] = json!(nm);
        }
        if let Some(j) = patch.get("job").filter(|v| !v.is_null()) {
            if !j.is_object() {
                return Err("Say what Bob should do.".into());
            }
            e["job"] = j.clone();
        }
        if let Some(w) = patch.get("when").filter(|v| !v.is_null()) {
            e["when"] = clean_when(w)?;
            e["enabledAt"] = json!(at);
            e["lastRun"] = json!("");
            e["done"] = json!(false);
        }
        if let Some(on) = patch.get("enabled").filter(|v| !v.is_null()) {
            let on = truthy(Some(on));
            if on != truthy(e.get("enabled")) {
                e["enabled"] = json!(on);
                if on {
                    e["enabledAt"] = json!(at);
                    e["lastRun"] = json!("");
                    e["done"] = json!(false);
                }
            }
        }
        let line = format!("changed \"{}\" ({}, {})", js::string(e.get("name")), describe(&e["when"]), if truthy(e.get("enabled")) { "on" } else { "off" });
        self.write(&list, now)?;
        self.log(&line);
        self.get(id, now).ok_or_else(|| "That schedule is gone.".to_string())
    }

    pub fn remove(&self, id: &str, now: f64) -> bool {
        let list = self.read();
        let Some(e) = list.iter().find(|x| x["id"] == id) else { return false };
        let name = js::string(e.get("name"));
        let rest: Vec<Value> = list.iter().filter(|x| x["id"] != id).cloned().collect();
        if self.write(&rest, now).is_err() {
            return false;
        }
        self.log(&format!("removed \"{name}\""));
        true
    }

    /// Entries whose time has come, oldest first, each once however many times it was missed; `busy` holds the ones
    /// still running. Nothing is due while `on` is false (the Schedules Hand off).
    pub fn due(&self, now: f64, on: bool, busy: &[String]) -> Vec<Value> {
        if !on {
            return vec![];
        }
        let mut d: Vec<(f64, Value)> = self.read().into_iter().filter_map(|e| self.next(&e, now).filter(|at| *at <= now).map(|at| (at, e))).filter(|(_, e)| !busy.iter().any(|b| e["id"] == b.as_str())).collect();
        d.sort_by(|a, b| a.0.total_cmp(&b.0));
        d.into_iter()
            .map(|(at, e)| {
                let mut o = e.clone();
                o["dueAt"] = json!(js::iso_time(at));
                o["late"] = json!(now - at > 60_000.0);
                o["says"] = json!(describe(&e["when"]));
                o
            })
            .collect()
    }

    /// Records a run; a "once" schedule is done after it.
    pub fn mark_ran(&self, id: &str, ok: bool, note: &str, now: f64) -> Option<Value> {
        let mut list = self.read();
        let e = list.iter_mut().find(|x| x["id"] == id)?;
        let at = js::iso_time(now);
        e["lastRun"] = json!(at);
        e["lastResult"] = json!({ "ok": ok, "note": js::slice(note, 300), "at": at });
        e["runs"] = json!(e["runs"].as_f64().unwrap_or(0.0) as i64 + 1);
        if e["when"]["type"] == "once" {
            e["done"] = json!(true);
            e["enabled"] = json!(false);
        }
        let line = format!("ran \"{}\": {}{}", js::string(e.get("name")), if ok { "done" } else { "did not finish" }, if note.is_empty() { String::new() } else { format!(" ({note})") });
        self.write(&list, now).ok()?;
        self.log(&line);
        self.get(id, now)
    }

    /// The soonest upcoming run ({ id, name, at }), or null.
    pub fn next_run(&self, now: f64) -> Value {
        let mut best: Option<(f64, Value)> = None;
        for e in self.read() {
            if let Some(at) = self.next(&e, now) {
                if best.as_ref().is_none_or(|(b, _)| at < *b) {
                    best = Some((at, e));
                }
            }
        }
        best.map_or(Value::Null, |(at, e)| json!({ "id": e["id"], "name": e["name"], "at": js::iso_time(at) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> (PathBuf, Value) {
        let dir = std::env::temp_dir().join(format!("ls-sched-{}", crate::agent::live::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = json!({ "dataDir": dir.display().to_string() });
        (dir, cfg)
    }

    #[test]
    fn a_schedule_is_added_falls_due_once_and_runs_from_then() {
        let (dir, cfg) = home();
        let m = Machine::test();
        let s = Schedules { cfg: &cfg, m: &m };
        let t0 = 1_781_524_800_000.0; // Monday, June 15, 2026, 12:00 UTC
        let e = s.add("Tidy  Downloads", json!({ "kind": "chat", "task": "tidy" }), &json!({ "type": "interval", "everyMinutes": 60 }), true, t0).unwrap();
        assert_eq!(e["name"], "Tidy Downloads");
        assert_eq!(e["says"], "every hour");
        assert_eq!(e["nextDue"], js::iso_time(t0 + 3_600_000.0));
        let id = e["id"].as_str().unwrap().to_string();
        assert!(s.due(t0 + 1000.0, true, &[]).is_empty());
        // Three hours later: due once, late.
        let d = s.due(t0 + 3.0 * 3_600_000.0, true, &[]);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0]["late"], true);
        assert!(s.due(t0 + 3.0 * 3_600_000.0, false, &[]).is_empty(), "nothing is due while the Hand is off");
        assert!(s.due(t0 + 3.0 * 3_600_000.0, true, std::slice::from_ref(&id)).is_empty(), "a running one isn't handed out again");
        let r = s.mark_ran(&id, true, "", t0 + 3.0 * 3_600_000.0).unwrap();
        assert_eq!(r["runs"], 1);
        assert_eq!(r["nextDue"], js::iso_time(t0 + 4.0 * 3_600_000.0));
        // Off and on again counts from then.
        s.update(&id, &json!({ "enabled": false }), t0).unwrap();
        assert_eq!(s.next_run(t0), Value::Null);
        assert!(s.remove(&id, t0));
        assert!(!s.remove(&id, t0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_once_schedule_is_done_after_its_run_and_bad_times_are_refused() {
        let (dir, cfg) = home();
        let m = Machine::test();
        let s = Schedules { cfg: &cfg, m: &m };
        let t0 = 1_781_524_800_000.0;
        assert_eq!(s.add("x", json!({}), &json!({ "type": "daily", "at": "25:00" }), true, t0).unwrap_err(), "The time should look like 09:00 (24-hour).");
        let e = s.add("Once", json!({ "kind": "chat", "task": "t" }), &json!({ "type": "once", "date": "2026-06-16", "at": "09:00" }), true, t0).unwrap();
        let id = e["id"].as_str().unwrap();
        let r = s.mark_ran(id, false, "stopped", t0).unwrap();
        assert_eq!(r["enabled"], false);
        assert_eq!(r["done"], true);
        assert_eq!(r["nextDue"], "");
        let _ = std::fs::remove_dir_all(dir);
    }
}
