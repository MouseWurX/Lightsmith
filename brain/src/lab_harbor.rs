// Agent benchmarks in containers (Lab, Benchmarks): SWE-bench Verified and Terminal-Bench 2.0, read as Harbor task
// folders (the format both now ship in: https://harborframework.com). Lightsmith's own agent works on each task inside
// its Docker container with one tool, run_command (and lookup on a knowledge system test pass), then the task's own
// verifier runs and writes its reward. Scores are the share of tasks whose reward is 1.
//
// A task folder:
//
//   task.toml        [environment] docker_image or build_timeout_sec; [agent] timeout_sec; [verifier] timeout_sec
//   instruction.md   what to do (the agent's first message)
//   environment/     a Dockerfile (built here) when there is no docker_image
//   tests/test.sh    the verifier: copied to /tests, run with bash, writes /logs/verifier/reward.txt
//
// Every container this starts is removed when its task ends, however it ends (Lightsmith's hygiene rule). Tasks whose
// environment is a docker-compose file (several containers) are skipped and counted, not run.
//
// Docker is reached through the `Docker` trait, so tests pass a fake and never touch the real computer.

use crate::lab_packs::{chat, Said};
use crate::lab_quiz::Asker;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Most steps (model turns) one task may take.
pub const MAX_STEPS: usize = 40;
/// Longest command output handed back to the model (characters, the end kept).
const MAX_OUT: usize = 6000;

/// What a docker command gave: its exit code (None when it ran out of time or couldn't start) and its output.
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
}

pub trait Docker {
    /// `docker <args>` with a time limit, standard output and error together.
    fn run(&self, args: &[String], timeout: Duration) -> Ran;
}

/// The real docker program.
pub struct RealDocker;

impl Docker for RealDocker {
    fn run(&self, args: &[String], timeout: Duration) -> Ran {
        let mut c = std::process::Command::new("docker");
        c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let Ok(mut kid) = c.spawn() else { return Ran { code: None, out: "docker is not installed or not running".into() } };
        let (mut so, mut se) = (kid.stdout.take(), kid.stderr.take());
        let t_out = std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(o) = so.as_mut() {
                let _ = std::io::Read::read_to_end(o, &mut s);
            }
            s
        });
        let t_err = std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(o) = se.as_mut() {
                let _ = std::io::Read::read_to_end(o, &mut s);
            }
            s
        });
        let start = std::time::Instant::now();
        let code = loop {
            match kid.try_wait() {
                Ok(Some(st)) => break st.code(),
                Ok(None) if start.elapsed() > timeout => {
                    let _ = kid.kill();
                    let _ = kid.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break None,
            }
        };
        let mut out = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned();
        out.push_str(&String::from_utf8_lossy(&t_err.join().unwrap_or_default()));
        Ran { code, out }
    }
}

/// The few task.toml values used: a section's key as text or number.
pub fn toml_value(toml: &str, section: &str, key: &str) -> Option<String> {
    let mut cur = String::new();
    for l in toml.lines() {
        let l = l.trim();
        if l.starts_with('[') && l.ends_with(']') {
            cur = l.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        if cur != section {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        if k.trim() == key {
            let v = v.split(" #").next().unwrap_or("").trim();
            return Some(v.trim_matches('"').trim_matches('\'').to_string());
        }
    }
    None
}

fn secs(toml: &str, section: &str, key: &str, default: f64) -> Duration {
    Duration::from_secs_f64(toml_value(toml, section, key).and_then(|v| v.parse::<f64>().ok()).filter(|s| *s > 0.0).unwrap_or(default).min(6.0 * 3600.0))
}

/// The task folders under `root` (each holding task.toml and instruction.md), sorted by name.
pub fn task_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        if d.join("task.toml").is_file() && d.join("instruction.md").is_file() {
            out.push(d);
            continue;
        }
        if depth >= 3 {
            continue;
        }
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                if e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.') {
                    stack.push((e.path(), depth + 1));
                }
            }
        }
    }
    out.sort();
    out
}

fn tail(s: &str, n: usize) -> String {
    let c = s.chars().count();
    if c <= n { s.to_string() } else { format!("[... {} characters cut ...]\n{}", c - n, s.chars().skip(c - n).collect::<String>()) }
}

fn tools(lookup: bool) -> Value {
    let mut t = vec![json!({ "type": "function", "function": { "name": "run_command", "description": "Run a bash command in the task's Linux container and see its output. The working folder is the container's default. Use it to read files, edit them (for example with sed, python or a here-document), run programs and tests.", "parameters": { "type": "object", "properties": { "command": { "type": "string", "description": "The bash command" } }, "required": ["command"] } } })];
    t.push(json!({ "type": "function", "function": { "name": "finish", "description": "Say the task is done. Call it only when you have finished.", "parameters": { "type": "object", "properties": {} } } }));
    if lookup {
        t.push(json!({ "type": "function", "function": { "name": "lookup", "description": "Look up reference knowledge (manuals, documentation, textbooks) before acting. Use a few key words.", "parameters": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] } } }));
    }
    Value::Array(t)
}

/// How one task went.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub task: String,
    /// None when it could not be run (skipped or the environment failed).
    pub reward: Option<f64>,
    pub steps: usize,
    pub note: String,
    pub lookups: Vec<String>,
}

/// The model's turn: `ask` is the chat call (Asker in the app, a fake in tests).
pub type Ask<'a> = dyn FnMut(&[Value], &Value) -> Result<Said, String> + 'a;

/// Runs one Harbor task: environment, agent loop, verifier, clean-up. `name` is the container name to use.
pub fn run_task(d: &dyn Docker, dir: &Path, name: &str, ask: &mut Ask, lookup: Option<&dyn Fn(&str) -> String>, stop: &dyn Fn() -> bool) -> Outcome {
    let task = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut o = Outcome { task: task.clone(), reward: None, steps: 0, note: String::new(), lookups: Vec::new() };
    let toml = std::fs::read_to_string(dir.join("task.toml")).unwrap_or_default();
    let instruction = std::fs::read_to_string(dir.join("instruction.md")).unwrap_or_default();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    let env = dir.join("environment");
    if env.join("docker-compose.yaml").is_file() || env.join("docker-compose.yml").is_file() {
        o.note = "skipped: needs several containers (docker-compose)".into();
        return o;
    }
    let image = match toml_value(&toml, "environment", "docker_image").filter(|x| !x.is_empty()) {
        Some(img) => {
            let r = d.run(&s(&["pull", "-q", &img]), secs(&toml, "environment", "build_timeout_sec", 1800.0));
            if r.code != Some(0) {
                o.note = format!("the image could not be pulled: {}", tail(&r.out, 300));
                return o;
            }
            img
        }
        None if env.join("Dockerfile").is_file() => {
            let tag = format!("lightsmith-task-{}", task.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '-' }).collect::<String>());
            let r = d.run(&[s(&["build", "-q", "-t", &tag]), vec![env.to_string_lossy().into_owned()]].concat(), secs(&toml, "environment", "build_timeout_sec", 1800.0));
            if r.code != Some(0) {
                o.note = format!("the environment did not build: {}", tail(&r.out, 300));
                return o;
            }
            tag
        }
        None => {
            o.note = "skipped: no docker_image and no environment/Dockerfile".into();
            return o;
        }
    };
    let _ = d.run(&s(&["rm", "-f", name]), Duration::from_secs(60));
    let r = d.run(&s(&["run", "-d", "--name", name, "--entrypoint", "sleep", &image, "infinity"]), Duration::from_secs(300));
    if r.code != Some(0) {
        o.note = format!("the container did not start: {}", tail(&r.out, 300));
        return o;
    }
    // From here on the container is removed however this ends.
    struct Gone<'a>(&'a dyn Docker, String);
    impl Drop for Gone<'_> {
        fn drop(&mut self) {
            let _ = self.0.run(&["rm".to_string(), "-f".to_string(), self.1.clone()], Duration::from_secs(120));
        }
    }
    let _gone = Gone(d, name.to_string());
    let agent_time = secs(&toml, "agent", "timeout_sec", 1800.0);
    let started = std::time::Instant::now();
    let mut m = vec![
        json!({ "role": "system", "content": "You are working in a Linux container through the run_command tool. Do the task completely, check your work, then call finish." }),
        json!({ "role": "user", "content": instruction }),
    ];
    let t = tools(lookup.is_some());
    while o.steps < MAX_STEPS && started.elapsed() < agent_time && !stop() {
        o.steps += 1;
        let said = match ask(&m, &t) {
            Ok(x) => x,
            Err(e) => {
                o.note = format!("the model stopped: {e}");
                break;
            }
        };
        m.push(said.msg.clone());
        if said.calls.is_empty() || said.calls.iter().any(|c| c.name == "finish") {
            break;
        }
        for c in &said.calls {
            let arg = |k: &str| c.args.as_ref().and_then(|a| a.get(k)).and_then(Value::as_str).unwrap_or("").to_string();
            let content = match c.name.as_str() {
                "run_command" => {
                    let left = agent_time.saturating_sub(started.elapsed()).max(Duration::from_secs(5)).min(Duration::from_secs(600));
                    let r = d.run(&s(&["exec", name, "bash", "-lc", &arg("command")]), left);
                    match r.code {
                        Some(code) => format!("exit code {code}\n{}", tail(&r.out, MAX_OUT)),
                        None => format!("the command ran out of time\n{}", tail(&r.out, MAX_OUT)),
                    }
                }
                "lookup" if lookup.is_some() => {
                    o.lookups.push(arg("query"));
                    lookup.map(|l| l(&arg("query"))).unwrap_or_default()
                }
                other => format!("There is no tool called {other}."),
            };
            m.push(json!({ "role": "tool", "tool_call_id": c.id, "content": content }));
        }
    }
    if stop() {
        o.note = "stopped".into();
        return o;
    }
    // The verifier: the task's tests, run in the same container.
    let tests = dir.join("tests");
    let _ = d.run(&s(&["exec", name, "mkdir", "-p", "/tests", "/logs/verifier"]), Duration::from_secs(60));
    let r = d.run(&[s(&["cp"]), vec![format!("{}/.", tests.to_string_lossy()), format!("{name}:/tests")]].concat(), Duration::from_secs(300));
    if r.code != Some(0) {
        o.note = format!("the tests could not be copied in: {}", tail(&r.out, 300));
        return o;
    }
    let v = d.run(&s(&["exec", name, "bash", "/tests/test.sh"]), secs(&toml, "verifier", "timeout_sec", 1800.0));
    let reward = d.run(&s(&["exec", name, "cat", "/logs/verifier/reward.txt"]), Duration::from_secs(60));
    o.reward = Some(reward.out.trim().parse::<f64>().unwrap_or(0.0));
    if v.code.is_none() {
        o.note = "the tests ran out of time".into();
    }
    o
}

/// Runs the tasks a Harbor pack lists, as Benchmarks runs a pack: right is the tasks with reward 1. Each task is
/// logged with its steps, lookups and note.
pub fn run_harbor_pack(a: &Asker, pack: &Value, lookup: Option<&dyn Fn(&str) -> String>, on_step: &mut dyn FnMut(usize, usize), log: &mut dyn FnMut(Value)) -> Result<Value, String> {
    let root = PathBuf::from(pack["harbor"].as_str().unwrap_or(""));
    let tasks: Vec<String> = pack["items"].as_array().into_iter().flatten().filter_map(|i| i["task"].as_str().map(str::to_string)).collect();
    let docker = RealDocker;
    let (mut right, mut skipped) = (0usize, 0usize);
    let mut misses = Vec::new();
    for (i, t) in tasks.iter().enumerate() {
        if a.stop.aborted() {
            return Err(crate::lab_cut::STOPPED.into());
        }
        let dir = task_dirs(&root).into_iter().find(|d| d.file_name().is_some_and(|n| n.to_string_lossy() == *t)).unwrap_or_else(|| root.join(t));
        let mut ask = |m: &[Value], tools: &Value| chat(a, m, Some(tools), 4096, false);
        let o = run_task(&docker, &dir, &format!("lightsmith-bench-{}-{i}", std::process::id()), &mut ask, lookup, &|| a.stop.aborted());
        let ok = o.reward.is_some_and(|r| r >= 1.0);
        if o.reward.is_none() {
            skipped += 1;
        }
        if ok {
            right += 1;
        } else {
            misses.push(json!(t));
        }
        log(json!({ "q": t, "answer": o.note, "ok": ok, "steps": o.steps, "reward": o.reward, "lookups": o.lookups }));
        on_step(i + 1, tasks.len());
    }
    let of = tasks.len();
    Ok(json!({ "right": right, "of": of, "score": if of == 0 { 0.0 } else { (1000.0 * right as f64 / of as f64).round() / 10.0 }, "misses": misses, "skipped": skipped, "tps": 0, "prefillTps": 0 }))
}

/// A Harbor pack from a folder of task folders: { title, what, harbor, items: [{ task }] }, every `every`-th task
/// (1 for all) up to `limit` (0 for no limit).
pub fn pack_of(root: &Path, title: &str, limit: usize, every: usize) -> Result<Value, String> {
    let all = task_dirs(root);
    if all.is_empty() {
        return Err("No task folders (task.toml and instruction.md) were found there.".into());
    }
    let mut items: Vec<Value> = all.iter().step_by(every.max(1)).map(|d| json!({ "task": d.file_name().unwrap_or_default().to_string_lossy(), "q": d.file_name().unwrap_or_default().to_string_lossy(), "check": "harbor" })).collect();
    if limit > 0 {
        items.truncate(limit);
    }
    Ok(json!({ "title": title, "what": format!("{} of {} tasks from {}. Each runs in its own Docker container.", items.len(), all.len(), root.display()), "version": 1, "harbor": root.to_string_lossy(), "items": items }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab_packs::Called;
    use std::cell::RefCell;

    struct Fake {
        calls: RefCell<Vec<String>>,
        reward: String,
    }
    impl Docker for Fake {
        fn run(&self, args: &[String], _t: Duration) -> Ran {
            let line = args.join(" ");
            self.calls.borrow_mut().push(line.clone());
            if line.contains("cat /logs/verifier/reward.txt") {
                return Ran { code: Some(0), out: self.reward.clone() };
            }
            if line.contains("bash -lc ls") {
                return Ran { code: Some(0), out: "README.md\nsrc\n".into() };
            }
            Ran { code: Some(0), out: String::new() }
        }
    }

    fn said(calls: Vec<(&str, Value)>) -> Said {
        let c: Vec<Called> = calls.iter().enumerate().map(|(i, (n, a))| Called { id: format!("c{i}"), name: n.to_string(), args: Some(a.clone()) }).collect();
        let msg = json!({ "role": "assistant", "content": "", "tool_calls": c.iter().map(|x| json!({ "id": x.id, "type": "function", "function": { "name": x.name, "arguments": x.args.as_ref().unwrap().to_string() } })).collect::<Vec<_>>() });
        Said { text: String::new(), calls: c, msg, tps: 0.0, prefill: 0.0, odds: None }
    }

    fn task(root: &Path, name: &str, toml: &str, dockerfile: bool) -> PathBuf {
        let d = root.join(name);
        std::fs::create_dir_all(d.join("tests")).unwrap();
        std::fs::create_dir_all(d.join("environment")).unwrap();
        std::fs::write(d.join("task.toml"), toml).unwrap();
        std::fs::write(d.join("instruction.md"), "Fix the bug.").unwrap();
        std::fs::write(d.join("tests").join("test.sh"), "echo 1 > /logs/verifier/reward.txt").unwrap();
        if dockerfile {
            std::fs::write(d.join("environment").join("Dockerfile"), "FROM ubuntu").unwrap();
        }
        d
    }

    #[test]
    fn task_toml_values() {
        let t = "[metadata]\nname = \"x\"\n[environment]\ndocker_image = \"swebench/sweb.eval.x86_64.django_1776_django-11099:latest\"\nbuild_timeout_sec = 600.0\n[agent]\ntimeout_sec = 120 # two minutes\n";
        assert_eq!(toml_value(t, "environment", "docker_image").as_deref(), Some("swebench/sweb.eval.x86_64.django_1776_django-11099:latest"));
        assert_eq!(toml_value(t, "agent", "timeout_sec").as_deref(), Some("120"));
        assert_eq!(secs(t, "agent", "timeout_sec", 5.0), Duration::from_secs(120));
        assert_eq!(secs(t, "verifier", "timeout_sec", 5.0), Duration::from_secs(5));
        assert!(toml_value(t, "metadata", "docker_image").is_none());
    }

    #[test]
    fn a_task_runs_its_agent_then_its_verifier_and_the_container_always_goes() {
        let root = std::env::temp_dir().join(format!("lightsmith-harbor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = task(&root, "fix-bug", "[environment]\ndocker_image = \"img:1\"\n", false);
        let f = Fake { calls: RefCell::new(vec![]), reward: "1\n".into() };
        let mut turns = vec![said(vec![("finish", json!({}))]), said(vec![("lookup", json!({ "query": "sed in place" })), ("run_command", json!({ "command": "ls" }))])];
        let mut seen_tools = Value::Null;
        let mut ask = |m: &[Value], t: &Value| {
            seen_tools = t.clone();
            assert_eq!(m[1]["content"], "Fix the bug.");
            Ok(turns.pop().unwrap())
        };
        let look = |q: &str| format!("found {q}");
        let o = run_task(&f, &d, "ctr", &mut ask, Some(&look), &|| false);
        assert_eq!(o.reward, Some(1.0));
        assert_eq!(o.steps, 2);
        assert_eq!(o.lookups, vec!["sed in place".to_string()]);
        assert_eq!(seen_tools.as_array().unwrap().len(), 3, "run_command, finish and lookup");
        let calls = f.calls.borrow();
        assert_eq!(calls[0], "pull -q img:1");
        assert!(calls.iter().any(|c| c == "run -d --name ctr --entrypoint sleep img:1 infinity"));
        assert!(calls.iter().any(|c| c == "exec ctr bash -lc ls"));
        assert!(calls.iter().any(|c| c == "exec ctr bash /tests/test.sh"));
        assert_eq!(calls.last().unwrap(), "rm -f ctr", "the container is removed at the end");
        drop(calls);
        // A Dockerfile task is built; a reward of 0 is a miss; a compose task is skipped without docker.
        let d2 = task(&root, "build-me", "", true);
        let f2 = Fake { calls: RefCell::new(vec![]), reward: "0".into() };
        let mut ask2 = |_: &[Value], _: &Value| Ok(said(vec![]));
        let o2 = run_task(&f2, &d2, "c2", &mut ask2, None, &|| false);
        assert_eq!(o2.reward, Some(0.0));
        assert!(f2.calls.borrow()[0].starts_with("build -q -t lightsmith-task-build-me "));
        let d3 = task(&root, "compose", "", false);
        std::fs::write(d3.join("environment").join("docker-compose.yaml"), "services: {}").unwrap();
        let f3 = Fake { calls: RefCell::new(vec![]), reward: "1".into() };
        let o3 = run_task(&f3, &d3, "c3", &mut ask2, None, &|| false);
        assert!(o3.reward.is_none() && o3.note.starts_with("skipped"));
        assert!(f3.calls.borrow().is_empty());
        // A pack of the folder: every task, or a sample.
        let p = pack_of(&root, "Tasks", 0, 1).unwrap();
        assert_eq!(p["items"].as_array().unwrap().len(), 3);
        assert_eq!(pack_of(&root, "Tasks", 1, 2).unwrap()["items"].as_array().unwrap().len(), 1);
        assert!(pack_of(&root.join("fix-bug").join("tests"), "x", 0, 1).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
