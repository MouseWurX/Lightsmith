// Coding agents (Settings, Other apps): Lightsmith runs the coding agents you already have (Claude Code, Codex, Gemini
// CLI, Qwen Code, OpenCode, or another program you name) side by side, each in its own project folder, and shows
// which is working, which needs you and which is done (coding-agents.js, an idea from herdr, Apache 2.0, with none of
// its code). The routes: GET and POST /api/coding-agents, POST /api/coding-agents/<id>/(ask|stop|pass|change|remove),
// POST /api/coding-agents/ask (one agent asks another, with its run's token) and POST /api/coding-agents/hook (Claude
// Code's own hooks say what the sessions you run yourself are doing).
//
// As Bob runs them: each agent runs in its "ask once and answer" mode with the task on its standard input (or in a
// task file outside the project folder), never on the command line. No "skip the checks" flag is ever added; an agent
// changes files only with its own "May change files" switch, through that program's own edit mode. Every run gets the
// no-data-out switches (no_data_out.rs), Codex's three off settings, and Gemini's and Qwen's system settings file.
//
// The list, its runs and the outside sessions live in memory for as long as the brain runs (one per home), and the list
// is saved in coding-agents.json as Node saves it. GET /api/coding-agents (rooms.rs) shows this list once it is made.

use crate::js;
use crate::rooms::{clean_account, clean_agent, clean_name, clean_store, find_on_path, kind_of, plain, tail, HOOK_EVENTS, HOOK_MARK, LOG_LINES, MAX_AGENTS, SAID_MAX};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

pub const MAX_HOPS: u32 = 4;
pub const WAIT_MAX: Duration = Duration::from_secs(30 * 60);
pub const NO_INTERNET: &str = "Not started: No internet is on. Coding agents are separate programs that need the internet, and Lightsmith can't keep them to your allowed list. Switch No internet off in Settings, Online services to use them.";
const CODEX_QUIET_ARGS: [&str; 6] = ["-c", "analytics.enabled=false", "-c", "check_for_update_on_startup=false", "-c", "feedback.enabled=false"];
/// The script one agent runs to ask another (agent-ask.mjs). Bob's, written next to the settings for each run.
const ASK_SCRIPT: &str = include_str!("agent-ask.mjs");

fn state_words(s: &str) -> &str {
    match s {
        "idle" => "ready",
        "needs-you" => "needs you",
        s => s,
    }
}

/// How each maker's program is asked (KINDS: input, how its output reads, the setting that moves its sign-in).
struct Kind {
    id: &'static str,
    name: &'static str,
    cmd: &'static str,
    stdin: bool,
    read: &'static str,
    resume: bool,
    home: &'static str,
    xdg: bool,
    sign_in: &'static [&'static str],
}

const KINDS: [Kind; 6] = [
    Kind { id: "claude", name: "Claude Code", cmd: "claude", stdin: true, read: "claude-json", resume: true, home: "CLAUDE_CONFIG_DIR", xdg: false, sign_in: &[] },
    Kind { id: "codex", name: "Codex", cmd: "codex", stdin: true, read: "codex-json", resume: false, home: "CODEX_HOME", xdg: false, sign_in: &["login"] },
    Kind { id: "gemini", name: "Gemini CLI", cmd: "gemini", stdin: true, read: "text", resume: false, home: "", xdg: false, sign_in: &[] },
    Kind { id: "qwen", name: "Qwen Code", cmd: "qwen", stdin: true, read: "text", resume: false, home: "", xdg: false, sign_in: &[] },
    Kind { id: "opencode", name: "OpenCode", cmd: "opencode", stdin: false, read: "text", resume: false, home: "", xdg: true, sign_in: &["auth", "login"] },
    Kind { id: "custom", name: "Another program", cmd: "", stdin: true, read: "text", resume: false, home: "", xdg: false, sign_in: &[] },
];

fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

/// KINDS[kind].args: what each program is started with.
fn args_for(k: &Kind, edits: bool, resume: &str, file: &str, custom: &Value) -> Vec<String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match k.id {
        "claude" => {
            let mut a = s(&["-p", "--output-format", "stream-json", "--verbose"]);
            if !resume.is_empty() {
                a.extend(["--resume".into(), resume.into()]);
            }
            if edits {
                a.extend(s(&["--permission-mode", "acceptEdits"]));
            }
            a
        }
        "codex" => {
            let mut a = s(&CODEX_QUIET_ARGS);
            a.extend(s(&["exec", "--json", "--skip-git-repo-check"]));
            a.extend(if edits { s(&["--full-auto"]) } else { s(&["--sandbox", "read-only"]) });
            a.push("-".into());
            a
        }
        "gemini" | "qwen" => if edits { s(&["--approval-mode", "auto_edit"]) } else { vec![] },
        "opencode" => vec!["run".into(), format!("Read the task in the file {file} and do it.")],
        _ => custom["args"].as_array().into_iter().flatten().map(|a| js::string(Some(a)).replace("{task-file}", file)).collect(),
    }
}

/// launchPlan: a .cmd or .bat (npm's shims on Windows) goes through cmd.exe, with arguments refused that cmd would read
/// as commands; everything else is started directly. (file, args, verbatim).
pub fn launch_plan(exe: &str, args: &[String], win: bool, comspec: &str) -> Result<(String, Vec<String>, bool), String> {
    let low = exe.to_lowercase();
    if win && (low.ends_with(".cmd") || low.ends_with(".bat")) {
        if args.iter().any(|a| a.chars().any(|c| "&|<>^%!\"\r\n".contains(c))) {
            return Err("One of its settings has a character Windows would read as a command (& | < > ^ % ! or a quote). Take it out and try again.".into());
        }
        let q = |s: &str| if s.is_empty() || s.chars().any(char::is_whitespace) { format!("\"{s}\"") } else { s.to_string() };
        let line: Vec<String> = std::iter::once(exe.to_string()).chain(args.iter().cloned()).map(|s| q(&s)).collect();
        return Ok((comspec.to_string(), vec!["/d".into(), "/s".into(), "/c".into(), format!("\"{}\"", line.join(" "))], true));
    }
    Ok((exe.to_string(), args.to_vec(), false))
}

/// accountDir: one sign-in folder per account, per maker ('' with no account).
fn account_dir(data: &Path, kind: &str, account: &str) -> String {
    let a = clean_account(Some(&json!(account)));
    if a.is_empty() {
        String::new()
    } else {
        js::ps(&data.join("agent-accounts").join(format!("{kind}-{a}")))
    }
}

/// accountEnv: the maker's own sign-in folder setting, else XDG folders (OpenCode), else HOME (and USERPROFILE).
fn account_env(k: &Kind, dir: &str, win: bool) -> BTreeMap<String, String> {
    let mut e = BTreeMap::new();
    if dir.is_empty() {
        return e;
    }
    if !k.home.is_empty() {
        e.insert(k.home.into(), dir.into());
    } else if k.xdg {
        for (key, sub) in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state")] {
            e.insert(key.into(), js::ps(&Path::new(dir).join(sub)));
        }
    } else {
        if win {
            e.insert("USERPROFILE".into(), dir.into());
        }
        e.insert("HOME".into(), dir.into());
    }
    e
}

/// What one run has said so far (readLine's notes).
#[derive(Default, Debug)]
pub struct RunNotes {
    pub text: String,
    pub said: String,
    pub session: String,
    pub denied: Vec<String>,
    pub error: String,
    pub stderr: String,
}

fn cut(s: &str, n: usize) -> String {
    js::slice(s, n)
}

/// readLine: one line of what an agent says; returns the line for its log ('' to skip).
pub fn read_line(read: &str, line: &str, run: &mut RunNotes) -> String {
    let t = line.strip_suffix('\r').unwrap_or(line);
    if t.trim().is_empty() {
        return String::new();
    }
    if read == "claude-json" || read == "codex-json" {
        let Some(j) = serde_json::from_str::<Value>(t).ok().filter(Value::is_object) else {
            run.text.push_str(&format!("{t}\n"));
            return t.to_string();
        };
        if read == "claude-json" {
            if js::truthy(j.get("session_id")) {
                run.session = cut(&js::string(j.get("session_id")), 100);
            }
            if j["type"] == "assistant" {
                let mut out = vec![];
                for c in j.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                    if c["type"] == "text" && js::truthy(c.get("text")) {
                        let x = js::string(c.get("text"));
                        run.text.push_str(&format!("{x}\n"));
                        out.push(x);
                    } else if c["type"] == "tool_use" {
                        out.push(format!("→ uses {}", cut(&js::string_or_empty(c.get("name")).chars().collect::<String>().pipe_or("a tool"), 40)));
                    }
                }
                return out.join("\n");
            }
            if j["type"] == "result" {
                if let Some(r) = j["result"].as_str() {
                    run.said = r.to_string();
                }
                if js::truthy(j.get("is_error")) {
                    let why = if js::truthy(j.get("result")) { js::string(j.get("result")) } else if js::truthy(j.get("subtype")) { js::string(j.get("subtype")) } else { "it stopped with an error".into() };
                    run.error = cut(&why, 300);
                }
                let mut denied: Vec<String> = vec![];
                for d in j["permission_denials"].as_array().into_iter().flatten() {
                    let n = cut(&js::string_or_empty(d.get("tool_name")).pipe_or("a tool"), 40);
                    if !denied.contains(&n) {
                        denied.push(n);
                    }
                }
                run.denied = denied;
            }
            return String::new();
        }
        if js::truthy(j.get("thread_id")) {
            run.session = cut(&js::string(j.get("thread_id")), 100);
        }
        let it = j.get("item").cloned().unwrap_or(json!({}));
        let done = j["type"] == "item.completed";
        if done && (it["type"] == "agent_message" || it["item_type"] == "assistant_message") && js::truthy(it.get("text")) {
            let x = js::string(it.get("text"));
            run.said = x.clone();
            run.text.push_str(&format!("{x}\n"));
            return x;
        }
        if done && it["type"] == "command_execution" {
            return format!("→ runs {}", cut(&js::string_or_empty(it.get("command")), 120));
        }
        if done && it["type"] == "file_change" {
            return "→ changes files".into();
        }
        if j.pointer("/msg/type") == Some(&json!("agent_message")) && js::truthy(j.pointer("/msg/message")) {
            let x = js::string(j.pointer("/msg/message"));
            run.said = x.clone();
            run.text.push_str(&format!("{x}\n"));
            return x;
        }
        if j["type"] == "error" || j["type"] == "turn.failed" {
            let why = if js::truthy(j.get("message")) { js::string(j.get("message")) } else if js::truthy(j.pointer("/error/message")) { js::string(j.pointer("/error/message")) } else { "it stopped with an error".into() };
            run.error = cut(&why, 300);
            return run.error.clone();
        }
        return String::new();
    }
    run.text.push_str(&format!("{t}\n"));
    t.to_string()
}

trait PipeOr {
    fn pipe_or(self, d: &str) -> String;
}
impl PipeOr for String {
    fn pipe_or(self, d: &str) -> String {
        if self.is_empty() {
            d.to_string()
        } else {
            self
        }
    }
}

/// endsOnQuestion: only the last few lines count, so a question it answered itself doesn't.
pub fn ends_on_question(text: &str) -> bool {
    let lines: Vec<&str> = text.trim().split('\n').filter(|l| !l.trim().is_empty()).collect();
    let tail3 = lines[lines.len().saturating_sub(3)..].join(" ");
    let t: String = {
        let u: Vec<char> = tail3.chars().collect();
        u[u.len().saturating_sub(400)..].iter().collect()
    };
    let q = regex::Regex::new(r#"\?\s*[)*_`"']*\s*$"#).unwrap();
    let asks = regex::Regex::new(r"(?i)\b(should i|shall i|do you want|would you like|which (one|option)|can you confirm|please confirm|let me know (if|which|whether)|want me to)\b").unwrap();
    q.is_match(&t) || asks.is_match(&t)
}

/// endState: what a run ended as, and why it needs you.
pub fn end_state(run: &RunNotes, code: i32, stopped: bool) -> (&'static str, String) {
    if stopped {
        return ("stopped", "You stopped it.".into());
    }
    if !run.denied.is_empty() {
        return ("needs-you", format!("It wanted to use {} and wasn't allowed. Turn on \"May change files\" for it, or tell it another way.", run.denied.join(", ")));
    }
    if code != 0 || !run.error.is_empty() {
        return ("failed", if run.error.is_empty() { format!("It stopped with code {code}.") } else { run.error.clone() });
    }
    if ends_on_question(if run.said.is_empty() { &run.text } else { &run.said }) {
        return ("needs-you", "It asked you something.".into());
    }
    ("done", String::new())
}

fn kind_name(k: &Value) -> String {
    kind_of(&js::string(Some(k))).flatten().filter(|n| !n.is_empty()).unwrap_or_else(|| js::string(Some(k)))
}

/// handNote: the line added to an agent's own task when agents may hand work to each other.
pub fn hand_note(me: &Value, others: &[Value], node: &str, script: &str) -> String {
    if others.is_empty() {
        return String::new();
    }
    let list: Vec<String> = others.iter().map(|o| format!("{} ({}, in {})", js::string(o.get("name")), kind_name(&o["kind"]), js::string(o.get("folder")))).collect();
    format!("\n\n(Other coding agents are working beside you on this computer: {}. If part of this job suits one of them better, you can hand it that part and wait for its answer by running: {node} \"{script}\" <its name> \"<the task>\". It prints their answer. Only hand on what helps; you are {}.)", list.join("; "), js::string(me.get("name")))
}

/// passText: the task an agent gets when another hands it work.
pub fn pass_text(from: &Value, note: &str) -> String {
    let asked = cut(&js::string_or_empty(from.get("asked")), 3000);
    let said = tail(&js::string_or_empty(from.get("said")), 8000);
    let name = js::string(from.get("name"));
    let note = note.trim();
    format!(
        "{name} ({}, working in {}) handed this on to you.\n\nWhat {name} was asked:\n{}\n\nWhat {name} said:\n{}\n\nYour part: {}",
        kind_name(&from["kind"]),
        js::string(from.get("folder")),
        if asked.is_empty() { "(nothing)".to_string() } else { asked },
        if said.is_empty() { "(nothing yet)".to_string() } else { said },
        if note.is_empty() { "Check its work and carry on from there." } else { note }
    )
}

// ---------------------------------------------------------------- starting programs

/// A program running: its pipes, how to wait for its end (its exit code, -1 for none) and how to stop it.
pub struct Started {
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
    pub wait: Box<dyn FnOnce() -> i32 + Send>,
    pub kill: Arc<dyn Fn() + Send + Sync>,
}

/// How agents are started: the real computer, or a test's stand-in.
pub trait Spawn: Send + Sync {
    fn start(&self, file: &str, args: &[String], cwd: &Path, env: &BTreeMap<String, String>, verbatim: bool) -> Result<Started, String>;
    /// Opens the program's own sign-in in a terminal window of its own.
    fn sign_in(&self, _exe: &str, _args: &[String], _env: &BTreeMap<String, String>, _dir: &Path) -> Result<(), String> {
        Err("There is no terminal here to sign in with.".into())
    }
}

/// The real programs, each in its own process group so Stop ends what it started too.
pub struct Real {
    pub os: &'static str,
}

impl Spawn for Real {
    fn start(&self, file: &str, args: &[String], cwd: &Path, env: &BTreeMap<String, String>, verbatim: bool) -> Result<Started, String> {
        use std::process::{Command, Stdio};
        let mut c = Command::new(file);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000 | 0x0000_0200);
            if verbatim {
                c.raw_arg(args.join(" "));
            } else {
                c.args(args);
            }
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::process::CommandExt;
            let _ = verbatim;
            c.args(args).process_group(0);
        }
        c.current_dir(cwd).env_clear().envs(env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().map(|s| Box::new(s) as Box<dyn Write + Send>);
        let stdout = Box::new(child.stdout.take().ok_or("no output")?);
        let stderr = Box::new(child.stderr.take().ok_or("no output")?);
        let child = Arc::new(Mutex::new(child));
        let (w, k) = (child.clone(), child);
        Ok(Started {
            stdin,
            stdout,
            stderr,
            wait: Box::new(move || loop {
                if let Ok(Some(s)) = w.lock().unwrap().try_wait() {
                    return s.code().unwrap_or(-1);
                }
                std::thread::sleep(Duration::from_millis(50));
            }),
            kill: Arc::new(move || crate::agent::run_code::kill_tree(&mut k.lock().unwrap())),
        })
    }

    fn sign_in(&self, exe: &str, args: &[String], env: &BTreeMap<String, String>, dir: &Path) -> Result<(), String> {
        use std::process::{Command, Stdio};
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut all: BTreeMap<String, String> = std::env::vars().collect();
        crate::no_data_out::add(&mut all);
        all.extend(env.clone());
        let sh = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        let spawned = match self.os {
            "win" => {
                let line: Vec<String> = std::iter::once(exe.to_string()).chain(args.iter().cloned()).map(|s| if s.chars().any(char::is_whitespace) { format!("\"{s}\"") } else { s }).collect();
                let mut c = Command::new(std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()));
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    c.raw_arg(format!("/d /c start \"Sign in\" cmd /k {}", line.join(" ")));
                }
                #[cfg(not(windows))]
                c.args(["/d", "/c", "start", "\"Sign in\"", "cmd", "/k", &line.join(" ")]);
                c.env_clear().envs(&all).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
            }
            os => {
                let exports: Vec<String> = env.iter().map(|(k, v)| format!("export {k}={}", sh(v))).collect();
                let cmd_line = format!("{}; {}", exports.join("; "), std::iter::once(exe.to_string()).chain(args.iter().cloned()).map(|s| sh(&s)).collect::<Vec<_>>().join(" "));
                if os == "mac" {
                    Command::new("/usr/bin/osascript").args(["-e", &format!("tell application \"Terminal\" to do script {}", json!(cmd_line)), "-e", "tell application \"Terminal\" to activate"]).env_clear().envs(&all).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
                } else {
                    let m = Machine { env: all.clone(), ..Machine::test() };
                    let term = ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"].iter().find_map(|t| find_on_path(&m, t).map(|f| (*t, f)));
                    let Some((t, f)) = term else { return Err("Lightsmith couldn't find a terminal program to sign in with.".into()) };
                    let a: Vec<&str> = if t == "gnome-terminal" { vec!["--", "bash", "-lc", &cmd_line] } else { vec!["-e", "bash", "-lc", &cmd_line] };
                    Command::new(f).args(a).env_clear().envs(&all).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
                }
            }
        };
        let mut kid = spawned.map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = kid.wait();
        });
        Ok(())
    }
}

// ---------------------------------------------------------------- the agents

struct RunHandle {
    hops: u32,
    stopped: Arc<AtomicBool>,
    kill: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct St {
    store: Value,
    runs: HashMap<String, RunHandle>,
    tokens: HashMap<String, String>,
    /// Claude Code sessions you run yourself, oldest first: (session id, row).
    outside: Vec<(String, Value)>,
}

/// One home's coding agents.
pub struct Agents {
    data: PathBuf,
    machine: Machine,
    spawn: Arc<dyn Spawn>,
    cfg: Box<dyn Fn() -> Value + Send + Sync>,
    broadcast: Box<dyn Fn(Value) + Send + Sync>,
    st: Mutex<St>,
    ended: Condvar,
}

impl Agents {
    pub fn new(data: PathBuf, machine: Machine, spawn: Arc<dyn Spawn>, cfg: Box<dyn Fn() -> Value + Send + Sync>, broadcast: Box<dyn Fn(Value) + Send + Sync>) -> Arc<Agents> {
        let a = Agents { data, machine, spawn, cfg, broadcast, st: Mutex::new(St::default()), ended: Condvar::new() };
        a.st.lock().unwrap().store = a.load();
        Arc::new(a)
    }

    fn file(&self) -> PathBuf {
        self.data.join("coding-agents.json")
    }

    fn load(&self) -> Value {
        let j = std::fs::read(self.file()).ok().and_then(|t| {
            let t = String::from_utf8_lossy(&t).into_owned();
            serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()
        });
        clean_store(&j.filter(|j| !j.is_null()).unwrap_or(json!({})))
    }

    fn log(&self, text: &str) {
        crate::logbook::log(&(self.cfg)(), "agents", text);
    }

    fn save(&self, st: &St) {
        if let Err(e) = crate::forge::write_json(&self.file(), &st.store) {
            self.log(&format!("couldn't save the coding agents list: {e}"));
        }
    }

    fn agents(st: &St) -> Vec<Value> {
        st.store["agents"].as_array().cloned().unwrap_or_default()
    }

    fn find(st: &St, id_or_name: &str) -> Option<usize> {
        st.store["agents"].as_array()?.iter().position(|a| a["id"] == id_or_name || a["name"] == id_or_name)
    }

    fn agent_mut<'a>(st: &'a mut St, i: usize) -> &'a mut Value {
        &mut st.store["agents"][i]
    }

    fn summary(st: &St) -> Value {
        let agents = Self::agents(st);
        let all: Vec<&Value> = agents.iter().chain(st.outside.iter().map(|(_, o)| o)).collect();
        json!({ "on": st.store["on"], "total": agents.len(), "working": all.iter().filter(|a| a["state"] == "working").count(), "needsYou": all.iter().filter(|a| a["state"] == "needs-you").count() })
    }

    fn changed(&self, st: &St, a: Option<&Value>) {
        let mut ev = json!({ "type": "coding-agents", "summary": Self::summary(st) });
        if let Some(a) = a {
            ev["agent"] = json!({ "id": a["id"], "name": a["name"], "kind": a["kind"], "state": a["state"] });
        }
        (self.broadcast)(ev);
    }

    /// CodingAgents.view with hooks.
    pub fn view(&self) -> Value {
        let st = self.st.lock().unwrap();
        let outside: Vec<Value> = st.outside.iter().map(|(_, o)| o.clone()).collect();
        crate::rooms::view_of(&st.store, &outside, &self.machine)
    }

    fn set_settings(&self, b: &Value) {
        let stop_all = {
            let mut st = self.st.lock().unwrap();
            if let Some(on) = b.get("on") {
                st.store["on"] = json!(on == &json!(true));
            }
            if let Some(h) = b.get("handOff") {
                st.store["handOff"] = json!(h == &json!(true));
            }
            if b.get("custom").is_some_and(|c| c.is_object() || c.is_array()) {
                st.store["custom"] = clean_store(&json!({ "custom": b["custom"] }))["custom"].clone();
            }
            self.save(&st);
            self.changed(&st, None);
            b.get("on").is_some() && st.store["on"] != true
        };
        if stop_all {
            let ids: Vec<String> = self.st.lock().unwrap().runs.keys().cloned().collect();
            for id in ids {
                self.stop(&id);
            }
        }
    }

    /// add: a new agent in its project folder.
    pub fn add(&self, b: &Value) -> Result<Value, String> {
        let kind_id = js::string_or_empty(b.get("kind"));
        let Some(k) = kind(&kind_id) else { return Err("Pick which program.".into()) };
        let mut st = self.st.lock().unwrap();
        if Self::agents(&st).len() >= MAX_AGENTS {
            return Err(format!("At most {MAX_AGENTS} coding agents. Remove one first."));
        }
        let dir = js::string_or_empty(b.get("folder")).trim().to_string();
        if dir.is_empty() || !Path::new(&dir).is_absolute() {
            return Err("Pick the project folder it works in.".into());
        }
        if !Path::new(&dir).is_dir() {
            return Err("That folder isn't there.".into());
        }
        let mut n = clean_name(b.get("name"));
        if n.is_empty() {
            n = format!("{}-{}", k.id, Self::agents(&st).iter().filter(|a| a["kind"] == k.id).count() + 1);
        }
        while Self::find(&st, &n).is_some() {
            let r = 10 + crate::agent::live::random_bytes(1)[0] as usize % 89;
            n = format!("{}-{r}", js::slice(&n, 29));
        }
        let a = clean_agent(&json!({ "id": crate::rooms::new_id(), "name": n, "kind": k.id, "folder": dir, "edits": b.get("edits") == Some(&json!(true)), "account": b.get("account").cloned().unwrap_or(json!("")), "owner": b.get("owner").cloned().unwrap_or(json!("")), "state": "idle" })).ok_or("Pick which program.")?;
        st.store["agents"].as_array_mut().ok_or("no list")?.push(a.clone());
        self.save(&st);
        self.changed(&st, Some(&a));
        let acc = a["account"].as_str().filter(|s| !s.is_empty()).map(|s| format!(", account {s}")).unwrap_or_default();
        drop(st);
        self.log(&format!("added {} ({}) in {dir}{acc}", js::string(a.get("name")), k.name));
        Ok(a)
    }

    /// change: its switches, name, account, owner, "when done, pass to", or clear what it said.
    pub fn change(&self, id: &str, b: &Value) -> Result<(), String> {
        let mut st = self.st.lock().unwrap();
        let i = Self::find(&st, id).ok_or("No such agent.")?;
        let me = st.store["agents"][i]["id"].clone();
        if let Some(e) = b.get("edits") {
            Self::agent_mut(&mut st, i)["edits"] = json!(e == &json!(true));
        }
        if let Some(t) = b.get("then") {
            let target = if js::truthy(Some(t)) { Self::find(&st, &js::string(Some(t))) } else { None };
            let tid = target.map(|j| st.store["agents"][j]["id"].clone());
            if tid.as_ref() == Some(&me) {
                return Err("It can't pass work to itself.".into());
            }
            Self::agent_mut(&mut st, i)["then"] = tid.unwrap_or(json!(""));
        }
        if b.get("account").is_some() {
            let a = Self::agent_mut(&mut st, i);
            a["account"] = json!(clean_account(b.get("account")));
            a["session"] = json!("");
        }
        if b.get("owner").is_some() {
            Self::agent_mut(&mut st, i)["owner"] = json!(plain(b.get("owner"), 30));
        }
        let new_name = clean_name(b.get("name"));
        if b.get("name").is_some() && !new_name.is_empty() && Self::find(&st, &new_name).is_none() {
            Self::agent_mut(&mut st, i)["name"] = json!(new_name);
        }
        if js::truthy(b.get("clear")) {
            let a = Self::agent_mut(&mut st, i);
            for k in ["said", "asked", "session", "why"] {
                a[k] = json!("");
            }
            a["log"] = json!([]);
            if a["state"] != "working" {
                a["state"] = json!("idle");
            }
        }
        self.save(&st);
        let a = st.store["agents"][i].clone();
        self.changed(&st, Some(&a));
        Ok(())
    }

    pub fn remove(&self, id: &str) -> bool {
        let aid = {
            let st = self.st.lock().unwrap();
            match Self::find(&st, id) {
                Some(i) => js::string(Some(&st.store["agents"][i]["id"])),
                None => return false,
            }
        };
        self.stop(&aid);
        let mut st = self.st.lock().unwrap();
        if let Some(list) = st.store["agents"].as_array_mut() {
            list.retain(|x| x["id"] != aid.as_str());
            for x in list.iter_mut() {
                if x["then"] == aid.as_str() {
                    x["then"] = json!("");
                }
            }
        }
        self.save(&st);
        self.changed(&st, None);
        true
    }

    /// ask: starts a run and answers at once; `wait` waits for its end.
    pub fn ask(self: &Arc<Self>, id: &str, text: &str, hops: u32, from: &str) -> Result<(), String> {
        let cfg = (self.cfg)();
        let mut st = self.st.lock().unwrap();
        if st.store["on"] != true {
            return Err("Coding agents are off. Turn them on in Settings, Other apps.".into());
        }
        if cfg.pointer("/noInternet/on") == Some(&json!(true)) {
            return Err(NO_INTERNET.into());
        }
        let i = Self::find(&st, id).ok_or("No such agent.")?;
        let a = st.store["agents"][i].clone();
        let name = js::string(a.get("name"));
        if a["state"] == "working" {
            return Err(format!("{name} is busy. Wait for it, or stop it first."));
        }
        let task: String = js::slice(text.trim(), 40000);
        if task.is_empty() {
            return Err("Say what it should do.".into());
        }
        let k = kind(&js::string(a.get("kind"))).ok_or("No such agent.")?;
        let custom = st.store["custom"].clone();
        let cmd = if k.id == "custom" { js::string(custom.get("cmd")) } else { k.cmd.to_string() };
        let Some(exe) = find_on_path(&self.machine, &cmd) else {
            return Err(format!("{} isn't on this computer (Lightsmith looked for \"{}\" on the PATH).", k.name, if cmd.is_empty() { "nothing set".to_string() } else { cmd }));
        };
        let folder = PathBuf::from(js::string(a.get("folder")));
        if !folder.is_dir() {
            return Err(format!("{name}'s folder isn't there any more."));
        }
        let said = js::string(a.get("said"));
        let session = js::string(a.get("session"));
        let carry = if !said.is_empty() && !(k.resume && !session.is_empty()) { format!("Earlier in this job you said:\n{}\n\nNow: ", tail(&said, 3000)) } else { String::new() };
        let hand_off = st.store["handOff"] == true;
        let others: Vec<Value> = if hand_off { Self::agents(&st).into_iter().filter(|x| x["id"] != a["id"]).collect() } else { vec![] };
        let note = if hand_off && hops < MAX_HOPS {
            let node = find_on_path(&self.machine, "node").map(|p| js::ps(&p)).unwrap_or_else(|| "node".into());
            let script = self.data.join("agent-ask.mjs");
            let _ = std::fs::create_dir_all(&self.data);
            let _ = std::fs::write(&script, ASK_SCRIPT);
            hand_note(&a, &others, &node, &js::ps(&script))
        } else {
            String::new()
        };
        let full = format!("{carry}{task}{note}");
        let wants_file = !k.stdin || (k.id == "custom" && custom["args"].as_array().into_iter().flatten().any(|x| js::string(Some(x)).contains("{task-file}")));
        let mut file = String::new();
        if wants_file {
            let dir = self.data.join("agent-tasks");
            let _ = std::fs::create_dir_all(&dir);
            let f = dir.join(format!("{}.txt", js::string(a.get("id"))));
            std::fs::write(&f, &full).map_err(|e| e.to_string())?;
            file = js::ps(&f);
        }
        let args = args_for(k, a["edits"] == true, if k.resume { &session } else { "" }, &file, &custom);
        let win = self.machine.os() == "win";
        let comspec = self.machine.env("ComSpec").unwrap_or("cmd.exe").to_string();
        let (pfile, pargs, verbatim) = launch_plan(&js::ps(&exe), &args, win, &comspec)?;
        let token: String = crate::agent::live::random_bytes(24).iter().map(|b| format!("{b:02x}")).collect();
        let acc = account_dir(&self.data, k.id, &js::string(a.get("account")));
        if !acc.is_empty() {
            let _ = std::fs::create_dir_all(&acc);
        }
        let mut env = self.machine.env.clone();
        crate::no_data_out::add(&mut env);
        if matches!(k.id, "gemini" | "qwen") {
            if let Some(f) = gemini_quiet_file(&self.data, self.machine.env("GEMINI_CLI_SYSTEM_SETTINGS_PATH")) {
                env.insert("GEMINI_CLI_SYSTEM_SETTINGS_PATH".into(), f.clone());
                env.insert("QWEN_CODE_SYSTEM_SETTINGS_PATH".into(), f);
            }
        }
        env.extend(account_env(k, &acc, win));
        let port = js::number(cfg.get("port"));
        let port = if port.is_nan() || port == 0.0 { f64::from(crate::home_find::PORT) } else { port };
        env.insert("BOB_AGENT_NAME".into(), name.clone());
        env.insert("BOB_AGENT_TOKEN".into(), token.clone());
        env.insert("BOB_AGENTS_URL".into(), format!("http://127.0.0.1:{}/api/coding-agents/ask", port as u64));
        env.insert("NO_COLOR".into(), "1".into());
        let started = self.spawn.start(&pfile, &pargs, &folder, &env, verbatim).map_err(|e| format!("{} wouldn't start: {e}", k.name))?;
        let aid = js::string(a.get("id"));
        let stopped = Arc::new(AtomicBool::new(false));
        st.runs.insert(aid.clone(), RunHandle { hops, stopped: stopped.clone(), kill: started.kill.clone() });
        st.tokens.insert(token.clone(), aid.clone());
        {
            let x = Self::agent_mut(&mut st, i);
            x["state"] = json!("working");
            x["why"] = json!(if from.is_empty() { String::new() } else { format!("Handed on by {from}.") });
            x["asked"] = json!(task);
            x["at"] = json!(js::now_ms() as i64);
            x["runs"] = json!(js::number(x.get("runs")) as i64 + 1);
            let who = if from.is_empty() { "You ask".to_string() } else { format!("{from} asks") };
            push_log(x, vec![format!("— {who}: {}", js::slice(&task.split_whitespace().collect::<Vec<_>>().join(" "), 300))]);
        }
        self.save(&st);
        let now = st.store["agents"][i].clone();
        self.changed(&st, Some(&now));
        drop(st);
        self.log(&format!("{name} started{}", if from.is_empty() { String::new() } else { format!(" (handed on by {from})") }));
        let me = self.clone();
        let Started { stdin, stdout, stderr, wait, .. } = started;
        let input = if k.stdin { full.clone() } else { String::new() };
        std::thread::spawn(move || me.follow(aid, k, stdin, input, stdout, stderr, wait, stopped, token, hops, file));
        Ok(())
    }

    /// Reads one run to its end, then records how it ended and passes the work on when it should.
    #[allow(clippy::too_many_arguments)]
    fn follow(self: Arc<Self>, aid: String, k: &'static Kind, stdin: Option<Box<dyn Write + Send>>, input: String, stdout: Box<dyn Read + Send>, stderr: Box<dyn Read + Send>, wait: Box<dyn FnOnce() -> i32 + Send>, stopped: Arc<AtomicBool>, token: String, hops: u32, file: String) {
        if let Some(mut w) = stdin {
            let _ = w.write_all(input.as_bytes());
        }
        let run = Arc::new(Mutex::new(RunNotes::default()));
        let (me, r2, id2) = (self.clone(), run.clone(), aid.clone());
        let errs = std::thread::spawn(move || {
            let lines = std::io::BufReader::new(stderr).lines();
            for l in lines.map_while(Result::ok) {
                let t = l.trim().to_string();
                if t.is_empty() {
                    continue;
                }
                me.add_log(&id2, vec![format!("! {}", js::slice(&t, 300))]);
                let mut r = r2.lock().unwrap();
                if r.error.is_empty() && r.stderr.is_empty() && regex::Regex::new(r"(?i)error|not logged in|login|auth").unwrap().is_match(&t) {
                    r.stderr = js::slice(&t, 300);
                }
            }
        });
        for l in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            let shown = read_line(k.read, &l, &mut run.lock().unwrap());
            if !shown.is_empty() {
                self.add_log(&aid, shown.split('\n').filter(|x| !x.trim().is_empty()).map(|x| js::slice(x, 500)).collect());
            }
        }
        let _ = errs.join();
        let code = wait();
        let mut run = std::mem::take(&mut *run.lock().unwrap());
        if run.error.is_empty() && code != 0 && !run.stderr.is_empty() {
            run.error = run.stderr.clone();
        }
        let was_stopped = stopped.load(Ordering::SeqCst);
        let (state, why) = end_state(&run, code, was_stopped);
        let said = tail(if run.said.is_empty() { run.text.trim() } else { run.said.trim() }, SAID_MAX);
        let mut st = self.st.lock().unwrap();
        st.runs.remove(&aid);
        st.tokens.remove(&token);
        if !file.is_empty() {
            let _ = std::fs::remove_file(&file);
        }
        let Some(i) = Self::find(&st, &aid) else {
            self.ended.notify_all();
            return;
        };
        {
            let a = Self::agent_mut(&mut st, i);
            if !said.is_empty() || !was_stopped {
                a["said"] = json!(said);
            }
            if !run.session.is_empty() {
                a["session"] = json!(run.session);
            }
            a["state"] = json!(state);
            a["why"] = json!(why);
            a["at"] = json!(js::now_ms() as i64);
        }
        self.save(&st);
        let a = st.store["agents"][i].clone();
        self.changed(&st, Some(&a));
        let then = js::string(a.get("then"));
        let next = if state == "done" && !then.is_empty() { Self::find(&st, &then).map(|j| st.store["agents"][j].clone()) } else { None };
        drop(st);
        let name = js::string(a.get("name"));
        self.log(&format!("{name} {}{}", state_words(state), if why.is_empty() { String::new() } else { format!(": {why}") }));
        self.ended.notify_all();
        // When done, pass to: the chain carries on, up to MAX_HOPS in a row.
        if let Some(next) = next {
            let nname = js::string(next.get("name"));
            if hops + 1 > MAX_HOPS {
                self.add_log(&aid, vec![format!("— Not passed to {nname}: that would be more than {MAX_HOPS} hand-ons in a row.")]);
            } else if next["state"] == "working" {
                self.add_log(&aid, vec![format!("— Not passed to {nname}: it's busy. Press Pass to when it's free.")]);
            } else if let Err(e) = self.ask(&js::string(next.get("id")), &pass_text(&a, ""), hops + 1, &name) {
                self.log(&format!("couldn't pass {name}'s work to {nname}: {e}"));
            }
        }
    }

    fn add_log(&self, id: &str, lines: Vec<String>) {
        let mut st = self.st.lock().unwrap();
        if let Some(i) = Self::find(&st, id) {
            push_log(Self::agent_mut(&mut st, i), lines);
            self.save(&st);
        }
    }

    /// Waits until the agent isn't working (or `most` has passed); the agent then.
    pub fn wait(&self, id: &str, most: Duration) -> Option<Value> {
        let deadline = std::time::Instant::now() + most;
        let mut st = self.st.lock().unwrap();
        loop {
            let i = Self::find(&st, id)?;
            let aid = js::string(Some(&st.store["agents"][i]["id"]));
            if !st.runs.contains_key(&aid) {
                return Some(st.store["agents"][i].clone());
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Some(st.store["agents"][i].clone());
            }
            st = self.ended.wait_timeout(st, left).unwrap().0;
        }
    }

    pub fn stop(&self, id: &str) -> bool {
        let st = self.st.lock().unwrap();
        let Some(i) = Self::find(&st, id) else { return false };
        let aid = js::string(Some(&st.store["agents"][i]["id"]));
        let Some(r) = st.runs.get(&aid) else { return false };
        r.stopped.store(true, Ordering::SeqCst);
        let kill = r.kill.clone();
        drop(st);
        kill();
        true
    }

    /// Every running agent is stopped.
    pub fn stop_every(&self) {
        let ids: Vec<String> = self.st.lock().unwrap().runs.keys().cloned().collect();
        for id in ids {
            self.stop(&id);
        }
    }

    /// pass: one agent's work to another, with your note.
    pub fn pass(self: &Arc<Self>, from: &str, to: &str, note: &str) -> Result<(), String> {
        let (f, t) = {
            let st = self.st.lock().unwrap();
            let f = Self::find(&st, from).map(|i| st.store["agents"][i].clone());
            let t = Self::find(&st, to).map(|i| st.store["agents"][i].clone());
            (f, t)
        };
        let (Some(f), Some(t)) = (f, t) else { return Err("No such agent.".into()) };
        if f["id"] == t["id"] {
            return Err("Pick another agent.".into());
        }
        self.ask(&js::string(t.get("id")), &pass_text(&f, note), 0, &js::string(f.get("name")))
    }

    /// askFromAgent: an agent asks another (agent-ask.mjs, with its run's token) and waits for the answer.
    pub fn ask_from_agent(self: &Arc<Self>, b: &Value) -> (u16, Value) {
        let token = js::string_or_empty(b.get("token"));
        let (from, target, hops, others) = {
            let st = self.st.lock().unwrap();
            let Some(from_id) = st.tokens.get(&token).cloned() else { return (403, json!({ "error": "Only a coding agent Lightsmith is running can ask another one." })) };
            if st.store["handOff"] != true {
                return (403, json!({ "error": "Handing work between agents is off in Lightsmith." }));
            }
            let from = Self::find(&st, &from_id).map(|i| st.store["agents"][i].clone()).unwrap_or(Value::Null);
            let to = js::string_or_empty(b.get("to")).trim().to_lowercase();
            let target = Self::find(&st, &to).map(|i| st.store["agents"][i].clone());
            let others: Vec<String> = Self::agents(&st).iter().filter(|x| x["id"] != from_id.as_str()).map(|x| js::string(x.get("name"))).collect();
            let hops = st.runs.get(&from_id).map(|r| r.hops).unwrap_or(0) + 1;
            (from, target, hops, others)
        };
        let Some(target) = target else {
            let to = js::slice(&js::string_or_empty(b.get("to")), 40);
            return (404, json!({ "error": format!("There's no agent called {to}. Ask one of: {}.", if others.is_empty() { "none".to_string() } else { others.join(", ") }) }));
        };
        if target["id"] == from["id"] {
            return (400, json!({ "error": "That's you." }));
        }
        if hops > MAX_HOPS {
            return (429, json!({ "error": format!("That would be more than {MAX_HOPS} hand-ons in a row. Do this part yourself.") }));
        }
        let fname = js::string(from.get("name"));
        let text = format!("{fname} (another coding agent) asks you:\n\n{}", js::slice(&js::string_or_empty(b.get("text")), 20000));
        let tid = js::string(target.get("id"));
        if let Err(e) = self.ask(&tid, &text, hops, &fname) {
            return (409, json!({ "error": e }));
        }
        let done = self.wait(&tid, WAIT_MAX).unwrap_or(target);
        // No silent stop: an answer still coming after the wait says so in plain words (Bob sends back "working" alone).
        let why = if done["state"] == "working" { json!(format!("{} is still working after {} minutes. Carry on and ask it again later for its answer.", js::string(done.get("name")), WAIT_MAX.as_secs() / 60)) } else { done["why"].clone() };
        (200, json!({ "name": done["name"], "state": done["state"], "said": done["said"], "why": why }))
    }

    /// Claude Code status: a new hook key (only its hash is kept).
    fn new_hook_key(&self) -> String {
        let k = format!("bobhook_{}", crate::agent::live::random_bytes(24).iter().map(|b| format!("{b:02x}")).collect::<String>());
        let mut st = self.st.lock().unwrap();
        st.store["hookHash"] = json!(crate::hash::sha256_hex(k.as_bytes()));
        self.save(&st);
        k
    }

    pub fn hook_ok(&self, key: &str) -> bool {
        let st = self.st.lock().unwrap();
        let want = st.store["hookHash"].as_str().unwrap_or("");
        if st.store["claudeStatus"] != true || want.is_empty() || key.is_empty() {
            return false;
        }
        let got = crate::hash::sha256_hex(key.as_bytes());
        // The same time for every key: every byte is compared.
        got.len() == want.len() && got.bytes().zip(want.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    }

    /// hook: what a Claude Code session you run yourself is doing.
    pub fn hook(&self, j: &Value) {
        let sid = plain(j.get("session_id"), 100);
        if sid.is_empty() {
            return;
        }
        let mut st = self.st.lock().unwrap();
        if Self::agents(&st).iter().any(|a| a["kind"] == "claude" && a["session"] == sid.as_str()) {
            return;
        }
        let ev = js::string_or_empty(j.get("hook_event_name"));
        if ev == "SessionEnd" {
            st.outside.retain(|(s, _)| *s != sid);
            self.changed(&st, None);
            return;
        }
        let state = match ev.as_str() {
            "UserPromptSubmit" | "PreToolUse" => "working",
            "Notification" => "needs-you",
            "Stop" => "done",
            _ => return,
        };
        let folder = js::slice(&js::string_or_empty(j.get("cwd")), 500);
        let base = Path::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let was = st.outside.iter().find(|(s, _)| *s == sid).map(|(_, o)| o["state"].clone());
        let why = if state == "needs-you" { plain(j.get("message"), 200).pipe_or("It's waiting for you.") } else { String::new() };
        let row = json!({ "id": sid, "name": format!("Claude Code in {}", if base.is_empty() { "a folder" } else { &base }), "kind": "claude", "folder": folder, "state": state, "why": why, "at": js::now_ms() as i64, "outside": true });
        match st.outside.iter_mut().find(|(s, _)| *s == sid) {
            Some(x) => x.1 = row.clone(),
            None => st.outside.push((sid.clone(), row.clone())),
        }
        while st.outside.len() > 20 {
            st.outside.remove(0);
        }
        if was.as_ref() != Some(&json!(state)) {
            self.changed(&st, Some(&row));
        }
    }

    /// signInPlan: the program's own sign-in, with the account's folder.
    fn sign_in(&self, b: &Value) -> Result<(), String> {
        let kind_id = js::string_or_empty(b.get("kind"));
        let k = kind(&kind_id).filter(|k| k.id != "custom").ok_or("Pick which program.")?;
        let dir = account_dir(&self.data, k.id, &js::string_or_empty(b.get("account")));
        if (self.cfg)().pointer("/noInternet/on") == Some(&json!(true)) {
            return Err(NO_INTERNET.into());
        }
        let exe = find_on_path(&self.machine, k.cmd).ok_or(format!("{} isn't on this computer.", k.name))?;
        let env = if dir.is_empty() { BTreeMap::new() } else { account_env(k, &dir, self.machine.os() == "win") };
        let at = if dir.is_empty() { self.machine.home_dir.clone() } else { PathBuf::from(&dir) };
        self.spawn.sign_in(&js::ps(&exe), &k.sign_in.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &env, &at)
    }
}

fn push_log(a: &mut Value, lines: Vec<String>) {
    let mut log: Vec<Value> = a["log"].as_array().cloned().unwrap_or_default();
    log.extend(lines.into_iter().map(Value::from));
    let n = log.len();
    a["log"] = json!(log[n.saturating_sub(LOG_LINES)..]);
}

/// quiet-tools.js geminiQuietEnv: Gemini's and Qwen's system settings file with usage statistics, updates and
/// telemetry off; a system settings file the person already had is kept inside it.
fn gemini_quiet_file(data: &Path, had: Option<&str>) -> Option<String> {
    let file = data.join("quiet-tools").join("gemini-system-settings.json");
    let mut base = had
        .filter(|h| !h.is_empty() && js::resolve(Path::new(h)) != js::resolve(&file))
        .and_then(|h| std::fs::read_to_string(h).ok())
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or(json!({}));
    let quiet = json!({ "privacy": { "usageStatisticsEnabled": false }, "general": { "enableAutoUpdate": false, "enableAutoUpdateNotification": false }, "telemetry": { "enabled": false } });
    fn merge(base: &mut Value, q: &Value) {
        for (k, v) in q.as_object().into_iter().flatten() {
            if v.is_object() {
                if !base.get(k).is_some_and(Value::is_object) {
                    base[k] = json!({});
                }
                merge(&mut base[k], v);
            } else {
                base[k] = v.clone();
            }
        }
    }
    merge(&mut base, &quiet);
    std::fs::create_dir_all(file.parent()?).ok()?;
    std::fs::write(&file, format!("{}\n", serde_json::to_string_pretty(&base).ok()?)).ok()?;
    Some(js::ps(&file))
}

// ---------------------------------------------------------------- Claude Code's own hooks

fn hook_command(port: u64, key: &str) -> String {
    format!("curl -s -m 2 -X POST -H \"Content-Type: application/json\" -H \"X-Bob-Hook: {key}\" --data-binary @- http://127.0.0.1:{port}{HOOK_MARK}")
}

fn is_ours(h: &Value) -> bool {
    h.get("command").and_then(Value::as_str).is_some_and(|c| c.contains(HOOK_MARK))
}

fn backup_name(file: &Path) -> PathBuf {
    let stamp: String = js::iso_time(js::now_ms()).replace([':', '.'], "-").chars().take(19).collect();
    PathBuf::from(format!("{}.bob-backup-{stamp}", js::ps(file)))
}

fn write_pretty(file: &Path, v: &Value) -> Result<(), String> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = PathBuf::from(format!("{}.part", js::ps(file)));
    std::fs::write(&part, serde_json::to_string_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&part, file).map_err(|e| e.to_string())
}

/// connectHooks: our hook in each of Claude Code's four events, after a backup of its settings.
pub fn connect_hooks(file: &Path, port: u64, key: &str) -> Result<String, String> {
    let mut data = json!({});
    let mut backup = String::new();
    if file.exists() {
        let raw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        let raw = raw.trim_start_matches('\u{feff}');
        if !raw.trim().is_empty() {
            data = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            if !data.is_object() {
                return Err("not a settings file".into());
            }
        }
        let b = backup_name(file);
        std::fs::copy(file, &b).map_err(|e| e.to_string())?;
        backup = js::ps(&b);
    }
    if !data["hooks"].is_object() {
        data["hooks"] = json!({});
    }
    for ev in HOOK_EVENTS {
        let mut list: Vec<Value> = data["hooks"][ev].as_array().cloned().unwrap_or_default().into_iter().filter_map(|mut m| {
            let hooks: Vec<Value> = m.get("hooks").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter(|h| !is_ours(h)).collect();
            if hooks.is_empty() {
                return None;
            }
            if let Some(o) = m.as_object_mut() {
                o.insert("hooks".into(), json!(hooks));
            }
            Some(m)
        }).collect();
        list.push(json!({ "hooks": [{ "type": "command", "command": hook_command(port, key), "timeout": 5 }] }));
        data["hooks"][ev] = json!(list);
    }
    write_pretty(file, &data)?;
    Ok(backup)
}

/// disconnectHooks: our hooks taken out again (a backup first); the person's own hooks stay.
pub fn disconnect_hooks(file: &Path) {
    let Ok(raw) = std::fs::read_to_string(file) else { return };
    let raw = raw.trim_start_matches('\u{feff}');
    let Ok(mut data) = serde_json::from_str::<Value>(if raw.trim().is_empty() { "{}" } else { raw }) else { return };
    let Some(hooks) = data.get("hooks").and_then(Value::as_object).cloned() else { return };
    let _ = std::fs::copy(file, backup_name(file));
    let mut out = Map::new();
    for (ev, list) in hooks {
        let Some(list) = list.as_array() else {
            out.insert(ev, list);
            continue;
        };
        let kept: Vec<Value> = list.iter().filter_map(|m| {
            let hooks: Vec<Value> = m.get("hooks").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter(|h| !is_ours(h)).collect();
            if hooks.is_empty() {
                return None;
            }
            let mut m = m.clone();
            m["hooks"] = json!(hooks);
            Some(m)
        }).collect();
        if !kept.is_empty() {
            out.insert(ev, json!(kept));
        }
    }
    if out.is_empty() {
        data.as_object_mut().map(|o| o.remove("hooks"));
    } else {
        data["hooks"] = Value::Object(out);
    }
    let _ = write_pretty(file, &data);
}

// ---------------------------------------------------------------- one list per home, and the routes

fn registry() -> &'static Mutex<HashMap<PathBuf, Arc<Agents>>> {
    static R: OnceLock<Mutex<HashMap<PathBuf, Arc<Agents>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// The agents of whoever is in at this home (each person has a list and accounts of their own), made on first use
/// (the real programs).
pub fn for_brain(b: &Brain) -> Arc<Agents> {
    let mut r = registry().lock().unwrap();
    let own = crate::people::own_dir(&b.home.data_dir);
    r.entry(own.clone())
        .or_insert_with(|| {
            let (home, machine, desk) = (b.home.clone(), b.machine.clone(), b.agent.clone());
            let data = b.home.data_dir.clone();
            let os = machine.os();
            Agents::new(
                own.clone(),
                b.machine.clone(),
                Arc::new(Real { os }),
                Box::new(move || crate::config::load(&home, &machine)),
                Box::new(move |ev| {
                    // Someone else's agents work on, but only their own windows hear of them.
                    if let Some(d) = desk.get().filter(|_| crate::people::own_dir(&data) == own) {
                        d.broadcast(ev);
                    }
                }),
            )
        })
        .clone()
}

/// A person's agents are stopped and forgotten (Guest signed out, or the person was removed).
pub fn forget(dir: &Path) {
    let gone = registry().lock().unwrap().remove(dir);
    if let Some(a) = gone {
        a.stop_every();
    }
}

/// This home's agents if they were made (GET /api/coding-agents shows them then).
pub fn running(b: &Brain) -> Option<Arc<Agents>> {
    registry().lock().unwrap().get(&crate::people::own_dir(&b.home.data_dir)).cloned()
}

/// Puts a test's list in place for a home.
pub fn set_for(data: PathBuf, a: Arc<Agents>) {
    registry().lock().unwrap().insert(data, a);
}

fn local_only() -> Reply {
    Reply::err(403, super::LOCAL_ONLY)
}

/// GET and POST /api/coding-agents and its own routes, as agentsRoute answers them.
pub fn route(b: &Brain, c: &Call) -> Reply {
    let agents = for_brain(b);
    let body = c.body.clone().unwrap_or(json!({}));
    let p = c.path.as_str();
    if p == "/api/coding-agents/hook" {
        // Claude Code's hooks were set up by one person; their key finds that person's list, whoever is in now.
        let owner = registry().lock().unwrap().get(&b.home.data_dir).cloned();
        let agents = owner.filter(|o| o.hook_ok(&c.hook_key)).unwrap_or(agents);
        // Programs on this computer, not pages: a page's origin is refused, and the key is Claude Code's own.
        if !c.local || !c.origin.is_empty() || !agents.hook_ok(&c.hook_key) {
            return Reply::bytes(403, "text/plain", vec![]);
        }
        agents.hook(&body);
        return Reply::bytes(204, "text/plain", vec![]);
    }
    if p == "/api/coding-agents/ask" {
        if !c.local || !c.origin.is_empty() {
            return Reply::err(403, "no");
        }
        let (status, v) = agents.ask_from_agent(&body);
        return Reply::json(status, v);
    }
    if p == "/api/coding-agents" && c.method == "GET" {
        return Reply::ok(agents.view());
    }
    if p == "/api/coding-agents" {
        if !c.local {
            return local_only();
        }
        let hooks = crate::rooms::claude_settings_file(&b.machine);
        if body.get("claudeStatus") == Some(&json!(true)) {
            let key = agents.new_hook_key();
            let port = { let n = js::number(b.cfg().get("port")); if n.is_nan() || n == 0.0 { u64::from(crate::home_find::PORT) } else { n as u64 } };
            match connect_hooks(&hooks, port, &key) {
                Ok(backup) => {
                    let mut st = agents.st.lock().unwrap();
                    st.store["claudeStatus"] = json!(true);
                    agents.save(&st);
                    drop(st);
                    agents.log(&format!("Claude Code status on (backup {})", if backup.is_empty() { "none: new file".to_string() } else { backup }));
                }
                Err(e) => return Reply::err(409, &e),
            }
        }
        if body.get("claudeStatus") == Some(&json!(false)) {
            let mut st = agents.st.lock().unwrap();
            st.store["claudeStatus"] = json!(false);
            st.store["hookHash"] = json!("");
            st.outside.clear();
            agents.save(&st);
            drop(st);
            disconnect_hooks(&hooks);
            agents.log("Claude Code status off");
        }
        if js::truthy(body.get("pick")) {
            let folder = b.outside.window_ask(&json!({ "do": "pick", "folder": true, "title": "Pick the project folder", "filters": [] }), Duration::from_secs(30 * 60));
            return Reply::ok(json!({ "folder": folder.map(|f| js::string_or_empty(Some(&f))).unwrap_or_default() }));
        }
        if let Some(s) = body.get("signIn").filter(|s| js::truthy(Some(s))) {
            return match agents.sign_in(s) {
                Ok(()) => Reply::ok(json!({ "ok": true })),
                Err(e) => Reply::err(409, &e),
            };
        }
        if let Some(add) = body.get("add").filter(|a| js::truthy(Some(a))) {
            if let Err(e) = agents.add(add) {
                return Reply::err(409, &e);
            }
            // Adding an agent is the go to run agents, so the switch turns on with it.
            let mut st = agents.st.lock().unwrap();
            if st.store["on"] != true {
                st.store["on"] = json!(true);
                agents.save(&st);
                drop(st);
                agents.log("coding agents on (an agent was added)");
            }
        }
        agents.set_settings(&body);
        return Reply::ok(agents.view());
    }
    // /api/coding-agents/<id>/(ask|stop|pass|change|remove)
    let parts: Vec<&str> = p.trim_start_matches("/api/coding-agents/").split('/').collect();
    let ok_id = |s: &str| s.len() == 12 && s.bytes().all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x));
    if c.method == "POST" && parts.len() == 2 && ok_id(parts[0]) && ["ask", "stop", "pass", "change", "remove"].contains(&parts[1]) {
        let (id, what) = (parts[0], parts[1]);
        if (what == "change" || what == "remove") && !c.local {
            return local_only();
        }
        let r = match what {
            "ask" => agents.ask(id, &js::string_or_empty(body.get("text")), 0, ""),
            "stop" => {
                agents.stop(id);
                Ok(())
            }
            "pass" => agents.pass(id, &js::string_or_empty(body.get("to")), &js::string_or_empty(body.get("text"))),
            "change" => agents.change(id, &body),
            _ => {
                agents.remove(id);
                Ok(())
            }
        };
        return match r {
            Ok(()) => Reply::ok(agents.view()),
            Err(e) => Reply::err(409, &e),
        };
    }
    Reply::err(404, "no such page")
}

#[cfg(test)]
mod tests;
