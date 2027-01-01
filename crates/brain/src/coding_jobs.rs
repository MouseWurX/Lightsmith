// A list of coding jobs run one after another with nobody watching (examples/coding_jobs.rs, docs/coding-jobs.md): each
// through the app's own chat loop on a real llama-server, in a new empty folder of its own, with the file tools and
// run_command. Nothing limits how long a job takes. The folder and the whole chat stay. Commands run in a sandbox
// (job_box.rs) that is tried first: where it doesn't hold, no job starts.

use crate::agent::live::{Desk, Setup};
use crate::agent::{Can, Env, Os};
use crate::job_box::{self, JobBox, Sandbox};
use crate::trial::{read, ChatLog, Door, Fixed, Nothing};
use crate::{config, hands, js, Home, Machine};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The tools that run, all kept to the job's folder. Any other answers that it isn't available.
pub const TOOLS: &[&str] = &["use_tools", "show_plan", "read_file", "list_folder", "search_files", "write_file", "edit_file", "run_command", "calculate"];
/// What the command time limit may be, in minutes (config.rs `clean_hands`).
pub const MINUTES: &[u64] = &[1, 5, 15, 30, 60, 120];
/// What a command gets of this computer's own environment; the rest stays out (names, keys, folders).
const KEEP: &[&str] = &["PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "COMSPEC", "OS", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMW6432", "PROGRAMDATA", "COMMONPROGRAMFILES", "COMMONPROGRAMFILES(X86)", "COMMONPROGRAMW6432", "INCLUDE", "LIB", "LIBPATH", "LANG", "LC_ALL"];

type Res<T> = Result<T, String>;

pub struct Job {
    pub id: String,
    pub text: String,
}

/// The jobs in a file's text, one JSON object a line.
pub fn jobs(text: &str, name: &str) -> Res<Vec<Job>> {
    let mut seen = HashSet::new();
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(n, line)| {
        let bad = |why: String| format!("{name} line {}: {why}", n + 1);
        let v: Value = serde_json::from_str(line).map_err(|e| bad(e.to_string()))?;
        if let Some(k) = v.as_object().ok_or_else(|| bad("a job is an object".into()))?.keys().find(|k| !["id", "job", "note"].contains(&k.as_str())) {
            return Err(bad(format!("unknown key {k:?}")));
        }
        let (id, job) = (v["id"].as_str().unwrap_or(""), v["job"].as_str().unwrap_or(""));
        if !folder_name(id) {
            return Err(bad(format!("\"id\" names the job's folder: letters, digits, - and _ (60 at most), not {id:?}")));
        }
        if job.trim().is_empty() {
            return Err(bad("a job needs \"job\", what to do".into()));
        }
        if !seen.insert(id.to_lowercase()) {
            return Err(bad(format!("the id {id} is used twice")));
        }
        Ok(Job { id: id.into(), text: job.into() })
    }).collect()
}

fn folder_name(id: &str) -> bool {
    let low = id.to_lowercase();
    let taken = ["sandbox", "con", "prn", "aux", "nul"].contains(&low.as_str()) || (low.len() == 4 && (low.starts_with("com") || low.starts_with("lpt")));
    !id.is_empty() && id.len() <= 60 && !taken && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// How the jobs are run.
pub struct How {
    /// Settings on top of a fresh profile's. What keeps a job in its box can't be changed by them.
    pub settings: Value,
    /// The name the app words its requests for, such as qwen4:35b.
    pub model: String,
    pub effort: String,
    pub ctx: u64,
    /// The most one command may take; a job itself has no limit.
    pub command_minutes: u64,
    /// The most memory one command and all it starts may hold together (Windows).
    pub memory_gb: u64,
    /// Folders of programs the commands may use, put first on PATH.
    pub tools: Vec<PathBuf>,
    /// More for the commands' environment.
    pub env: Vec<(String, String)>,
}

/// This computer as a job's commands see it: its programs, and nothing about the person.
fn plain_machine(real: &Machine, how: &How) -> Machine {
    let mut env: BTreeMap<String, String> = real.env.iter().filter(|(k, _)| KEEP.contains(&k.to_uppercase().as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    let key = env.keys().find(|k| k.eq_ignore_ascii_case("PATH")).cloned().unwrap_or("PATH".into());
    let sep = if real.os() == "win" { ';' } else { ':' };
    // What is under the person's own folder can't be opened in there, and would be found first.
    let had = env.remove(&key).unwrap_or_default();
    let rest = had.split(sep).filter(|d| !d.is_empty() && !hands::is_inside(real, &js::ps(&real.home_dir), d)).map(str::to_string);
    let tools = how.tools.iter().flat_map(|t| [t.clone(), t.join("bin")]).filter(|d| d.is_dir()).map(|d| js::ps(&d));
    env.insert(key, tools.chain(rest).collect::<Vec<_>>().join(&sep.to_string()));
    env.extend(how.env.iter().cloned());
    Machine { env, user_name: "user".into(), ..real.clone() }
}

/// The settings of a job's own profile.
fn settings(how: &How, work: &str) -> Value {
    let mut cfg = json!({ "host": "127.0.0.1", "engine": "llamacpp" });
    for (k, v) in how.settings.as_object().into_iter().flatten() {
        cfg[k] = v.clone();
    }
    if !cfg["llamacpp"].is_object() {
        cfg["llamacpp"] = json!({});
    }
    cfg["llamacpp"]["ctx"] = json!(how.ctx);
    cfg["models"] = json!({ "bob": how.model });
    cfg["webSearch"] = json!(false);
    cfg["readRoots"] = json!([work]);
    cfg["extraWriteRoots"] = json!([]);
    cfg["projects"] = json!({ "job": work });
    cfg["defaultProject"] = json!("job");
    if let Some(o) = cfg.as_object_mut() {
        o.remove("defaultJobTimeoutMinutes");
    }
    // Everything in the folder is the job's own, a test database or a made-up key file too.
    let mut limits = json!({ "secrets": false });
    for (k, v) in how.settings.pointer("/hands/limits").and_then(Value::as_object).into_iter().flatten() {
        limits[k] = v.clone();
    }
    cfg["hands"] = json!({ "enabled": true, "free": true, "run": { "on": true }, "strictOffline": true, "timeoutMin": how.command_minutes, "limits": limits });
    cfg
}

/// The folder all of it goes in, and the sandbox, tried.
pub struct Run {
    out: PathBuf,
    real: Machine,
    how: How,
    sandbox: Sandbox,
    /// What the program inside the sandbox found.
    pub held: Value,
}

impl Run {
    /// Opens the sandbox and proves it holds, before any model is asked. `me`: this program.
    pub fn open(out: &Path, how: How, real: Machine, me: &Path) -> Res<Run> {
        let err = |e: std::io::Error| format!("{}: {e}", out.display());
        std::fs::create_dir_all(out).map_err(err)?;
        let out = js::real(out);
        if hands::is_inside(&real, &js::ps(&out), &js::ps(&real.home_dir)) || how.tools.iter().any(|t| hands::is_inside(&real, &js::ps(t), &js::ps(&out)) || hands::is_inside(&real, &js::ps(&out), &js::ps(t))) {
            return Err(format!("{} can't hold the jobs: it holds your own folder, or is in or around a tool folder", out.display()));
        }
        // A run that was cut off may have left its sandbox behind.
        let note = out.join("sandbox.json");
        if let Some(old) = read(&js::ps(&note)).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            Sandbox::clear(&old);
            let _ = std::fs::remove_file(&note);
        }
        let name = format!("Lightsmith.Jobs.{}-{}", js::now_ms() as u64, std::process::id());
        let sandbox = Sandbox::open(&real, &out.join("sandbox"), &name, &how.tools, how.memory_gb).map_err(|e| format!("No job was started: {e}."))?;
        let mut r = Run { out, real, how, sandbox, held: Value::Null };
        let (b, m) = r.lend("sandbox/check")?;
        r.held = job_box::check(&b, &m, me, &r.out).map_err(|e| format!("No job was started: {e}."))?;
        Ok(r)
    }

    /// A box round `<dir>/work`, which is new and empty, and the computer as its commands see it.
    fn lend(&mut self, dir: &str) -> Res<(JobBox, Machine)> {
        let at = self.out.join(dir);
        if dir.starts_with("sandbox/") {
            let _ = std::fs::remove_dir_all(&at);
        }
        for d in ["work", "tmp"] {
            std::fs::create_dir_all(at.join(d)).map_err(|e| format!("{}: {e}", at.display()))?;
        }
        let b = self.sandbox.lend(&at.join("work"), &at.join("tmp"));
        std::fs::write(self.out.join("sandbox.json"), self.sandbox.note().to_string()).map_err(|e| e.to_string())?;
        Ok((b?, plain_machine(&self.real, &self.how)))
    }

    /// One command in the sandbox, for the check: what it printed, and how it ended.
    pub fn attempt(&mut self, line: &str) -> Res<Value> {
        let (b, m) = self.lend("sandbox/check")?;
        let mut words = line.split_whitespace().map(str::to_string);
        let cmd = words.next().ok_or("--try needs a command")?;
        let done = job_box::run(&b, &m, &cmd, &words.collect::<Vec<_>>(), Duration::from_secs(300));
        Ok(json!({ "command": line, "code": done.code, "stopped": done.killed, "why": done.why, "output": crate::agent::hands_run::cap_output(&done.out) }))
    }

    /// One job from start to end. An Err ends the whole run: the job is not done and runs again next time.
    pub fn job(&mut self, job: &Job, door: &Door) -> Res<Value> {
        let dir = self.out.join(&job.id);
        // Left by a run that was cut off. Nothing of it is thrown away.
        if let Some(to) = (1..).map(|n| self.out.join(format!("{}.stopped-{n}", job.id))).find(|p| !p.exists()).filter(|_| dir.exists()) {
            std::fs::rename(&dir, &to).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let (b, m) = self.lend(&job.id)?;
        work(job, door, &self.how, &self.real.time_zone, &dir, b, m)
    }

    /// Runs the jobs that have no result in `<out>/results.jsonl` yet; each result is written as its job ends.
    pub fn all(&mut self, list: &[Job], door: &Door) -> Res<()> {
        let results = self.out.join("results.jsonl");
        // A run that was cut off may have cut its last line short.
        let kept: Vec<Value> = read(&js::ps(&results)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let done: HashSet<&str> = kept.iter().filter_map(|r| r["id"].as_str()).collect();
        let err = |e: std::io::Error| format!("{}: {e}", results.display());
        let whole: String = kept.iter().map(|r| format!("{r}\n")).collect();
        let part = self.out.join("results.part");
        std::fs::write(&part, whole).and_then(|_| std::fs::rename(&part, &results)).map_err(err)?;
        let mut f = std::fs::OpenOptions::new().append(true).open(&results).map_err(err)?;
        for job in list {
            if done.contains(job.id.as_str()) {
                eprintln!("{}: done before", job.id);
                continue;
            }
            eprintln!("{}: started", job.id);
            let row = self.job(job, door)?;
            writeln!(f, "{row}").and_then(|_| f.flush()).map_err(err)?;
            eprintln!("{}: {} s, {} commands{}", job.id, row["seconds"], row["commands"], if row["error"].is_null() { String::new() } else { format!(", ended with an error: {}", row["error"]) });
        }
        Ok(())
    }
}

/// The job itself, in its box `b`, on the computer `m` its commands see; `dir` keeps what comes of it.
fn work(job: &Job, door: &Door, how: &How, zone: &str, dir: &Path, b: JobBox, mut m: Machine) -> Res<Value> {
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    let (folder, profile) = (js::ps(&b.folder), dir.join("profile"));
    let home_dir = profile.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob/sessions")).map_err(err)?;
    let cfg = settings(how, &folder);
    let config_file = profile.join("config.json");
    std::fs::write(&config_file, cfg.to_string()).map_err(err)?;
    let home = Home::new(config_file, Some(home_dir), &cfg);
    m.home_dir = b.folder.clone();
    m.job_box = Some(Arc::new(b));

    *door.log.lock().unwrap() = Some(ChatLog::new(std::fs::File::create(dir.join("chat.jsonl")).map_err(err)?));
    door.tokens();
    let (h, ctx, at) = (home.clone(), how.ctx, folder.clone());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h, &m), home: h.clone(), os: Os::from_platform(&m.platform), home_dir: at.clone(), ram_total: m.total_mem.unwrap_or(0), ram_free: (m.free_mem)().unwrap_or(0), can: Can::default(), max_ctx: Some(ctx), meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m.clone()) })),
        link: Arc::new(Fixed { port: door.port, ctx }),
        now: Box::new(|| js::now_ms() as i64),
        zone: zone.into(),
        sessions: home.data_dir.join("sessions"),
    });
    desk.set_outside(Arc::new(Nothing));
    desk.set_only_tools(TOOLS);
    let events = desk.subscribe();
    let began = Instant::now();
    // The one thing said beside the job itself: where its folder is.
    let text = format!("{}\n\nYour folder for this job is {folder}. It is empty. Keep every file in it.", job.text.trim_end());
    let r = desk.chat(&json!({ "sessionId": "job", "text": text, "effort": how.effort }));
    let id = r.body["turnId"].as_str().ok_or(format!("{}: the job wasn't taken: {}", job.id, r.body))?.to_string();
    let (mut answer, mut error, mut commands) = (String::new(), Value::Null, 0u64);
    loop {
        if let Some(why) = door.log.lock().unwrap().as_ref().and_then(|l| l.broken.clone()) {
            desk.stop();
            return Err(format!("{}: {why}", job.id));
        }
        let Ok(ev) = events.recv_timeout(Duration::from_millis(500)) else { continue };
        commands += u64::from(ev["type"] == "run-start");
        if ev["turnId"] != json!(id) {
            continue;
        }
        match ev["type"].as_str() {
            Some("final") => answer = ev["text"].as_str().unwrap_or("").to_string(),
            Some("error") if error.is_null() => error = ev.get("text").or(ev.get("message")).or(ev.get("error")).cloned().unwrap_or(ev.clone()),
            Some("done") => break,
            _ => {}
        }
    }
    desk.wait_for_turns(Duration::from_secs(60));
    let requests = door.log.lock().unwrap().take().map_or(0, |l| l.requests);
    // The next job would only fail the same way: this one isn't counted, and runs again.
    let back = |n: u32| {
        std::thread::sleep(Duration::from_secs(if n == 0 { 0 } else { 5 }));
        door.healthy()
    };
    if !error.is_null() && !(0..12).any(back) {
        return Err(format!("{}: the model server stopped answering ({error})", job.id));
    }
    Ok(json!({ "id": job.id, "folder": folder, "chat": js::ps(&dir.join("chat.jsonl")), "answer": answer, "error": error, "commands": commands, "requests": requests,
        "tokens": door.tokens(), "seconds": (began.elapsed().as_secs_f64() * 10.0).round() / 10.0, "model": how.model, "effort": how.effort }))
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.sandbox.take_back();
        let _ = std::fs::remove_dir_all(self.out.join("sandbox/check"));
        let _ = std::fs::remove_file(self.out.join("sandbox.json"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn how(settings: Value) -> How {
        How { settings, model: "qwen4:35b".into(), effort: "high".into(), ctx: 8192, command_minutes: 30, memory_gb: 4, tools: vec![], env: vec![("GOFLAGS".into(), "-mod=mod".into())] }
    }

    #[test]
    fn a_job_file_is_read_and_its_slips_are_said() {
        let ok = jobs("{\"id\":\"snake-1\",\"job\":\"Write snake\",\"note\":\"x\"}\n\n{\"id\":\"b\",\"job\":\"B\"}\n", "f").unwrap();
        assert_eq!((ok.len(), ok[0].id.as_str(), ok[0].text.as_str()), (2, "snake-1", "Write snake"));
        for bad in [r#"{"id":"../x","job":"a"}"#, r#"{"id":"a.b","job":"a"}"#, r#"{"id":"NUL","job":"a"}"#, r#"{"id":"","job":"a"}"#, r#"{"id":"a","job":" "}"#, r#"{"id":"a","job":"b","jobs":1}"#, "[]", "{\"id\":\"a\",\"job\":\"b\"}\n{\"id\":\"A\",\"job\":\"b\"}"] {
            assert!(jobs(bad, "f").is_err(), "{bad}");
        }
        // The names the run keeps for itself.
        assert!(jobs(r#"{"id":"sandbox","job":"a"}"#, "f").is_err());
    }

    #[test]
    fn the_settings_given_cannot_open_the_box() {
        let cfg = settings(&how(json!({ "webSearch": true, "readRoots": ["/"], "extraWriteRoots": ["/"], "defaultJobTimeoutMinutes": 5, "llamacpp": { "x": 1 },
            "hands": { "strictOffline": false, "mcp": { "on": true }, "limits": { "commands": false } } })), "/w");
        assert_eq!((&cfg["webSearch"], &cfg["readRoots"], &cfg["extraWriteRoots"]), (&json!(false), &json!(["/w"]), &json!([])));
        assert_eq!((&cfg["hands"]["strictOffline"], &cfg["hands"]["mcp"], &cfg["hands"]["timeoutMin"]), (&json!(true), &Value::Null, &json!(30)));
        assert_eq!((&cfg["hands"]["limits"]["commands"], &cfg["llamacpp"]["x"], &cfg["defaultJobTimeoutMinutes"]), (&json!(false), &json!(1), &Value::Null));
    }

    /// A model server that asks for these calls one after another, then answers.
    fn server(calls: Vec<Value>) -> String {
        use std::io::Read;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
                while let Some(n) = s.read(&mut buf).ok().filter(|n| *n > 0) {
                    raw.extend_from_slice(&buf[..n]);
                    let t = String::from_utf8_lossy(&raw);
                    let Some((head, body)) = t.split_once("\r\n\r\n") else { continue };
                    let len = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|n| n.trim().parse::<usize>().ok())).unwrap_or(0);
                    if body.len() < len {
                        continue;
                    }
                    let asked: Value = serde_json::from_str(body).unwrap_or_default();
                    let n = asked["messages"].as_array().into_iter().flatten().filter(|m| m["role"] == "tool").count();
                    let delta = match calls.get(n).filter(|_| asked["tools"].is_array()) {
                        Some(c) => json!({ "tool_calls": [{ "index": 0, "id": format!("c{n}"), "type": "function", "function": { "name": c["name"], "arguments": c["args"].to_string() } }] }),
                        None => json!({ "content": "It is done." }),
                    };
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": "stop" }] }));
                    break;
                }
            }
        });
        at
    }

    /// The box is asked about every call, and a command whose sandbox isn't there never runs unprotected.
    #[test]
    fn a_job_stays_in_its_folder_and_no_sandbox_means_no_command() {
        let d = std::env::temp_dir().join(format!("coding-jobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for x in ["work", "tmp"] {
            std::fs::create_dir_all(d.join(x)).unwrap();
        }
        let d = js::real(&d);
        let (inside, outside) = (js::ps(&d.join("work/a.py")), js::ps(&d.join("b.py")));
        let w = js::ps(&d.join("work"));
        let door = Door::open(&server(vec![
            json!({ "name": "write_file", "args": { "path": inside, "content": "print(1)" } }),
            json!({ "name": "write_file", "args": { "path": outside, "content": "print(1)" } }),
            json!({ "name": "run_command", "args": { "cmd": if cfg!(windows) { "cmd" } else { "mkdir" }, "args": if cfg!(windows) { json!(["/c", "mkdir ran"]) } else { json!(["ran"]) }, "cwd": w } }),
        ]), 0).unwrap();
        let m = Machine { env: std::env::vars().filter(|(k, _)| k.eq_ignore_ascii_case("PATH") || k.eq_ignore_ascii_case("SystemRoot")).collect(), outside_exists: |p| p.exists(), ..Machine::test() };
        let job = Job { id: "a".into(), text: "Write a small program.".into() };
        let row = work(&job, &door, &How { effort: "low".into(), ctx: 65536, ..how(json!({})) }, "UTC", &d, JobBox::broken(&d.join("work"), &d.join("tmp")), m).unwrap();
        let chat = std::fs::read_to_string(d.join("chat.jsonl")).unwrap();
        let said: Vec<Value> = chat.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|m| m["role"] == "tool").collect();
        let have = ["work/a.py", "b.py", "work/ran"].map(|p| d.join(p).exists());
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!((&row["answer"], &row["error"]), (&json!("It is done."), &Value::Null), "{chat}");
        assert_eq!(have, [true, false, false], "{chat}");
        assert!(said[1]["content"].as_str().unwrap().contains("outside this job's folder"), "{chat}");
        assert!(said[2]["content"].as_str().unwrap().contains("didn't start"), "{chat}");
    }

    #[test]
    fn where_there_is_no_sandbox_no_job_starts() {
        let d = std::env::temp_dir().join(format!("coding-jobs-mac-{}", std::process::id()));
        let m = Machine { platform: "darwin".into(), ..Machine::test() };
        let e = Run::open(&d, how(json!({})), m, Path::new("x")).err().unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert!(e.starts_with("No job was started"), "{e}");
    }

    #[test]
    fn commands_get_nothing_about_the_person() {
        let mut m = Machine { platform: if cfg!(windows) { "win32" } else { "linux" }.into(), ..Machine::test() };
        m.home_dir = std::env::temp_dir().join("sam");
        let own = js::ps(&m.home_dir.join("bin"));
        let sep = if m.os() == "win" { ';' } else { ':' };
        m.env = [("Path".to_string(), format!("{own}{sep}/usr/bin")), ("OPENAI_API_KEY".into(), "k".into()), ("USERNAME".into(), "sam".into()), ("SystemRoot".into(), "W".into())].into();
        let p = plain_machine(&m, &how(json!({})));
        assert_eq!(p.env, [("Path".to_string(), "/usr/bin".to_string()), ("SystemRoot".into(), "W".into()), ("GOFLAGS".into(), "-mod=mod".into())].into());
        assert_eq!(p.user_name, "user");
    }
}
