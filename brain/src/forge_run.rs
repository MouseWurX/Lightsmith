// Starting and stopping a Forge run from Lightsmith's own Lab (Bob's lab-forge-jobs.js forgeStart and forgeStop,
// lab-forge.js launchForge and runPodId). The owner, 7 Dec 2026: rentals go through our own tools, never side scripts.
//
// Start is the press on the purchase card: the card's checks run again (forge.rs forge_start_problems, the Forge ways'
// gate), then `node <forge>/forge/forge.mjs --plan <saved plan>` starts in the Forge's folder, on its own (it keeps
// watching the rented GPU if Lightsmith closes, as Bob's did), with "yes" on its input as the owner's go. Its process
// id goes into <lab>/forge-live.json, which the Forge view reads. Stop ends that process, then asks the Forge to end
// this run's GPU by its id (`forge.mjs --kill <pod>`; a bare --kill would end every Forge GPU). Nothing here reads a
// key's value: the rental key is handed to the Forge in its environment, as Bob did.

use crate::forge::{self, FORGE_KEY};
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_pages::forge_dir;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// A RunPod pod id, as Bob checks it.
pub fn pod_ok(s: &str) -> bool {
    (6..=32).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// lab-forge.js runPodId: the pod this run rented, from the Forge's own per-run record (only its "pod" field is read;
/// the record's token is never read out), else the old shared record.
pub fn run_pod_id(dir: &str, run: &str) -> String {
    let fdir = Path::new(dir).join("out").join("forge");
    let per = if run.is_empty() { None } else { Some(format!("pod-token-{}.json", run.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '_' }).collect::<String>())) };
    for f in per.into_iter().chain(std::iter::once("pod-token.json".to_string())) {
        if let Some(j) = js::read_json_strict(&fdir.join(&f)) {
            let p = js::string_or_empty(get(&j, "pod"));
            if pod_ok(&p) {
                return p;
            }
        }
    }
    String::new()
}

/// Whether a process is still running (Node's process.kill(pid, 0)). 0 is never a run.
pub fn alive(pid: u32) -> bool {
    pid > 0 && imp::alive(pid)
}

/// Ends a process (Node's process.kill(pid)). Never 0, which would be the whole group.
pub fn end(pid: u32) {
    if pid > 0 {
        imp::end(pid);
    }
}

#[cfg(unix)]
mod imp {
    pub fn alive(pid: u32) -> bool {
        // kill(pid, 0) checks without sending anything; EPERM means it is there but someone else's.
        let r = unsafe { libc::kill(pid as i32, 0) };
        r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    pub fn end(pid: u32) {
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
    pub fn alive(pid: u32) -> bool {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0;
            CloseHandle(h);
            ok && code == STILL_ACTIVE as u32
        }
    }
    pub fn end(pid: u32) {
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    pub fn alive(_pid: u32) -> bool {
        false
    }
    pub fn end(_pid: u32) {}
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

pub fn live_file(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("forge-live.json")
}

/// The log of one run: <lab>/forge-runs/<plan>-<time>.log, as Bob names it.
pub fn log_file(cfg: &Value, plan: &str, now_ms: f64) -> PathBuf {
    let stamp: String = js::iso_time(now_ms).replace([':', '.'], "-").chars().take(19).collect();
    lab_dir(cfg).join("forge-runs").join(format!("{plan}-{stamp}.log"))
}

/// What forge-live.json says about a run that was just started.
pub fn live_record(plan_id: &str, plan: &Value, log: &Path, now_ms: f64, pid: u32) -> Value {
    json!({
        "plan": plan_id, "log": js::ps(log), "at": js::num(now_ms), "hours": js::or(get(plan, "hours_max"), &Value::Null), "dollars": js::or(get(plan, "dollars_max"), &Value::Null),
        "run": "", "planRun": js::string_or_empty(get(plan, "run")), "pid": pid,
    })
}

/// The Forge's arguments: a new run, or the end of one GPU by its id.
pub fn forge_args(dir: &str, plan_file: Option<&Path>, kill_pod: Option<&str>) -> Vec<String> {
    let mut a = vec![js::ps(&Path::new(dir).join("forge").join("forge.mjs"))];
    if let Some(p) = plan_file {
        a.push("--plan".into());
        a.push(js::ps(p));
    }
    if let Some(p) = kill_pod {
        a.push("--kill".into());
        a.push(p.into());
    }
    a
}

pub(crate) fn env_with_key(b: &Brain, cfg: &Value) -> Vec<(String, String)> {
    let mut env = crate::lab_run::child_env(b);
    let key = crate::rooms::rent_key(cfg, &b.machine, &b.locked_box(), FORGE_KEY);
    env.retain(|(k, _)| k != FORGE_KEY && k != "ELECTRON_RUN_AS_NODE");
    if !key.is_empty() {
        env.push((FORGE_KEY.into(), key));
    }
    env
}

/// POST /api/lab/forge/start: the press on the purchase card, with the caps it showed.
pub fn post_start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.");
    }
    let cfg = b.cfg();
    let bd = body(c);
    let id = crate::place::slug_of(&js::string_or_empty(get(&bd, "id")));
    let file = lab_dir(&cfg).join("forge-plans").join(format!("{id}.json"));
    let plan = js::read_json_strict(&file).filter(|p| truthy(Some(p)));
    let dir = forge_dir(&cfg, &b.machine);
    let found = !dir.is_empty();
    let running = match forge::forge_live(&cfg) {
        Ok(v) => v.get("running") == Some(&json!(true)),
        Err(r) => return r,
    };
    let drive = if found { forge::on_drive(&dir) } else { vec![] };
    let mut problems = match forge::forge_start_problems(
        plan.as_ref(),
        cfg.get("labForgeStart") == Some(&json!(true)),
        forge::has_key(b, &cfg),
        (get(&bd, "hours"), get(&bd, "dollars")),
        running,
        found,
        found && Path::new(&dir).join("import-lessons.mjs").exists(),
        &drive,
        found && Path::new(&dir).join("forge").join("senses.mjs").exists(),
        &crate::lab_train::support(&dir),
    ) {
        Ok(p) => p,
        Err(e) => return Reply::err(400, &e),
    };
    if let Some(p) = &plan {
        problems.extend(crate::forge_ways::waiting_problems(p, &dir, found));
    }
    if let Some(p) = problems.first() {
        return Reply::err(400, p);
    }
    let plan = plan.unwrap();
    let now = js::now_ms();
    let log = log_file(&cfg, &id, now);
    if let Some(d) = log.parent() {
        if let Err(e) = std::fs::create_dir_all(d) {
            return Reply::err(400, &e.to_string());
        }
    }
    let Ok(out) = std::fs::OpenOptions::new().create(true).append(true).open(&log) else { return Reply::err(400, "The Forge's log couldn't be made.") };
    let Ok(err) = out.try_clone() else { return Reply::err(400, "The Forge's log couldn't be made.") };
    let node = crate::lab_steps::node_program(&b.machine);
    let mut cmd = crate::lab_run::command(&node, &forge_args(&dir, Some(&file), None), &env_with_key(b, &cfg));
    cmd.current_dir(Path::new(&dir).join("forge")).stdin(Stdio::piped()).stdout(Stdio::from(out)).stderr(Stdio::from(err));
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Reply::err(400, &format!("The Forge couldn't start ({e}). It needs Node.js on this computer.")),
    };
    let pid = child.id();
    // The owner's press is the yes the Forge asks for before it rents. The input stays open until it has read it.
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"yes\n");
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(600));
            drop(stdin);
        });
    }
    // Let go of the child: the Forge keeps watching its GPU if Lightsmith closes; its id is on record for Stop.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    if let Err(e) = forge::write_json(&live_file(&cfg), &live_record(&id, &plan, &log, now, pid)) {
        end(pid);
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "started": true }))
}

/// POST /api/lab/forge/stop: end the Forge here, then this run's GPU only.
pub fn post_stop(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Lab jobs can only be started on this replicant matrix itself for now.");
    }
    let cfg = b.cfg();
    let Some(rec) = js::read_json_strict(&live_file(&cfg)).filter(|r| truthy(Some(r))) else { return Reply::err(400, "No Forge run was started from the Lab.") };
    let pid = js::number(get(&rec, "pid"));
    if pid > 0.0 && pid < u32::MAX as f64 {
        end(pid as u32);
    }
    let dir = forge_dir(&cfg, &b.machine);
    let rec_pod = js::string_or_empty(get(&rec, "pod"));
    let plan_run = js::string_or_empty(get(&rec, "planRun"));
    let pod = if dir.is_empty() {
        String::new()
    } else if pod_ok(&rec_pod) {
        rec_pod
    } else {
        run_pod_id(&dir, if plan_run.is_empty() { js::string_or_empty(get(&rec, "plan")) } else { plan_run }.as_str())
    };
    if !pod.is_empty() {
        let log = js::string_or_empty(get(&rec, "log"));
        let out = std::fs::OpenOptions::new().create(true).append(true).open(&log).ok();
        let node = crate::lab_steps::node_program(&b.machine);
        let mut cmd = crate::lab_run::command(&node, &forge_args(&dir, None, Some(&pod)), &env_with_key(b, &cfg));
        cmd.current_dir(Path::new(&dir).join("forge")).stdin(Stdio::null());
        match out.and_then(|o| o.try_clone().ok().map(|e| (o, e))) {
            Some((o, e)) => {
                cmd.stdout(Stdio::from(o)).stderr(Stdio::from(e));
            }
            None => {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        // The Forge saves what it can from the GPU before it deletes it, which can take minutes: it runs on its own.
        if let Ok(mut k) = cmd.spawn() {
            std::thread::spawn(move || {
                let _ = k.wait();
            });
        }
    }
    let mut r = rec.clone();
    if let Some(o) = r.as_object_mut() {
        o.insert("pid".into(), json!(0));
        o.insert("stopped".into(), json!(true));
        o.insert("halted".into(), json!(false));
        o.insert("podLeft".into(), json!(""));
    }
    let _ = forge::write_json(&live_file(&cfg), &r);
    Reply::ok(json!({ "stopped": true, "pod": !pod.is_empty() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pod_ids_and_the_run_s_own_record() {
        assert!(pod_ok("abc123") && !pod_ok("ab") && !pod_ok("abc-123") && !pod_ok(&"a".repeat(33)));
        let t = std::env::temp_dir().join(format!("ls-forge-run-{}", std::process::id()));
        let f = t.join("out").join("forge");
        std::fs::create_dir_all(&f).unwrap();
        let dir = t.to_string_lossy().to_string();
        assert_eq!(run_pod_id(&dir, "my run"), "");
        std::fs::write(f.join("pod-token.json"), r#"{"pod":"old111","token":"x"}"#).unwrap();
        assert_eq!(run_pod_id(&dir, "my run"), "old111", "the old shared record is the fallback");
        std::fs::write(f.join("pod-token-my_run.json"), r#"{"pod":"new222","token":"x"}"#).unwrap();
        assert_eq!(run_pod_id(&dir, "my run"), "new222");
        std::fs::write(f.join("pod-token-bad.json"), r#"{"pod":"../x"}"#).unwrap();
        assert_eq!(run_pod_id(&dir, "bad"), "old111");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn the_forge_is_asked_for_one_run_or_one_gpu() {
        let a = forge_args("/f", Some(Path::new("/lab/forge-plans/x.json")), None);
        assert_eq!(a[1..], ["--plan".to_string(), "/lab/forge-plans/x.json".into()]);
        assert!(a[0].ends_with("forge.mjs"));
        let k = forge_args("/f", None, Some("abc123"));
        assert_eq!(k[1..], ["--kill".to_string(), "abc123".into()], "never a bare --kill");
    }

    #[test]
    fn the_live_record_holds_what_the_view_reads() {
        let r = live_record("x", &json!({ "hours_max": 6, "dollars_max": 40, "run": "r1" }), Path::new("/l/x.log"), 1000.0, 42);
        assert_eq!(r["pid"], 42);
        assert_eq!(r["hours"], 6);
        assert_eq!(r["planRun"], "r1");
        assert!(!alive(0), "0 is never a run");
    }
}
