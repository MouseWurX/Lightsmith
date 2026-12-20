// The Routines Hand's tool for the chat: `routines` (hands-routines.js routineTools). The brain can list the routines
// the person built in the Routines editor, run one now (one card first), or read its last runs. Making and changing
// routines is only ever done by the person, in the editor: there is no action for it.
//
// The store, the checks and the runner are the app's own (routines.rs, routine_run.rs); the chat reaches them through
// a `RoutinesDoor` (the brain's runner in the app, `BrainRoutines`; a fake in tests).

use super::{Built, Env};
use crate::js;
use serde_json::{json, Map, Value};

/// What the chat's tool reaches: the routines as the Routines page shows them, a routine's last runs, and Run now.
pub trait RoutinesDoor: Send + Sync {
    /// Every routine as routineView gives it (name, starts, on, approved, problems, lastRun, lines), by name.
    fn list(&self) -> Result<Vec<Value>, String>;
    /// One routine's view, or None.
    fn get(&self, id: &str) -> Result<Option<Value>, String>;
    /// Its newest runs, in short (status, steps, startedAt, dry, error).
    fn runs(&self, id: &str) -> Result<Vec<Value>, String>;
    /// Run now (manual: it runs while switched off, still with its OK), waiting for the run to end.
    fn run_now(&self, id: &str) -> Result<RunNow, String>;
    /// A time as Node's toLocaleString writes it on this computer.
    fn stamp(&self, ms: f64) -> String;
}

/// What Run now came to.
pub enum RunNow {
    /// The run, as saved when it ended.
    Ran(Value),
    /// One is going already: this one waits, with n waiting.
    Queued(usize),
    /// It didn't start (switched off with no Run now, the queue full, or the app stopping).
    No,
}

fn hand_on(env: &Env) -> Result<(), String> {
    let os = env.os.key();
    if crate::hands::hand_on(&env.cfg, "routines", os) {
        Ok(())
    } else {
        Err(crate::hands::hand_off_why(&env.cfg, "routines", os))
    }
}

/// check: the card before a run, or None for list and runs. Err when the Hand is off or the routine isn't there.
pub fn check(door: Option<&dyn RoutinesDoor>, env: &Env, args: &Value) -> Built<Result<Option<String>, String>> {
    if let Err(why) = hand_on(env) {
        return Ok(Err(why));
    }
    if js::string_or_empty(args.get("action")) != "run" {
        return Ok(Ok(None));
    }
    let Some(door) = door else { return Ok(Err(NO_DOOR.into())) };
    let v = match door.get(&js::string_or_empty(args.get("id"))) {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(Err("No routine with that id. Use action list.".into())),
        Err(e) => return Ok(Err(e)),
    };
    let lines: Vec<String> = v["lines"].as_array().map(|l| l.iter().map(|x| js::string_or_empty(x.get("text"))).collect()).unwrap_or_default();
    Ok(Ok(Some(format!("Run the routine \"{}\" now. It does: {}", js::string_or_empty(v.get("name")), js::slice(&lines.join("; "), 600)))))
}

const NO_DOOR: &str = "The routines aren't reachable from this chat.";

/// run: list, runs, or a run now. Err(message) is a thrown error ("Error: ...").
pub fn run(door: Option<&dyn RoutinesDoor>, env: &Env, args: &Value) -> Result<String, String> {
    hand_on(env)?;
    let door = door.ok_or(NO_DOOR)?;
    let id = js::string_or_empty(args.get("id"));
    match js::string_or_empty(args.get("action")).as_str() {
        "list" => Ok(list_text(&door.list()?)),
        "runs" => Ok(runs_text(&door.runs(&id)?, &|ms| door.stamp(ms))),
        _ => Ok(match door.run_now(&id)? {
            RunNow::Queued(n) => format!("It's already running; this run waits its turn ({n} waiting)."),
            RunNow::Ran(r) => {
                let steps = r["steps"].as_array().map_or(0, Vec::len);
                format!("Ran it: {}{}, {steps} steps.", js::string(r.get("status")), err_part(&r, " (", ")"))
            }
            RunNow::No => "It didn't start.".into(),
        }),
    }
}

fn err_part(v: &Value, open: &str, close: &str) -> String {
    if js::truthy(v.get("error")) {
        format!("{open}{}{close}", js::string(v.get("error")))
    } else {
        String::new()
    }
}

/// The list as the brain reads it.
pub fn list_text(list: &[Value]) -> String {
    if list.is_empty() {
        return "No routines yet. They are made in the Routines editor (Settings, Hands, Routines).".into();
    }
    list.iter()
        .map(|v| {
            let state = if v["on"] == true {
                "On"
            } else if js::truthy(v.get("approved")) {
                "Off"
            } else {
                "Needs an OK"
            };
            let problems = v["problems"].as_array().map_or(0, Vec::len);
            let last = if js::truthy(v.get("lastRun")) { format!(". Last run: {}{}", js::string(v["lastRun"].get("status")), err_part(&v["lastRun"], " (", ")")) } else { String::new() };
            format!(
                "- {}: \"{}\", starts {}. {state}{}{last}",
                js::string(v.get("id")),
                js::string(v.get("name")),
                js::string(v.get("starts")),
                if problems > 0 { format!(", {problems} problem(s)") } else { String::new() }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A routine's last 10 runs as the brain reads them.
pub fn runs_text(runs: &[Value], stamp: &dyn Fn(f64) -> String) -> String {
    if runs.is_empty() {
        return "No runs yet.".into();
    }
    runs.iter()
        .take(10)
        .map(|x| format!("- {}: {}{}, {} steps{}", stamp(js::number(x.get("startedAt"))), js::string(x.get("status")), if js::truthy(x.get("dry")) { " (test)" } else { "" }, js::string(x.get("steps")), err_part(x, ": ", "")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The brain's own routines and runner.
pub struct BrainRoutines(pub crate::Brain);

impl BrainRoutines {
    fn store(&self) -> crate::routines::Store {
        let cfg = self.0.cfg();
        crate::routines::Store::new(std::path::Path::new(cfg.get("dataDir").and_then(Value::as_str).unwrap_or("")))
    }
}

impl RoutinesDoor for BrainRoutines {
    fn list(&self) -> Result<Vec<Value>, String> {
        crate::routines::list(&self.store()).map_err(|e| e.1)
    }
    fn get(&self, id: &str) -> Result<Option<Value>, String> {
        crate::routines::get_view(&self.store(), id).map_err(|e| e.1)
    }
    fn runs(&self, id: &str) -> Result<Vec<Value>, String> {
        self.store().runs(id, false).map_err(|e| e.1)
    }
    fn run_now(&self, id: &str) -> Result<RunNow, String> {
        let runner = self.0.routines();
        let mut trigger = Map::new();
        trigger.insert("at".into(), json!(crate::routine_run::locale_string(&self.0.machine, js::now_ms() as i64)));
        // On this thread, inside the turn, as Node awaits it: what the run saves is one of the turn's changes.
        Ok(match runner.start_here(id, trigger, true)? {
            Err(n) => RunNow::Queued(n),
            Ok(Some(run)) => RunNow::Ran(run),
            Ok(None) => RunNow::No,
        })
    }
    fn stamp(&self, ms: f64) -> String {
        crate::routine_run::locale_string(&self.0.machine, ms as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_and_runs_read_as_nodes() {
        assert_eq!(list_text(&[]), "No routines yet. They are made in the Routines editor (Settings, Hands, Routines).");
        let l = vec![
            json!({ "id": "r1", "name": "A", "starts": "when you press Run now", "on": true, "approved": true, "problems": [], "lastRun": null }),
            json!({ "id": "r2", "name": "B", "starts": "every day at 08:00", "on": false, "approved": false, "problems": [{}, {}], "lastRun": { "status": "failed", "error": "no file" } }),
        ];
        assert_eq!(list_text(&l), "- r1: \"A\", starts when you press Run now. On\n- r2: \"B\", starts every day at 08:00. Needs an OK, 2 problem(s). Last run: failed (no file)");
        assert_eq!(runs_text(&[], &|_| String::new()), "No runs yet.");
        let runs = vec![json!({ "startedAt": 5, "status": "done", "steps": 2 }), json!({ "startedAt": 6, "status": "failed", "dry": true, "steps": 1, "error": "x" })];
        assert_eq!(runs_text(&runs, &|ms| format!("t{ms}")), "- t5: done, 2 steps\n- t6: failed (test), 1 steps: x");
    }
}
