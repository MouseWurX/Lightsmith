// The Forge console (Bob's src/lab-console.js, 15 Nov 2026), Lab > Forge: one window with three panels, any of them on
// either side. The Server (a terminal: the model loaded here or a rented GPU, every request and reply, and what scripts
// print), the Chat (talk to the loaded model) and Set up (its dials). Between a tool and the server sits the Lab's
// relay (lab_console_relay.rs), so every request sent and every reply returned is on the record, and "Hold each
// request" lets the owner read, fix or drop a request before it goes.
//
// Rules, as Bob's: running anything needs "Let the Lab run commands here" (labConsole, off unless switched on) and
// this computer itself. The command line runs scripts from the model-lab folder only, as a list of words, never
// through a shell. It never rents: a rental starts only from the purchase card (lab_console_rent.rs makes its plan),
// and ending one names its pod (a bare --kill would delete every Forge GPU). Keys and tokens never reach a script that
// isn't the Forge, and never show: every line is scrubbed.
//
// The console is held by the Lab (lab_run::Lab::console), one per Lab, as Bob's is.

use crate::forge::scrub;
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_pages::forge_dir;
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

pub const CHANNELS: [&str; 4] = ["server", "traffic", "model", "tool"];
const MAX_ENTRIES: usize = 6000;
pub(crate) const MAX_TEXT: usize = 16000;
const MAX_LINE: usize = 1000;
const MAX_BUTTONS: usize = 24;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

// ---------------------------------------------------------------- the command line: words, never a shell

/// parseLine: "a b" and 'a b' keep their spaces; a backslash is an ordinary letter (Windows paths), so nothing else
/// is special.
pub fn parse_line(text: &str) -> Result<Vec<String>, String> {
    if text.encode_utf16().count() > MAX_LINE {
        return Err(format!("That line is too long ({MAX_LINE} letters at most)."));
    }
    if text.contains(['\0', '\r', '\n']) {
        return Err("One line at a time.".into());
    }
    let (mut out, mut cur, mut q, mut had) = (vec![], String::new(), None::<char>, false);
    for c in text.chars() {
        if let Some(open) = q {
            if c == open {
                q = None;
            } else {
                cur.push(c);
            }
            continue;
        }
        if c == '"' || c == '\'' {
            q = Some(c);
            had = true;
            continue;
        }
        if c.is_whitespace() {
            if !cur.is_empty() || had {
                out.push(std::mem::take(&mut cur));
            }
            had = false;
            continue;
        }
        cur.push(c);
    }
    if q.is_some() {
        return Err("A quote is left open.".into());
    }
    if !cur.is_empty() || had {
        out.push(cur);
    }
    Ok(out)
}

/// channelOf: which readout a line belongs in. `kind`: server (a model server's own log), forge (the Forge's
/// timeline, whose rented GPU's own lines are two spaces in) or tool (a script's output).
pub fn channel_of(line: &str, kind: &str) -> &'static str {
    static SERVER: OnceLock<Regex> = OnceLock::new();
    static MODEL: OnceLock<Regex> = OnceLock::new();
    let server = re(&SERVER, r"(?i)(\bpod\b|\brent(ed|ing)?\b|\bdoor\b|upload|download|\bdeleting\b|\bdeleted\b|network volume|data cent(re|er)|\bplaces\b|\bproxy\b|/health\b|llama-server|listening|load_tensors|llama_model_load|ggml_|\bCUDA\b|\bVulkan\b|\bMetal\b|offload|^\s*srv\b|^\s*slot\b|^\s*main: |cap reached|\$\d+(\.\d+)?/h|\bssh\b|\bcontainer\b)");
    let model = re(&MODEL, r"(?i)(\bloss\b|\bepoch\b|\bstep \d|\bsteps? \d+\s*/\s*\d+|\bheal|\bteacher\b|perplexity|\bppl\b|\blessons?\b|\banswer|\bscore|\bgrad|\blr[=:]|tokens?/s|\bt/s\b|\beval\b|benchmark)");
    if kind == "server" {
        return "server";
    }
    if kind == "forge" && line.starts_with("  ") {
        return if server.is_match(line) { "server" } else { "model" };
    }
    if server.is_match(line) {
        return "server";
    }
    if model.is_match(line) {
        return "model";
    }
    "tool"
}

/// cleanEnv: a script's environment with no key, token, secret or password, then `add` on top.
pub fn clean_env(env: &[(String, String)], add: &[(String, String)]) -> Vec<(String, String)> {
    static SECRET: OnceLock<Regex> = OnceLock::new();
    let secret = re(&SECRET, r"(?i)(KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL|COOKIE)");
    let mut out: Vec<(String, String)> = env.iter().filter(|(k, _)| !secret.is_match(k)).cloned().collect();
    for (k, v) in add {
        out.retain(|(x, _)| x != k);
        out.push((k.clone(), v.clone()));
    }
    out
}

fn pod_ok(s: &str) -> bool {
    crate::forge_run::pod_ok(s)
}

/// What a typed command runs, checked (checkCommand).
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub label: String,
    /// The Forge itself: it alone gets the rental key.
    pub forge: bool,
    /// The readout its lines go to ("" for each line's own).
    pub ch: &'static str,
}

/// What check_command needs to know about this computer.
pub struct Where<'a> {
    /// The model-lab folder ("" when it isn't found).
    pub dir: &'a str,
    /// The relay's address, for {url} ("" when nothing is loaded).
    pub url: &'a str,
    pub platform: &'a str,
    pub node: &'a Path,
}

/// checkCommand: what a typed command runs, or the reason it doesn't, in words.
pub fn check_command(words: &[String], w: &Where) -> Result<Checked, String> {
    static RENTS: OnceLock<Regex> = OnceLock::new();
    let rents = re(&RENTS, r"RUNPOD_API_KEY|api\.runpod\.io|rest\.runpod\.io");
    let Some((verb, rest)) = words.split_first() else { return Err("Type a command. \"help\" lists them.".into()) };
    if w.dir.is_empty() {
        return Err("Bob can't find the model-lab folder, so there are no scripts to run.".into());
    }
    let dir = js::resolve(Path::new(w.dir));
    let sub = |a: &String| -> Result<String, String> {
        if !a.contains("{url}") {
            return Ok(a.clone());
        }
        if w.url.is_empty() {
            return Err("{url} is the server loaded here, and none is. Load one on the server side first (\"load <brain>\").".into());
        }
        Ok(a.replace("{url}", w.url))
    };
    let subs = |xs: &[String]| xs.iter().map(sub).collect::<Result<Vec<_>, _>>();
    let script = |p: Option<&String>, exts: &[&str]| -> Result<PathBuf, String> {
        let Some(p) = p.filter(|p| !p.is_empty()) else { return Err("Name the script, like \"node tool-pick.mjs --help\".".into()) };
        let f = js::resolve(&dir.join(p));
        if !(f == dir || f.starts_with(&dir)) {
            return Err("Only scripts in the model-lab folder run here.".into());
        }
        let ext = f.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
        if !exts.contains(&ext.as_str()) {
            return Err(format!("That isn't a {} script.", exts.join(" or ")));
        }
        if f.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == "forge.mjs") {
            return Err("Run the Forge as \"forge --status\", \"forge --places\" or \"forge --kill <podId>\". It never rents from here: a rental starts only from its purchase card.".into());
        }
        if !f.is_file() {
            return Err(format!("{p} isn't in the model-lab folder."));
        }
        let src = std::fs::read(&f).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if rents.is_match(&src) {
            return Err(format!("{} can rent a card, so it doesn't run from the command line. Rentals start only from a purchase card.", f.file_name().unwrap_or_default().to_string_lossy()));
        }
        Ok(f)
    };
    let label = |first: &str| std::iter::once(first.to_string()).chain(rest.iter().cloned()).collect::<Vec<_>>().join(" ");
    match verb.as_str() {
        "node" => {
            let f = script(rest.first(), &[".mjs", ".js", ".cjs"])?;
            let mut args = vec![js::ps(&f)];
            args.extend(subs(&rest[1..])?);
            Ok(Checked { exe: w.node.to_path_buf(), args, cwd: dir.clone(), label: label("node"), forge: false, ch: "" })
        }
        "python" | "python3" | "py" => {
            let f = script(rest.first(), &[".py"])?;
            let mut args = vec![js::ps(&f)];
            args.extend(subs(&rest[1..])?);
            Ok(Checked { exe: PathBuf::from(if w.platform == "win32" { "python" } else { "python3" }), args, cwd: dir.clone(), label: label("python"), forge: false, ch: "" })
        }
        "forge" => {
            let f = dir.join("forge").join("forge.mjs");
            if !f.is_file() {
                return Err("The Forge isn't in this model-lab folder.".into());
            }
            let cwd = dir.join("forge");
            let (flag, arg, more) = (rest.first().map(String::as_str), rest.get(1), rest.get(2..).unwrap_or(&[]));
            let run = |args: Vec<String>, label: String| Checked { exe: w.node.to_path_buf(), args: std::iter::once(js::ps(&f)).chain(args).collect(), cwd: cwd.clone(), label, forge: true, ch: "server" };
            match flag {
                Some("--status") if arg.is_none() => Ok(run(vec!["--status".into()], "forge --status".into())),
                Some("--places") if more.is_empty() => {
                    let mut a = vec!["--places".to_string()];
                    if let Some(x) = arg {
                        a.push(x.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ',' | '.' | '-')).collect());
                    }
                    Ok(run(a, format!("forge --places{}", arg.map(|x| format!(" {x}")).unwrap_or_default())))
                }
                Some("--kill") => {
                    let Some(pod) = arg else { return Err("Name the pod: \"forge --kill <podId>\". A bare --kill would delete every Forge card.".into()) };
                    if !pod_ok(pod) || !more.is_empty() {
                        return Err("That isn't a pod id. \"forge --status\" lists them.".into());
                    }
                    Ok(run(vec!["--kill".into(), pod.clone()], format!("forge --kill {pod}")))
                }
                _ => Err("From here the Forge only lists cards (--status), looks for free ones (--places) or deletes one by name (--kill <podId>). A run starts from its purchase card.".into()),
            }
        }
        v => Err(format!("\"{v}\" isn't a command here. Use node, python or forge, or \"help\".")),
    }
}

/// killTree: a command and everything it started. taskkill /T on Windows, the process group elsewhere (SIGTERM,
/// then SIGKILL after three seconds). Never 0, which would be every process in the group.
pub fn kill_tree(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    imp::kill_tree(pid);
    true
}

#[cfg(unix)]
mod imp {
    pub fn kill_tree(pid: u32) {
        let g = -(pid as i32);
        unsafe {
            if libc::kill(g, libc::SIGTERM) != 0 {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            unsafe {
                libc::kill(g, libc::SIGKILL);
            }
        });
    }
    pub fn own_group(c: &mut std::process::Command) {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
}

#[cfg(windows)]
mod imp {
    pub fn kill_tree(pid: u32) {
        let mut c = std::process::Command::new("taskkill");
        c.args(["/pid", &pid.to_string(), "/T", "/F"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        if let Ok(mut k) = c.spawn() {
            std::thread::spawn(move || {
                let _ = k.wait();
            });
        }
    }
    pub fn own_group(_c: &mut std::process::Command) {}
}

#[cfg(not(any(unix, windows)))]
mod imp {
    pub fn kill_tree(pid: u32) {
        crate::forge_run::end(pid);
    }
    pub fn own_group(_c: &mut std::process::Command) {}
}

/// hideHeaders: header values that are keys show as [hidden] (they still pass through to the server).
pub fn hide_headers(h: &[(String, String)]) -> Value {
    static KEYISH: OnceLock<Regex> = OnceLock::new();
    let k = re(&KEYISH, r"(?i)auth|token|key|cookie|secret");
    Value::Object(h.iter().map(|(n, v)| (n.clone(), json!(if k.is_match(n) { "[hidden]" } else { v.as_str() }))).collect())
}

/// JSON.stringify(JSON.parse(s), null, 1), or the text as it is.
pub(crate) fn pretty(s: &str) -> String {
    fn put(v: &Value, depth: usize, out: &mut String) {
        let pad = |d: usize| " ".repeat(d);
        match v {
            Value::Array(a) if !a.is_empty() => {
                out.push_str("[\n");
                for (i, x) in a.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    put(x, depth + 1, out);
                    out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push(']');
            }
            Value::Object(o) if !o.is_empty() => {
                out.push_str("{\n");
                for (i, (k, x)) in o.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    out.push_str(&Value::String(k.clone()).to_string());
                    out.push_str(": ");
                    put(x, depth + 1, out);
                    out.push_str(if i + 1 < o.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push('}');
            }
            x => out.push_str(&x.to_string()),
        }
    }
    match serde_json::from_str::<Value>(s) {
        Ok(v) => {
            let mut out = String::new();
            put(&v, 0, &mut out);
            out
        }
        Err(_) => s.to_string(),
    }
}

/// cut: a long text, with how much more is in the traffic log.
pub(crate) fn cut(s: &str) -> String {
    let n = s.encode_utf16().count();
    if n > MAX_TEXT {
        format!("{}\n\u{2026} {} KB more in the traffic log", js::slice(s, MAX_TEXT), ((n - MAX_TEXT) as f64 / 1024.0).round())
    } else {
        s.to_string()
    }
}

/// hidePaths: paths shown to another device (the phone) are only their last part. A Windows drive path keeps going
/// past spaces up to its last \ or /, so no inner folder shows.
pub fn hide_paths(t: &str) -> String {
    static WIN: OnceLock<Regex> = OnceLock::new();
    static NIX: OnceLock<Regex> = OnceLock::new();
    let a = re(&WIN, r#"[A-Za-z]:\\(?:[^"'<>|\r\n\\/]*[\\/])*([^\s"'<>|\\/]*)"#).replace_all(t, "\u{2026}/${1}");
    re(&NIX, r#"/(?:[^\s"'<>|]+/)+([^\s"'<>|\\/]*)"#).replace_all(&a, "\u{2026}/${1}").into_owned()
}

pub const HELP: [&str; 17] = [
    "Server side. Commands:",
    "  load <brain> [--ctx 8192] [--unload]   load a brain here (--unload: unload Bob's brain from the card first)",
    "  unload                                 stop the brain loaded here",
    "  target <https link> | target off       send the relay to a server somewhere else, like a rented card's brain",
    "  health | props | slots | models        ask the server, through the relay",
    "  get <path>   post <path> <json>        any request, through the relay",
    "  hold on | hold off                     hold each request from a tool, to read, fix or drop it first",
    "  pods                                   list the Forge's rented cards (forge --status)",
    "  kill <podId>                           delete that one rented card (forge --kill <podId>)",
    "  watch | watch <number> | watch off     follow another log from the model-lab out folder",
    "  node <script.mjs> [words\u{2026}]             a model-lab script; {url} is the server loaded here (through the relay)",
    "  python <script.py> [words\u{2026}]            the same, for Python",
    "  forge --status | --places | --kill <podId>",
    "  stop                                   stop the running command and everything it started (never a rental)",
    "  status | clear | help",
    "While a command runs, what you type goes to it, as if typed in its window. Untick \"to the command\" to talk to the server.",
    "",
];

fn help_lines() -> &'static [&'static str] {
    &HELP[..16]
}

// ---------------------------------------------------------------- Set up: how the Chat asks the model

/// Every number's default, lowest and highest; anything else is put back to its default.
pub const SETUP: [(&str, f64, f64, f64); 8] = [
    ("temperature", 0.7, 0.0, 2.0),
    ("top_p", 0.95, 0.0, 1.0),
    ("top_k", 40.0, 0.0, 200.0),
    ("min_p", 0.05, 0.0, 1.0),
    ("repeat_penalty", 1.0, 1.0, 2.0),
    ("max_tokens", 2048.0, 16.0, 32768.0),
    ("seed", -1.0, -1.0, 2147483647.0),
    ("ctx", 8192.0, 512.0, 262144.0),
];
const SETUP_TICKS: [(&str, bool); 5] = [("think", false), ("showThink", true), ("stream", true), ("toolReplies", true), ("cpuOk", true)];
const SETUP_TOOLS: [&str; 3] = ["none", "practice", "bob"];
const WHOLE: [&str; 4] = ["top_k", "max_tokens", "seed", "ctx"];

fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `a ?? b`: a, unless it is missing or null.
fn nn<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    a.filter(|v| !v.is_null()).or(b.filter(|v| !v.is_null()))
}

/// cleanSetup: x over base, every number in its range.
pub fn clean_setup(x: &Value, base: &Value) -> Value {
    let mut out = Map::new();
    for (k, d, lo, hi) in SETUP {
        let v = match nn(x.get(k), base.get(k)) {
            Some(v) => js::number(Some(v)),
            None => d,
        };
        let v = if v.is_finite() { (if WHOLE.contains(&k) { js_round(v) } else { js_round(v * 100.0) / 100.0 }).clamp(lo, hi) } else { d };
        out.insert(k.into(), js::num(v));
    }
    for (k, d) in SETUP_TICKS {
        let v = x.get(k).and_then(Value::as_bool).or_else(|| base.get(k).and_then(Value::as_bool)).unwrap_or(d);
        out.insert(k.into(), json!(v));
    }
    let t = nn(x.get("tools"), base.get("tools")).and_then(Value::as_str).filter(|t| SETUP_TOOLS.contains(t)).unwrap_or("none");
    out.insert("tools".into(), json!(t));
    let sys = nn(x.get("system"), base.get("system")).map(|v| js::string(Some(v))).unwrap_or_default();
    out.insert("system".into(), json!(js::slice(&sys, 8000)));
    Value::Object(out)
}

/// chatBody: the chat request from Set up and the chat so far.
pub fn chat_body(setup: &Value, messages: &[Value], tools: &[Value]) -> Value {
    let s = clean_setup(setup, &json!({}));
    let mut msgs = vec![];
    if s["system"].as_str().is_some_and(|x| !x.is_empty()) {
        msgs.push(json!({ "role": "system", "content": s["system"] }));
    }
    msgs.extend(messages.iter().cloned());
    let mut b = json!({
        "messages": msgs, "stream": s["stream"], "max_tokens": s["max_tokens"], "temperature": s["temperature"], "top_p": s["top_p"],
        "top_k": s["top_k"], "min_p": s["min_p"], "repeat_penalty": s["repeat_penalty"],
    });
    if s["seed"].as_f64().unwrap_or(-1.0) >= 0.0 {
        b["seed"] = s["seed"].clone();
    }
    if !tools.is_empty() {
        b["tools"] = json!(tools);
    }
    b["chat_template_kwargs"] = json!({ "enable_thinking": s["think"] });
    b
}

/// lab-test.js TOOLS: the Lab test's four practice tools.
pub fn practice_tools() -> Value {
    json!([
        { "type": "function", "function": { "name": "get_weather", "description": "The weather now or the forecast for a city.", "parameters": { "type": "object", "properties": { "city": { "type": "string" }, "when": { "type": "string" } }, "required": ["city"] } } },
        { "type": "function", "function": { "name": "make_picture", "description": "Make a picture from a description.", "parameters": { "type": "object", "properties": { "prompt": { "type": "string" } }, "required": ["prompt"] } } },
        { "type": "function", "function": { "name": "set_reminder", "description": "Remind the user about something at a time.", "parameters": { "type": "object", "properties": { "when": { "type": "string" }, "text": { "type": "string" } }, "required": ["when", "text"] } } },
        { "type": "function", "function": { "name": "search_files", "description": "Search the user's files by words in their name or contents.", "parameters": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] } } }
    ])
}

// ---------------------------------------------------------------- the console's memory

/// One line on the record: { seq, ch, text, nl (ends its line), kind (cmd|note|error|sent|back|think|you) }.
#[derive(Clone)]
pub(crate) struct Entry {
    pub seq: u64,
    pub ch: &'static str,
    pub text: String,
    pub nl: bool,
    pub kind: &'static str,
}

/// Text from a process or a log, split into lines; a part line (a question waiting for an answer) shows after half a
/// second with no more text.
#[derive(Default)]
pub(crate) struct Feed {
    part: String,
    since: Option<Instant>,
}

/// A model server loaded here.
pub(crate) struct Loaded {
    pub brain: String,
    pub place: &'static str,
    pub ctx: u64,
    pub engine: String,
    pub url: String,
    child: Option<Child>,
}

impl Loaded {
    fn stop(&mut self) {
        if let Some(c) = self.child.as_mut() {
            crate::lab_run::stop_child(c, Duration::from_secs(5));
        }
    }
}

pub(crate) struct Loading {
    brain: String,
    stop: Arc<AtomicBool>,
}

/// The command running now: what it was typed as, its process, and its input for what's typed next.
pub(crate) struct Job {
    label: String,
    pid: u32,
    stdin: Option<ChildStdin>,
    at: f64,
    stopped: Arc<AtomicBool>,
    id: u64,
}

/// The Chat's reply being written.
pub(crate) struct Answering {
    pub text: String,
    pub calls: Vec<Value>,
    pub abort: Arc<AtomicBool>,
    /// The talk turn it is written into.
    pub turn: u64,
}

/// A request held by "Hold each request".
pub(crate) struct Pending {
    pub id: u64,
    pub method: String,
    pub url: String,
    pub body: String,
    /// Set by Send or Drop: (send, the body as fixed).
    pub decided: Option<(bool, Option<String>)>,
}

pub(crate) struct Relay {
    pub url: String,
    pub port: u16,
    pub stop: Arc<AtomicBool>,
}

/// One followed log file: how far it was read, and its part line.
struct Follow {
    at: u64,
    feed: Feed,
    kind: &'static str,
}

/// A rented GPU from the last "Look for rented cards" (lab_console_rent.rs).
#[derive(Clone, Debug)]
pub(crate) struct Looked {
    pub at: f64,
    pub pods: Vec<Value>,
}

#[derive(Default)]
pub(crate) struct St {
    pub entries: VecDeque<Entry>,
    pub seq: u64,
    pub req_seq: u64,
    pub server: Option<Loaded>,
    pub loading: Option<Loading>,
    pub target: String,
    pub bob_target: bool,
    pub relay: Option<Relay>,
    pub job: Option<Job>,
    job_seq: u64,
    pub reply: Option<Answering>,
    pub hold: bool,
    pub pending: BTreeMap<u64, Pending>,
    pub chat: Vec<Value>,
    pub talk: Vec<Value>,
    pub talk_rev: u64,
    pub to_job: bool,
    pub setup: Value,
    files: HashMap<PathBuf, Follow>,
    watch: String,
    history_server: Vec<String>,
    history_chat: Vec<String>,
    disk: String,
    disk_at: Option<Instant>,
    job_log: Option<(String, String, String, Instant)>,
    job_step: Option<(String, String, String)>,
    pub look: Option<Looked>,
}

/// The Forge console of one Lab.
pub struct Console {
    pub(crate) st: Mutex<St>,
    /// Woken when a held request is decided.
    pub(crate) decided: Condvar,
    /// <lab>/console: the day's record, the traffic log, Set up and the buttons.
    pub(crate) dir: PathBuf,
    /// The chat desk, for "Use Bob's brain" (held weakly: the desk holds the Lab that holds this console).
    agent: Weak<OnceLock<crate::agent::live::Desk>>,
    me: Weak<Console>,
}

fn now() -> f64 {
    js::now_ms()
}

fn day(ms: f64) -> String {
    js::slice(&js::iso_time(ms), 10)
}

impl Console {
    pub fn new(b: &Brain) -> Arc<Console> {
        let dir = lab_dir(&b.cfg()).join("console");
        let setup = clean_setup(&js::read_json(&dir.join("setup.json")).unwrap_or(json!({})), &json!({}));
        Arc::new_cyclic(|me| Console {
            st: Mutex::new(St { setup, to_job: true, ..Default::default() }),
            decided: Condvar::new(),
            dir,
            agent: Arc::downgrade(&b.agent),
            me: me.clone(),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn arc(&self) -> Arc<Console> {
        self.me.upgrade().expect("a console in use is held")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    // ---- the record ----

    /// push: one entry, scrubbed, and on the day's record on disk.
    pub fn push(&self, ch: &'static str, text: &str, nl: bool, kind: &'static str) {
        let mut st = self.lock();
        Self::push_in(&self.dir, &mut st, ch, text, nl, kind);
    }

    pub(crate) fn push_in(dir: &Path, st: &mut St, ch: &'static str, text: &str, nl: bool, kind: &'static str) {
        let t = js::slice(&scrub(text), MAX_TEXT);
        if t.is_empty() && !nl {
            return;
        }
        st.seq += 1;
        st.entries.push_back(Entry { seq: st.seq, ch, text: t.clone(), nl, kind });
        while st.entries.len() > MAX_ENTRIES {
            st.entries.pop_front();
        }
        st.disk.push_str(&format!("{ch}{}\t{t}{}", if kind.is_empty() { String::new() } else { format!("/{kind}") }, if nl { "\n" } else { "" }));
        // Written a second at a time: a reply streams in many small pieces.
        match st.disk_at {
            Some(t0) if t0.elapsed() < Duration::from_secs(1) => {}
            Some(_) => Self::flush_in(dir, st),
            None => st.disk_at = Some(Instant::now()),
        }
    }

    fn flush_in(dir: &Path, st: &mut St) {
        st.disk_at = None;
        if st.disk.is_empty() {
            return;
        }
        let text = std::mem::take(&mut st.disk);
        let _ = std::fs::create_dir_all(dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("console-{}.log", day(now())))) {
            let _ = f.write_all(text.as_bytes());
        }
    }

    pub fn flush(&self) {
        let mut st = self.lock();
        Self::flush_in(&self.dir, &mut st);
    }

    /// The traffic log: every request and reply, scrubbed, one JSON line each.
    pub(crate) fn traffic_log(&self, mut rec: Map<String, Value>) {
        let body = rec.get("body").map(|b| scrub(&js::string_or_empty(Some(b)))).unwrap_or_default();
        let mut o = Map::new();
        o.insert("at".into(), json!(js::iso_time(now())));
        o.append(&mut rec);
        o.insert("body".into(), json!(body));
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(format!("traffic-{}.jsonl", day(now())))) {
            let _ = writeln!(f, "{}", Value::Object(o));
        }
    }

    /// The feeder's data: whole lines out, the part kept.
    pub(crate) fn feed_in(dir: &Path, st: &mut St, feed: &mut Feed, kind: &str, ch: &'static str, d: &str) {
        let s = format!("{}{}", feed.part, d.replace("\r\n", "\n").replace('\r', "\n"));
        let mut lines: Vec<&str> = s.split('\n').collect();
        feed.part = lines.pop().unwrap_or("").to_string();
        for l in lines {
            let c = if ch.is_empty() { channel_of(l, kind) } else { ch };
            Self::push_in(dir, st, c, l, true, "");
        }
        feed.since = if feed.part.is_empty() { None } else { Some(Instant::now()) };
    }

    /// The feeder's part line, shown when it has waited half a second (or at the end, as a whole line).
    pub(crate) fn feed_part(dir: &Path, st: &mut St, feed: &mut Feed, kind: &str, ch: &'static str, end: bool) {
        if feed.part.is_empty() || !(end || feed.since.is_some_and(|t| t.elapsed() >= Duration::from_millis(500))) {
            return;
        }
        let p = std::mem::take(&mut feed.part);
        let c = if ch.is_empty() { channel_of(&p, kind) } else { ch };
        Self::push_in(dir, st, c, &p, end, "");
        feed.since = None;
    }

    /// A process's output, read on its own threads into the record (lines as they come, a waiting question after
    /// half a second).
    fn pipe(&self, out: Option<impl Read + Send + 'static>, err: Option<impl Read + Send + 'static>, kind: &'static str, ch: &'static str) -> std::thread::JoinHandle<()> {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let read = |r: Option<Box<dyn Read + Send>>, tx: std::sync::mpsc::Sender<Vec<u8>>| {
            std::thread::spawn(move || {
                let Some(mut r) = r else { return };
                let mut buf = [0u8; 8192];
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })
        };
        let a = read(out.map(|o| Box::new(o) as Box<dyn Read + Send>), tx.clone());
        let e = read(err.map(|o| Box::new(o) as Box<dyn Read + Send>), tx);
        let me = self.arc();
        std::thread::spawn(move || {
            let mut feed = Feed::default();
            let mut pending: Vec<u8> = vec![];
            loop {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(bytes) => {
                        pending.extend(bytes);
                        // Only whole UTF-8 letters: a letter cut between two reads waits for its rest.
                        let good = match std::str::from_utf8(&pending) {
                            Ok(_) => pending.len(),
                            Err(e) if e.error_len().is_none() => e.valid_up_to(),
                            Err(_) => pending.len(),
                        };
                        let text = String::from_utf8_lossy(&pending[..good]).into_owned();
                        pending.drain(..good);
                        let mut st = me.lock();
                        Self::feed_in(&me.dir, &mut st, &mut feed, kind, ch, &text);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let mut st = me.lock();
                        Self::feed_part(&me.dir, &mut st, &mut feed, kind, ch, false);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            let _ = a.join();
            let _ = e.join();
            let mut st = me.lock();
            if !pending.is_empty() {
                let text = String::from_utf8_lossy(&pending).into_owned();
                Self::feed_in(&me.dir, &mut st, &mut feed, kind, ch, &text);
            }
            Self::feed_part(&me.dir, &mut st, &mut feed, kind, ch, true);
        })
    }

    // ---- the chat's turns: { n, who: you | brain | tool | note | error, text, think, calls, to, live } ----

    pub(crate) fn say_in(st: &mut St, who: &str, text: &str, to: &str, live: bool) -> u64 {
        let n = st.talk.last().and_then(|t| t["n"].as_u64()).unwrap_or(0) + 1;
        st.talk.push(json!({ "n": n, "who": who, "text": text, "think": "", "calls": [], "to": to, "live": live }));
        if st.talk.len() > 300 {
            st.talk.remove(0);
        }
        st.talk_rev += 1;
        n
    }

    pub fn say(&self, who: &str, text: &str) {
        Self::say_in(&mut self.lock(), who, text, "", false);
    }

    pub(crate) fn turn<'a>(st: &'a mut St, n: u64) -> Option<&'a mut Value> {
        st.talk.iter_mut().find(|t| t["n"].as_u64() == Some(n))
    }

    /// waitingCalls: tool calls from the Chat's last reply that still want an answer typed for them.
    pub(crate) fn waiting_calls(st: &St) -> Vec<Value> {
        match st.talk.iter().rev().find(|x| x["who"] == "brain" && x["to"].as_str().unwrap_or("").is_empty()) {
            Some(t) if t["live"] != json!(true) => t["calls"].as_array().map(|c| c.iter().filter(|c| c.get("answer").is_none()).cloned().collect()).unwrap_or_default(),
            _ => vec![],
        }
    }

    pub fn new_chat(&self) -> Value {
        self.stop_reply();
        let mut st = self.lock();
        st.chat.clear();
        st.talk.clear();
        st.talk_rev += 1;
        json!({ "ok": true })
    }

    pub fn clear(&self) -> Value {
        self.lock().entries.clear();
        json!({ "cleared": true })
    }

    pub fn save_setup(&self, x: &Value) -> Value {
        let mut st = self.lock();
        st.setup = clean_setup(x, &st.setup);
        let _ = crate::forge::write_json(&self.dir.join("setup.json"), &st.setup);
        json!({ "setup": st.setup })
    }

    pub fn setup(&self) -> Value {
        self.lock().setup.clone()
    }

    // ---- buttons: saved commands, each checked like a typed one ----

    pub fn buttons_file(&self) -> PathBuf {
        self.dir.join("buttons.json")
    }

    pub fn buttons(&self) -> Vec<Value> {
        js::read_json(&self.buttons_file()).and_then(|j| j.as_array().cloned()).map(|a| a.into_iter().take(MAX_BUTTONS).collect()).unwrap_or_default()
    }

    pub fn add_button(&self, x: &Value) -> Result<Value, String> {
        let label: String = js::trim(&js::string_or_empty(x.get("label")).replace(['\r', '\n'], " ")).chars().take(30).collect();
        let side = if ["chat", "model"].contains(&x.get("side").and_then(Value::as_str).unwrap_or("tool")) { "chat" } else { "server" };
        let line = js::trim(&js::string_or_empty(x.get("line"))).to_string();
        if label.is_empty() {
            return Err("Give the button a name.".into());
        }
        parse_line(&line)?;
        if line.is_empty() {
            return Err("Type the command the button runs.".into());
        }
        let mut list = self.buttons();
        if list.len() >= MAX_BUTTONS {
            return Err(format!("{MAX_BUTTONS} buttons at most."));
        }
        list.push(json!({ "label": label, "side": side, "line": line }));
        crate::forge::write_json(&self.buttons_file(), &json!(list)).map_err(|e| e.to_string())?;
        Ok(json!({ "buttons": list }))
    }

    pub fn remove_button(&self, i: usize) -> Result<Value, String> {
        let mut list = self.buttons();
        if i >= list.len() {
            return Err("There's no such button.".into());
        }
        list.remove(i);
        crate::forge::write_json(&self.buttons_file(), &json!(list)).map_err(|e| e.to_string())?;
        Ok(json!({ "buttons": list }))
    }

    // ---- where the Chat and tools go ----

    /// bobBrain: the model the chat has loaded now, on this computer.
    pub fn bob_brain(&self) -> (String, String, String) {
        let none = "Bob has no brain loaded right now. Say anything to him in the chat, then come back.";
        let Some(desk) = self.agent.upgrade().and_then(|a| a.get().map(|d| d.link())) else { return (String::new(), String::new(), none.into()) };
        let Some((name, _)) = desk.current() else { return (String::new(), String::new(), none.into()) };
        let port = desk.port();
        if port == 0 {
            return (String::new(), String::new(), "Bob's brain runs on another engine, which the console can't reach.".into());
        }
        (format!("http://127.0.0.1:{port}"), js::slice(&name, 80), String::new())
    }

    /// door: the rented GPU's address on this computer, while its door script runs.
    pub fn door_file(&self) -> PathBuf {
        self.dir.join("rental-door.json")
    }

    pub fn door(&self) -> Option<(String, String)> {
        static LOCAL: OnceLock<Regex> = OnceLock::new();
        let d = js::read_json(&self.door_file())?;
        let url = js::string_or_empty(get(&d, "url"));
        let pid = js::number(get(&d, "pid"));
        if !re(&LOCAL, r"^http://127\.0\.0\.1:\d{2,5}$").is_match(&url) || !(pid > 0.0) {
            return None;
        }
        if !(pid < u32::MAX as f64 && crate::forge_run::alive(pid as u32)) {
            let _ = std::fs::remove_file(self.door_file());
            return None;
        }
        let name = js::or(get(&d, "name"), &json!("the brain")).clone();
        Some((url, js::slice(&js::string_or_empty(Some(&name)).chars().take(60).collect::<String>(), 60)))
    }

    /// targetUrl: where the relay sends a request now.
    pub fn target_url(&self) -> String {
        let (target, bob, server) = {
            let st = self.lock();
            (st.target.clone(), st.bob_target, st.server.as_ref().map(|s| s.url.clone()))
        };
        if !target.is_empty() {
            return target;
        }
        if bob {
            let u = self.bob_brain().0;
            if !u.is_empty() {
                return u;
            }
        }
        if let Some(u) = server {
            return u;
        }
        self.door().map(|d| d.0).unwrap_or_default()
    }

    // ---- stopping ----

    /// stop: the running command and everything it started.
    pub fn stop(&self) -> Value {
        let st = self.lock();
        let Some(j) = st.job.as_ref() else { return json!({ "stopped": false }) };
        j.stopped.store(true, Ordering::SeqCst);
        kill_tree(j.pid);
        json!({ "stopped": true })
    }

    pub fn stop_reply(&self) -> Value {
        let mut st = self.lock();
        let Some(r) = st.reply.as_ref() else { return json!({ "stopped": false }) };
        r.abort.store(true, Ordering::SeqCst);
        let n = r.turn;
        if let Some(t) = Self::turn(&mut st, n) {
            t["live"] = json!(false);
            let had = !t["text"].as_str().unwrap_or("").is_empty();
            let more = if had { " (stopped)" } else { "(stopped)" };
            t["text"] = json!(format!("{}{more}", t["text"].as_str().unwrap_or("")));
        }
        st.talk_rev += 1;
        json!({ "stopped": true })
    }

    pub fn unload(&self) -> Value {
        let mut st = self.lock();
        if let Some(l) = st.loading.as_ref() {
            l.stop.store(true, Ordering::SeqCst);
            Self::push_in(&self.dir, &mut st, "server", "Loading stopped.", true, "note");
            return json!({ "stopped": true });
        }
        let Some(mut s) = st.server.take() else {
            Self::push_in(&self.dir, &mut st, "server", "Nothing is loaded here.", true, "note");
            return json!({ "stopped": false });
        };
        drop(st);
        s.stop();
        self.push("server", &format!("{} unloaded.", s.brain), true, "note");
        json!({ "stopped": true })
    }

    /// stopAll: everything the console started, when the Lab goes.
    pub fn stop_all(&self) {
        self.stop();
        self.stop_reply();
        self.unload();
        let _ = std::fs::remove_file(self.door_file());
        let mut st = self.lock();
        for p in st.pending.values_mut() {
            p.decided = Some((false, None));
        }
        self.decided.notify_all();
        Self::flush_in(&self.dir, &mut st);
        if let Some(r) = st.relay.take() {
            r.stop.store(true, Ordering::SeqCst);
            let _ = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], r.port).into(), Duration::from_millis(200));
        }
    }

    pub fn must(&self, b: &Brain) -> Result<(), String> {
        if allowed(b) {
            Ok(())
        } else {
            Err("Running things from the console is off. Turn on \"Let the Lab run commands here\" first.".into())
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        let st = self.st.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = st.relay.take() {
            r.stop.store(true, Ordering::SeqCst);
        }
        if let Some(j) = st.job.as_ref() {
            kill_tree(j.pid);
        }
        if let Some(s) = st.server.as_mut() {
            s.stop();
        }
    }
}

/// "Let the Lab run commands here".
pub fn allowed(b: &Brain) -> bool {
    b.cfg().get("labConsole") == Some(&json!(true))
}

// ---------------------------------------------------------------- what runs from the console (needs the Brain)

fn note(c: &Console, t: &str) {
    c.push("server", t, true, "note");
}

/// send: one line from either side. side: server (the terminal: server commands and scripts) or chat. Older buttons
/// say tool or model.
pub fn send(b: &Brain, c: &Console, side: &str, text: &str) -> Result<Value, String> {
    let chat = side == "chat" || side == "model";
    let line = text.trim_end_matches(['\r', '\n']).to_string();
    {
        let mut st = c.lock();
        let h = if chat { &mut st.history_chat } else { &mut st.history_server };
        if !line.trim().is_empty() && h.last() != Some(&line) {
            h.push(line.clone());
            if h.len() > 100 {
                h.remove(0);
            }
        }
    }
    if chat {
        return model_say(b, c, &line);
    }
    let (job, to_job) = {
        let st = c.lock();
        (st.job.is_some(), st.to_job)
    };
    if job && (to_job || side == "tool") {
        return tool_command(b, c, &line);
    }
    server_command(b, c, &line)
}

fn server_command(b: &Brain, c: &Console, line: &str) -> Result<Value, String> {
    let w = parse_line(line)?;
    let verb = w.first().map(String::as_str).unwrap_or("");
    let rest = if w.is_empty() { &[][..] } else { &w[1..] };
    if ["node", "python", "forge", "stop"].contains(&verb) {
        return tool_command(b, c, line);
    }
    c.push("server", &format!("> {line}"), true, "cmd");
    match verb {
        "" => return Ok(json!({ "ok": true })),
        "help" => {
            for l in help_lines() {
                note(c, l);
            }
            return Ok(json!({ "ok": true }));
        }
        "clear" => return Ok(c.clear()),
        "status" => {
            status(b, c);
            return Ok(json!({ "ok": true }));
        }
        "watch" => return watch_cmd(b, c, rest.first().map(String::as_str)),
        _ => {}
    }
    c.must(b)?;
    match verb {
        "load" => load(b, c, rest, "", true),
        "unload" => Ok(c.unload()),
        "hold" => {
            let on = rest.first().map(String::as_str) != Some("off");
            set_hold(c, on);
            note(c, if on { "Holding each request from a tool: read it, fix it, then Send or Drop." } else { "Requests go straight through." });
            Ok(json!({ "hold": on }))
        }
        "target" => {
            static HTTPS: OnceLock<Regex> = OnceLock::new();
            static LOCAL: OnceLock<Regex> = OnceLock::new();
            let u = rest.first().cloned().unwrap_or_default();
            if u == "off" || u.is_empty() {
                let up = {
                    let mut st = c.lock();
                    st.target.clear();
                    st.server.is_some()
                };
                note(c, if up { "The relay goes to the brain loaded here." } else { "The relay has no server now." });
                return Ok(json!({ "ok": true }));
            }
            if !re(&HTTPS, r#"^https://[A-Za-z0-9_.-]+(:\d+)?(/[^\s"'<>]*)?$"#).is_match(&u) && !re(&LOCAL, r#"^http://(127\.0\.0\.1|localhost)(:\d+)?(/[^\s"'<>]*)?$"#).is_match(&u) {
                return Err("A target is an https link, or http on this computer (127.0.0.1).".into());
            }
            {
                let mut st = c.lock();
                st.target = u.trim_end_matches('/').to_string();
                st.bob_target = false;
            }
            let relay = crate::lab_console_relay::start(c)?;
            let t = c.lock().target.clone();
            note(c, &format!("The relay now goes to {t}. Tools use {relay}."));
            Ok(json!({ "ok": true }))
        }
        "health" => crate::lab_console_relay::ask(c, "GET", "/health", None),
        "props" => crate::lab_console_relay::ask(c, "GET", "/props", None),
        "slots" => crate::lab_console_relay::ask(c, "GET", "/slots", None),
        "models" => crate::lab_console_relay::ask(c, "GET", "/v1/models", None),
        "get" | "post" => {
            static PATH: OnceLock<Regex> = OnceLock::new();
            let p = rest.first().cloned().unwrap_or_default();
            if !re(&PATH, r"^/\S*$").is_match(&p) {
                return Err(if verb == "get" { "get /path, like get /props." } else { "post /path {json}, like post /tokenize {\"content\":\"hello\"}." }.into());
            }
            if verb == "get" {
                return crate::lab_console_relay::ask(c, "GET", &p, None);
            }
            let body = rest[1..].join(" ");
            let body = if body.is_empty() { "{}".to_string() } else { body };
            if serde_json::from_str::<Value>(&body).is_err() {
                return Err("That body isn't readable JSON.".into());
            }
            crate::lab_console_relay::ask(c, "POST", &p, Some(body))
        }
        "pods" => run_command(b, c, &["forge".into(), "--status".into()], None),
        "kill" => {
            let Some(pod) = rest.first() else { return Err("Name the pod: kill <podId>. \"pods\" lists them.".into()) };
            run_command(b, c, &["forge".into(), "--kill".into(), pod.clone()], None)
        }
        v => Err(format!("\"{v}\" isn't a command here. Type help: server commands, and node, python or forge.")),
    }
}

/// hold on / off: off sends every request that was held.
pub fn set_hold(c: &Console, on: bool) {
    let mut st = c.lock();
    st.hold = on;
    if !on {
        for p in st.pending.values_mut() {
            if p.decided.is_none() {
                p.decided = Some((true, None));
            }
        }
        c.decided.notify_all();
    }
}

fn status(b: &Brain, c: &Console) {
    let v = view(b, c, u64::MAX, false, None);
    let s = &v["server"];
    note(c, &match s["state"].as_str() {
        Some("up") => format!("Loaded here: {} on the {}, {} context.", js::string(s.get("brain")), js::string(s.get("where")), js::string(s.get("ctx"))),
        Some("loading") => format!("Loading {}\u{2026}", js::string(s.get("brain"))),
        _ => "No brain is loaded here.".into(),
    });
    let (relay, target, server, hold, job) = {
        let st = c.lock();
        (st.relay.as_ref().map(|r| r.url.clone()), st.target.clone(), st.server.as_ref().map(|s| s.url.clone()), st.hold, st.job.as_ref().map(|j| j.label.clone()))
    };
    let to = if !target.is_empty() { target } else { server.unwrap_or_else(|| "nothing yet".into()) };
    note(c, &format!("Relay: {}{}.", relay.map(|r| format!("{r} \u{2192} {to}")).unwrap_or_else(|| "not started".into()), if hold { ", holding each request" } else { "" }));
    note(c, &job.map(|l| format!("Running: {l}")).unwrap_or_else(|| "No command is running.".into()));
    if let Some(r) = v.get("rental").filter(|r| !r.is_null()) {
        note(c, &format!("Forge run {} on a rented card, caps {} hours or ${}.", js::string(r.get("plan")), js::string(r.get("hours")), js::string(r.get("dollars"))));
    }
}

/// Logs under model-lab/out written in the last half hour, newest first, for "watch".
fn active_logs(b: &Brain) -> Vec<(PathBuf, f64)> {
    let dir = forge_dir(&b.cfg(), &b.machine);
    if dir.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    fn walk(d: &Path, depth: u32, out: &mut Vec<(PathBuf, f64)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let f = e.path();
            let Ok(t) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_lowercase();
            if t.is_dir() && depth > 0 {
                walk(&f, depth - 1, out);
            } else if t.is_file() && (name.ends_with(".log") || name.ends_with(".txt")) {
                if let Some(m) = mtime(&f) {
                    if now() - m < 30.0 * 60e3 {
                        out.push((f, m));
                    }
                }
            }
        }
    }
    walk(&Path::new(&dir).join("out"), 3, &mut out);
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(20);
    out
}

pub(crate) fn mtime(f: &Path) -> Option<f64> {
    let m = std::fs::metadata(f).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64)
}

fn base_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn watch_cmd(b: &Brain, c: &Console, arg: Option<&str>) -> Result<Value, String> {
    let logs = active_logs(b);
    if arg == Some("off") {
        c.lock().watch.clear();
        note(c, "Not following another log.");
        return Ok(json!({ "ok": true }));
    }
    let Some(arg) = arg else {
        if logs.is_empty() {
            note(c, "No log in the model-lab out folder changed in the last half hour.");
        }
        for (i, (f, m)) in logs.iter().enumerate() {
            note(c, &format!("  {}  {}  ({} min ago)", i + 1, base_name(f), js_round((now() - m) / 60e3)));
        }
        return Ok(json!({ "logs": logs.len() }));
    };
    let n = js::str_number(arg);
    let pick = (if n.is_finite() && n >= 1.0 && n.fract() == 0.0 { logs.get(n as usize - 1) } else { None }).or_else(|| logs.iter().find(|(f, _)| base_name(f) == arg));
    let Some((f, _)) = pick else { return Err("No such log. Type watch to list them.".into()) };
    {
        let mut st = c.lock();
        st.watch = js::ps(f);
        st.files.remove(f);
    }
    follow(b, c);
    Ok(json!({ "ok": true }))
}

// ---- a model loaded here ----

/// The engine a load uses: '' = the one the Lab's jobs use, brainengine, llamacpp (Settings > Engines has them).
fn engine_exe(b: &Brain, engine: &str) -> (PathBuf, bool) {
    let cfg = b.cfg();
    if engine.is_empty() {
        let t = crate::lab_view::tool(&cfg, &b.machine, "llama-server");
        return (t.path, t.found);
    }
    let mut c2 = cfg.clone();
    c2["labEngine"] = json!(engine);
    let n = if b.machine.platform == "win32" { "llama-server.exe" } else { "llama-server" };
    for d in crate::place::lab_engine_dirs(&c2) {
        let p = d.join(n);
        if p.is_file() {
            return (p, true);
        }
    }
    (PathBuf::new(), false)
}

const ENGINES: [(&str, &str); 3] = [("", "The one Bob's brains use"), ("brainengine", "Brain Engine"), ("llamacpp", "Plain llama.cpp")];

pub fn engines(b: &Brain) -> Value {
    json!(ENGINES.iter().map(|(id, name)| json!({ "id": id, "name": name, "found": engine_exe(b, id).1 })).collect::<Vec<_>>())
}

fn brains(b: &Brain) -> Vec<Value> {
    crate::lab::lab_brains(&b.cfg(), &b.machine)
}

/// loadForm: the Load model locally window: the same as typing load, with the engine and the processor choice too.
pub fn load_form(b: &Brain, c: &Console, x: &Value) -> Result<Value, String> {
    let id = js::string_or_empty(x.get("brain"));
    let Some(m) = brains(b).into_iter().find(|m| js::string_or_empty(m.get("id")) == id && !id.is_empty()) else { return Err("Pick a brain.".into()) };
    let setup = c.setup();
    let ctx = nn(x.get("ctx"), setup.get("ctx")).cloned().unwrap_or(json!(8192));
    let cpu_ok = x.get("cpuOk") != Some(&json!(false)) && (x.get("cpuOk").is_some() || setup["cpuOk"] != json!(false));
    let s = c.save_setup(&json!({ "ctx": js::number(Some(&ctx)), "cpuOk": cpu_ok }));
    let engine = js::string_or_empty(x.get("engine"));
    let engine = if ["brainengine", "llamacpp"].contains(&engine.as_str()) { engine } else { String::new() };
    let mut words = vec![js::string_or_empty(m.get("id")), "--ctx".into(), js::string(s["setup"].get("ctx"))];
    if x.get("unload").is_some_and(|v| truthy(Some(v))) {
        words.push("--unload".into());
    }
    load(b, c, &words, &engine, s["setup"]["cpuOk"] != json!(false))
}

fn load(b: &Brain, c: &Console, words: &[String], engine: &str, cpu_ok: bool) -> Result<Value, String> {
    {
        let st = c.lock();
        if let Some(n) = st.server.as_ref().map(|s| s.brain.clone()).or_else(|| st.loading.as_ref().map(|l| l.brain.clone())) {
            return Err(format!("{n} is loaded. Type unload first."));
        }
    }
    let unload = words.iter().any(|w| w == "--unload");
    let ci = words.iter().position(|w| w == "--ctx");
    let ctx = match ci {
        Some(i) => js_round(js::number(words.get(i + 1).map(|w| json!(w)).as_ref())),
        None => 8192.0,
    };
    if !(512.0..=262144.0).contains(&ctx) {
        return Err("--ctx is a number from 512 to 262144.".into());
    }
    let name = js::trim(&words.iter().enumerate().filter(|(i, x)| !x.starts_with("--") && !(ci.is_some_and(|c| *i == c + 1))).map(|(_, x)| x.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
    let list = brains(b);
    let nm = |m: &Value| js::string_or_empty(m.get("name"));
    if name.is_empty() {
        note(c, &if list.is_empty() { "No brains here yet. Get one in Get models.".to_string() } else { format!("Brains here: {}", list.iter().map(nm).collect::<Vec<_>>().join(", ")) });
        return Ok(json!({ "ok": true }));
    }
    let m = list
        .iter()
        .find(|m| js::string_or_empty(m.get("id")).to_lowercase() == name)
        .or_else(|| list.iter().find(|m| nm(m).to_lowercase() == name))
        .or_else(|| list.iter().find(|m| nm(m).to_lowercase().contains(&name)))
        .cloned()
        .ok_or_else(|| format!("No brain here is called \"{name}\". Type load to list them."))?;
    if b.cfg().get("session") == Some(&json!("light")) {
        return Err("Gaming is on, so nothing loads on the card. Switch the session to Normal first.".into());
    }
    if let Some(pre) = crate::lab_run::card_check(b, unload) {
        let names: Vec<String> = pre["names"].as_array().map(|a| a.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default();
        return Err(format!("Bob's brain ({}) is on the card. Type load {} --unload to unload it first.", names.join(", "), nm(&m)));
    }
    let (exe, found) = engine_exe(b, engine);
    if !found {
        return Err(if engine.is_empty() { "There's no engine for the Lab yet. Get one in Settings, Engines." } else { "That engine isn't on this computer. Settings > Engines gets it." }.into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let brain = nm(&m);
    c.lock().loading = Some(Loading { brain: brain.clone(), stop: stop.clone() });
    note(c, &format!("Loading {brain} with {ctx} context\u{2026}"));
    let env = crate::lab_run::child_env(b);
    let started = serve(c, &exe, &js::string_or_empty(m.get("gguf")), m.get("mmproj").and_then(Value::as_str).unwrap_or(""), ctx as u64, cpu_ok, &env, &stop);
    let mut st = c.lock();
    st.loading = None;
    let (child, port, place) = started?;
    let ename = ENGINES.iter().find(|e| e.0 == engine).filter(|e| !e.0.is_empty()).map(|e| e.1.to_string()).unwrap_or_default();
    st.bob_target = false;
    st.server = Some(Loaded { brain: brain.clone(), place, ctx: ctx as u64, engine: ename, url: format!("http://127.0.0.1:{port}"), child: Some(child) });
    drop(st);
    let relay = crate::lab_console_relay::start(c)?;
    note(c, &format!("{brain} is ready on the {place}. Chat with it, and tools use {relay} ({{url}} in a command)."));
    Ok(json!({ "loaded": brain }))
}

/// lab-test.js startServer, with the engine's own lines in the Server panel: the card first (--fit on), then the
/// processor (-ngl 0) when that's allowed. Waits for /health while the engine runs.
#[allow(clippy::too_many_arguments)]
fn serve(c: &Console, exe: &Path, gguf: &str, mmproj: &str, ctx: u64, cpu_ok: bool, env: &[(String, String)], stop: &AtomicBool) -> Result<(Child, u16, &'static str), String> {
    let tries: &[[&str; 2]] = if cpu_ok { &[["--fit", "on"], ["-ngl", "0"]] } else { &[["--fit", "on"]] };
    for extra in tries {
        let port = crate::lab_run::free_port()?;
        let mut args: Vec<String> = vec!["-m".into(), gguf.into()];
        if !mmproj.is_empty() {
            args.extend(["--mmproj".into(), mmproj.into()]);
        }
        args.extend(["--host".into(), "127.0.0.1".into(), "--port".into(), port.to_string(), "-c".into(), ctx.to_string(), "--jinja".into(), "--no-webui".into()]);
        args.extend(extra.iter().map(|s| s.to_string()));
        c.push("server", &format!("$ llama-server {}", args.join(" ")), true, "cmd");
        let mut child = crate::lab_run::command(exe, &args, env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| crate::runner::spawn_words(&js::ps(exe), &e))?;
        c.pipe(child.stdout.take(), child.stderr.take(), "server", "server");
        let began = Instant::now();
        let mut up = false;
        while began.elapsed() < Duration::from_secs(600) {
            if stop.load(Ordering::SeqCst) {
                crate::lab_run::stop_child(&mut child, Duration::from_secs(5));
                return Err("Loading stopped.".into());
            }
            if !matches!(child.try_wait(), Ok(None)) {
                break;
            }
            if crate::engine::server::health(port, Duration::from_secs(2)) == Some(200) {
                up = true;
                break;
            }
            for _ in 0..10 {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if up {
            return Ok((child, port, if extra[0] == "-ngl" { "processor" } else { "card" }));
        }
        crate::lab_run::stop_child(&mut child, Duration::from_secs(5));
    }
    Err("The brain didn't start in the Lab test. The Server panel shows what llama-server said.".into())
}

/// useBob: the Chat and tools go to the model the chat has loaded now. Nothing is loaded or unloaded by choosing it.
pub fn use_bob(b: &Brain, c: &Console, on: bool) -> Result<Value, String> {
    if !on {
        c.lock().bob_target = false;
        note(c, "The Chat and tools no longer use Bob's brain.");
        return Ok(json!({ "bob": false }));
    }
    c.must(b)?;
    let (url, name, why) = c.bob_brain();
    if url.is_empty() {
        return Err(why);
    }
    {
        let mut st = c.lock();
        st.target.clear();
        st.bob_target = true;
    }
    let relay = crate::lab_console_relay::start(c)?;
    note(c, &format!("The Chat and tools now use Bob's own brain, {name}. Tools use {relay}."));
    Ok(json!({ "bob": true, "name": name }))
}

// ---- the Chat ----

/// chatTools: none, the Lab test's four practice tools, or the assistant's own (as the chat offers them now).
fn chat_tools(b: &Brain, setup: &Value) -> Vec<Value> {
    match setup["tools"].as_str() {
        Some("practice") => practice_tools().as_array().cloned().unwrap_or_default(),
        Some("bob") => {
            let cfg = b.cfg();
            let env = crate::agent::Env { cfg: cfg.clone(), home: b.home.clone(), os: crate::agent::Os::from_platform(&b.machine.platform), home_dir: b.machine.home_dir.display().to_string(), ram_total: 0, ram_free: 0, can: Default::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(b.machine.clone()) };
            let names = crate::agent::tools::all_names();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            crate::agent::tools::tool_schemas(&env, &names).unwrap_or_default()
        }
        _ => vec![],
    }
}

fn model_say(b: &Brain, c: &Console, line: &str) -> Result<Value, String> {
    let t = line.trim();
    c.must(b)?;
    if t.is_empty() {
        return Ok(json!({ "ok": true }));
    }
    if c.target_url().is_empty() {
        return Err("No brain is loaded. Press Load model locally, or Open rental.".into());
    }
    let wait = {
        let st = c.lock();
        if st.reply.is_some() {
            return Err("It's still answering. Press Stop first.".into());
        }
        Self_::waiting(&st)
    };
    // What's typed is the answer from the tool it called, so it can carry on.
    if let Some(id) = wait {
        return tool_answer(b, c, &id, t);
    }
    {
        let mut st = c.lock();
        Console::say_in(&mut st, "you", t, "", false);
        st.chat.push(json!({ "role": "user", "content": t }));
    }
    ask_reply(b, c)
}

struct Self_;
impl Self_ {
    fn waiting(st: &St) -> Option<String> {
        Console::waiting_calls(st).first().map(|c| js::string_or_empty(c.get("id")))
    }
}

/// toolAnswer: a tool's answer, typed by the owner for the call the model made (the Chat never runs a tool itself).
pub fn tool_answer(b: &Brain, c: &Console, id: &str, text: &str) -> Result<Value, String> {
    c.must(b)?;
    {
        let mut st = c.lock();
        let call = st
            .talk
            .iter_mut()
            .rev()
            .filter(|x| x["who"] == "brain" && x["to"].as_str().unwrap_or("").is_empty())
            .find_map(|t| t["calls"].as_array_mut().and_then(|cs| cs.iter_mut().find(|k| k["id"] == id)));
        let Some(call) = call.filter(|k| k.get("answer").is_none()) else { return Err("That tool call has its answer already.".into()) };
        let answer = js::slice(text, 20000);
        call["answer"] = json!(answer);
        let msg = json!({ "role": "tool", "tool_call_id": call["id"], "name": call["name"], "content": answer });
        st.talk_rev += 1;
        st.chat.push(msg);
        if !Console::waiting_calls(&st).is_empty() {
            return Ok(json!({ "ok": true, "waiting": true }));
        }
    }
    ask_reply(b, c)
}

/// ask4reply: the chat so far to the model, through the relay; the reply streams into a live turn.
fn ask_reply(b: &Brain, c: &Console) -> Result<Value, String> {
    if c.target_url().is_empty() {
        return Err("No brain is loaded. Press Load model locally, or Open rental.".into());
    }
    let setup = c.setup();
    let body = {
        let st = c.lock();
        chat_body(&setup, &st.chat, &chat_tools(b, &setup)).to_string()
    };
    let relay = crate::lab_console_relay::start(c)?;
    let abort = Arc::new(AtomicBool::new(false));
    {
        let mut st = c.lock();
        let turn = Console::say_in(&mut st, "brain", "", "", true);
        st.reply = Some(Answering { text: String::new(), calls: vec![], abort: abort.clone(), turn });
    }
    let me = c.arc();
    std::thread::spawn(move || {
        let r = crate::lab_console_relay::request(&relay, "POST", "/v1/chat/completions", Some(&body), true);
        let mut st = me.lock();
        let turn = st.reply.as_ref().map(|r| r.turn).unwrap_or(0);
        if let Err(e) = r {
            if let Some(t) = Console::turn(&mut st, turn).filter(|t| t["live"] == json!(true)) {
                t["live"] = json!(false);
                let has = !t["text"].as_str().unwrap_or("").is_empty();
                t["who"] = json!(if has { "brain" } else { "error" });
                if !has {
                    t["text"] = json!(format!("It stopped: {e}"));
                }
                st.talk_rev += 1;
            }
        }
        let rp = st.reply.take();
        match rp {
            Some(rp) if !rp.text.is_empty() || !rp.calls.is_empty() => {
                let mut m = json!({ "role": "assistant", "content": rp.text });
                if !rp.calls.is_empty() {
                    m["tool_calls"] = json!(rp.calls.iter().map(|k| json!({ "id": k["id"], "type": "function", "function": { "name": k["name"], "arguments": k["args"] } })).collect::<Vec<_>>());
                }
                st.chat.push(m);
            }
            _ => {
                if st.chat.last().is_some_and(|m| m["role"] == "user") {
                    st.chat.pop();
                }
            }
        }
        if let Some(t) = Console::turn(&mut st, turn).filter(|t| t["live"] == json!(true)) {
            t["live"] = json!(false);
            st.talk_rev += 1;
        }
    });
    Ok(json!({ "asked": true }))
}

// ---- the command side: a command, or a line typed into the running one ----

fn tool_command(b: &Brain, c: &Console, line: &str) -> Result<Value, String> {
    let t = line.trim();
    if c.lock().job.is_some() {
        if t == "stop" {
            return Ok(c.stop());
        }
        c.must(b)?;
        c.push("tool", &format!("> {line}"), true, "you");
        let mut st = c.lock();
        let Some(j) = st.job.as_mut() else { return Err("It isn't listening: it has ended.".into()) };
        let Some(input) = j.stdin.as_mut() else { return Err("It isn't listening: its input is closed.".into()) };
        input.write_all(format!("{line}\n").as_bytes()).and_then(|_| input.flush()).map_err(|e| format!("It isn't listening: {e}"))?;
        return Ok(json!({ "typed": true }));
    }
    if t == "help" || t.is_empty() {
        for l in help_lines() {
            note(c, l);
        }
        return Ok(json!({ "ok": true }));
    }
    if t == "stop" {
        note(c, "Nothing is running.");
        return Ok(json!({ "stopped": false }));
    }
    if t == "clear" {
        return Ok(c.clear());
    }
    run_command(b, c, &parse_line(t)?, Some(line))
}

/// runCommand: a checked command, started with a clean environment; its lines go to the record as they come.
pub fn run_command(b: &Brain, c: &Console, words: &[String], line: Option<&str>) -> Result<Value, String> {
    let line = line.map(str::to_string).unwrap_or_else(|| words.join(" "));
    c.must(b)?;
    if let Some(l) = c.lock().job.as_ref().map(|j| j.label.clone()) {
        return Err(format!("{l} is running. One command at a time; stop it first."));
    }
    let cfg = b.cfg();
    let dir = forge_dir(&cfg, &b.machine);
    let has_relay = c.lock().relay.as_ref().map(|r| r.url.clone());
    let relay = if has_relay.is_some() && !c.target_url().is_empty() { has_relay.unwrap_or_default() } else { String::new() };
    let node = crate::lab_steps::node_program(&b.machine);
    let checked = check_command(words, &Where { dir: &dir, url: &relay, platform: &b.machine.platform, node: &node });
    let k = match checked {
        Ok(k) => k,
        Err(e) => {
            // What was typed shows above why it was refused.
            c.push(if words.first().map(String::as_str) == Some("forge") { "server" } else { "tool" }, &format!("> {line}"), true, "cmd");
            return Err(e);
        }
    };
    let ch = if k.ch.is_empty() { "tool" } else { k.ch };
    c.push(ch, &format!("> {line}"), true, "cmd");
    let mut add: Vec<(String, String)> = vec![];
    if !relay.is_empty() {
        add.push(("LAB_URL".into(), relay.clone()));
    }
    add.push(("PYTHONUNBUFFERED".into(), "1".into()));
    add.push(("FORCE_COLOR".into(), "0".into()));
    let mut env = clean_env(&crate::lab_run::child_env(b), &add);
    if k.forge {
        let keyed = crate::forge_run::env_with_key(b, &cfg);
        match keyed.iter().find(|(n, _)| n == crate::forge::FORGE_KEY) {
            Some(kv) => env.push(kv.clone()),
            None => c.push(ch, "There's no rental key, so the Forge can't reach the rental service. Settings > Rented brains says how to add it.", true, "note"),
        }
    }
    let mut cmd = crate::lab_run::command(&k.exe, &k.args, &env);
    cmd.current_dir(&k.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    imp::own_group(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("It didn't start: {e}"))?;
    let stopped = Arc::new(AtomicBool::new(false));
    let id = {
        let mut st = c.lock();
        st.job_seq += 1;
        let id = st.job_seq;
        st.job = Some(Job { label: k.label.clone(), pid: child.id(), stdin: child.stdin.take(), at: now(), stopped: stopped.clone(), id });
        id
    };
    let reader = c.pipe(child.stdout.take(), child.stderr.take(), "tool", k.ch);
    let me = c.arc();
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code());
        let _ = reader.join();
        let mut st = me.lock();
        if st.job.as_ref().map(|j| j.id) != Some(id) {
            return;
        }
        st.job = None;
        let was_stopped = stopped.load(Ordering::SeqCst);
        let text = if was_stopped { "Stopped.".to_string() } else { format!("Finished (exit {}).", code.map(|c| c.to_string()).unwrap_or_else(|| "null".into())) };
        Console::push_in(&me.dir, &mut st, ch, &text, true, if code == Some(0) && !was_stopped { "note" } else if was_stopped { "error" } else { "error" });
    });
    Ok(json!({ "started": k.label }))
}

// ---- logs written by other parts of the Lab and by the Forge: followed, so nothing runs out of sight ----

/// sources: the Lab's Forge run's log while it runs, a Forge run started anywhere else (its timeline log while it's
/// written), a running free step's or protocol step's log, the Lab job's own lab.log, and the log being watched.
fn sources(b: &Brain, c: &Console) -> Vec<(PathBuf, String, &'static str)> {
    let cfg = b.cfg();
    let mut out: Vec<(PathBuf, String, &'static str)> = vec![];
    let mut add = |f: PathBuf, label: String, kind: &'static str| {
        if !f.as_os_str().is_empty() && !out.iter().any(|x| x.0 == f) {
            out.push((f, label, kind));
        }
    };
    let running = crate::forge::forge_live(&cfg).ok().is_some_and(|v| v.get("running") == Some(&json!(true)));
    let rec = js::read_json(&crate::forge_run::live_file(&cfg));
    if let Some(r) = rec.as_ref() {
        if running && truthy(r.get("log")) {
            add(PathBuf::from(js::string(r.get("log"))), format!("Forge run {}", js::string(r.get("plan"))), "forge");
        }
    }
    let dir = forge_dir(&cfg, &b.machine);
    if !dir.is_empty() && !running {
        static NAME: OnceLock<Regex> = OnceLock::new();
        let fdir = Path::new(&dir).join("out").join("forge");
        let mut names: Vec<String> = std::fs::read_dir(&fdir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| re(&NAME, r"^forge-[\d\-T]+\.log$").is_match(n)).collect()).unwrap_or_default();
        names.sort();
        let at = rec.as_ref().map(|r| js::number(r.get("at"))).filter(|a| *a > 0.0);
        for f in names.iter().skip(names.len().saturating_sub(3)) {
            let p = fdir.join(f);
            let Some(m) = mtime(&p) else { continue };
            let born = std::fs::metadata(&p).ok().and_then(|x| x.created().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as f64).unwrap_or(m);
            let ours = at.is_some_and(|a| born >= a - 60e3 && born <= a + 15.0 * 60e3);
            if !ours && now() - m < 15.0 * 60e3 {
                add(p, format!("Forge run {}", f.chars().skip(6).take(10).collect::<String>()), "forge");
            }
        }
    }
    let proto = lab_dir(&cfg).join("protocol");
    for (f, label) in [(proto.join("step-job.json"), "Lab step"), (proto.join("job.json"), "Protocol step")] {
        if let Some(j) = js::read_json(&f) {
            if j.get("state") == Some(&json!("running")) && truthy(j.get("log")) {
                let what = ["name", "step", "tool"].iter().find_map(|k| j.get(*k).filter(|v| truthy(Some(v)))).map(|v| js::string(Some(v))).unwrap_or_default();
                add(PathBuf::from(js::string(j.get("log"))), js::trim(&format!("{label} {what}")).to_string(), "tool");
            }
        }
    }
    if let Some((file, name)) = lab_job_log(b, c) {
        add(file, format!("Lab job {name}"), "tool");
    }
    let w = c.lock().watch.clone();
    if !w.is_empty() {
        let p = PathBuf::from(&w);
        let label = format!("Watching {}", base_name(&p));
        add(p, label, "tool");
    }
    out
}

/// The running Lab job's run record (from the run list): id, name and step.
fn lab_job_run(b: &Brain) -> Option<Value> {
    let j = b.lab.job()?;
    let cfg = b.cfg();
    b.lab.runs(&cfg).into_iter().find(|r| get(r, "id") == Some(&json!(j.id))).or_else(|| Some(json!({ "id": j.id, "kind": j.kind })))
}

/// labJobLog: a Lab job writes lab.log in its own folder: the newest lab.log under the Lab's folder written since
/// the job started, looked for every few seconds until it's found.
fn lab_job_log(b: &Brain, c: &Console) -> Option<(PathBuf, String)> {
    let Some(r) = lab_job_run(b) else {
        c.lock().job_log = None;
        return None;
    };
    let id = js::string_or_empty(r.get("id"));
    {
        let st = c.lock();
        if let Some((jid, name, file, looked)) = st.job_log.as_ref() {
            if *jid == id && !file.is_empty() {
                return Some((PathBuf::from(file), name.clone()));
            }
            if *jid == id && looked.elapsed() < Duration::from_secs(3) {
                return None;
            }
        }
    }
    let at = js::number(r.get("at"));
    let since = (if at.is_finite() && at > 0.0 { at } else { now() }) - 5000.0;
    let mut best: Option<(PathBuf, f64)> = None;
    fn walk(d: &Path, depth: u32, since: f64, best: &mut Option<(PathBuf, f64)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let f = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && depth > 0 && e.file_name() != "console" {
                walk(&f, depth - 1, since, best);
            } else if t.is_file() && e.file_name() == "lab.log" {
                if let Some(m) = mtime(&f) {
                    if m >= since && best.as_ref().is_none_or(|b| m > b.1) {
                        *best = Some((f, m));
                    }
                }
            }
        }
    }
    walk(&lab_dir(&b.cfg()), 3, since, &mut best);
    let name: String = js::string_or_empty(r.get("name").filter(|v| truthy(Some(v))).or(r.get("kind"))).chars().take(60).collect();
    let file = best.as_ref().map(|b| js::ps(&b.0)).unwrap_or_default();
    c.lock().job_log = Some((id, name.clone(), file.clone(), Instant::now()));
    best.map(|b| (b.0, name))
}

/// jobSteps: each step a Lab job moves to, and how it ended, as a line.
fn job_steps(b: &Brain, c: &Console) {
    let run = lab_job_run(b);
    let mut st = c.lock();
    if let Some(r) = run {
        let step = ["stepLabel", "step"].iter().find_map(|k| r.get(*k).filter(|v| truthy(Some(v)))).map(|v| js::string(Some(v))).unwrap_or_default();
        let id = js::string_or_empty(r.get("id"));
        let k = format!("{id}|{step}");
        if st.job_step.as_ref().map(|s| &s.0) != Some(&k) {
            let name = js::string_or_empty(r.get("name"));
            if !step.is_empty() {
                Console::push_in(&c.dir, &mut st, "tool", &format!("Lab job {name}: {step}"), true, "note");
            }
            st.job_step = Some((k, id, name));
        }
        return;
    }
    let Some((_, id, name)) = st.job_step.take() else { return };
    drop(st);
    let cfg = b.cfg();
    let done = b.lab.runs(&cfg).into_iter().find(|x| get(x, "id") == Some(&json!(id)));
    let state = done.as_ref().map(|d| js::string_or_empty(d.get("state"))).unwrap_or_default();
    let words = match state.as_str() {
        "done" => "done".to_string(),
        "failed" => {
            let e = done.as_ref().map(|d| js::string_or_empty(d.get("error"))).unwrap_or_default();
            format!("stopped{}", if e.is_empty() { String::new() } else { format!(": {e}") })
        }
        "" => "ended".into(),
        s => s.into(),
    };
    c.push("tool", &format!("Lab job {name}: {words}."), true, if state == "failed" { "error" } else { "note" });
}

/// follow: every source read on from where it was, its new lines into the record.
pub fn follow(b: &Brain, c: &Console) {
    job_steps(b, c);
    for (file, label, kind) in sources(b, c) {
        let Ok(meta) = std::fs::metadata(&file) else { continue };
        let size = meta.len();
        let mut st = c.lock();
        if !st.files.contains_key(&file) {
            st.files.insert(file.clone(), Follow { at: size.saturating_sub(8192), feed: Feed::default(), kind });
            Console::push_in(&c.dir, &mut st, "tool", &format!("\u{2014} following {label} \u{2014}"), true, "note");
        }
        let mut f = st.files.remove(&file).unwrap();
        if size < f.at {
            f.at = 0; // the file started again
        }
        if size > f.at {
            let n = (size - f.at).min(256 * 1024);
            let mut buf = vec![0u8; n as usize];
            let ok = std::fs::File::open(&file).and_then(|mut h| {
                use std::io::Seek;
                h.seek(std::io::SeekFrom::Start(f.at))?;
                h.read_exact(&mut buf)
            });
            if ok.is_ok() {
                f.at += n;
                let text = String::from_utf8_lossy(&buf).into_owned();
                Console::feed_in(&c.dir, &mut st, &mut f.feed, f.kind, "", &text);
            }
        } else {
            Console::feed_part(&c.dir, &mut st, &mut f.feed, f.kind, "", false);
        }
        st.files.insert(file, f);
    }
}

/// labJobs: Lab jobs running anywhere in the Lab, for STOP.
fn lab_jobs(b: &Brain) -> Vec<String> {
    let cfg = b.cfg();
    let proto = lab_dir(&cfg).join("protocol");
    let mut out = vec![];
    for (f, label) in [(proto.join("step-job.json"), "Lab step"), (proto.join("job.json"), "Protocol step")] {
        if let Some(j) = js::read_json(&f).filter(|j| j.get("state") == Some(&json!("running"))) {
            let what = ["name", "step", "tool"].iter().find_map(|k| j.get(*k).filter(|v| truthy(Some(v)))).map(|v| js::string(Some(v))).unwrap_or_default();
            out.push(js::trim(&format!("{label} {what}")).to_string());
        }
    }
    if b.lab.busy() {
        out.push("Lab job".into());
    }
    out
}

/// view: everything the page shows. `since`: the record after this entry. `remote`: another device (no folders,
/// nothing held, no relay). `talk`: the chat's revision the page has (the chat is sent only when it changed).
pub fn view(b: &Brain, c: &Console, since: u64, remote: bool, talk: Option<u64>) -> Value {
    follow(b, c);
    let door = c.door();
    let (bob_url, bob_name, bob_why) = c.bob_brain();
    let cfg = b.cfg();
    let live = crate::forge::forge_live(&cfg).ok().filter(|v| !v.is_null());
    let mut st = c.lock();
    // A server that stopped by itself.
    let mut gone = None;
    if let Some(s) = st.server.as_mut() {
        if let Some(Ok(Some(code))) = s.child.as_mut().map(|ch| ch.try_wait()) {
            gone = Some(code.code());
        }
    }
    if let Some(code) = gone {
        st.server = None;
        Console::push_in(&c.dir, &mut st, "server", &format!("The server stopped (exit {}).", code.map(|c| c.to_string()).unwrap_or_else(|| "null".into())), true, "error");
    }
    Console::flush_in(&c.dir, &mut st);
    let all: Vec<&Entry> = st.entries.iter().filter(|e| e.seq > since).collect();
    let lines: Vec<Value> = all[all.len().saturating_sub(3000)..]
        .iter()
        .map(|e| {
            let text = if remote { hide_paths(&e.text) } else { e.text.clone() };
            json!({ "seq": e.seq, "ch": e.ch, "text": text, "nl": e.nl, "kind": e.kind })
        })
        .collect();
    let server = match (&st.server, &st.loading) {
        (Some(s), _) => json!({ "state": "up", "brain": s.brain, "where": s.place, "ctx": s.ctx, "engine": s.engine }),
        (None, Some(l)) => json!({ "state": "loading", "brain": l.brain }),
        _ => json!({ "state": "off" }),
    };
    let target = if !st.target.is_empty() {
        if remote { "a server elsewhere".to_string() } else { st.target.clone() }
    } else if st.bob_target {
        if bob_name.is_empty() { "Bob's brain (not loaded now)".into() } else { format!("Bob's brain, {bob_name}") }
    } else if st.server.is_some() {
        "the brain loaded here".into()
    } else if let Some(d) = &door {
        format!("{} on the rented card", d.1)
    } else {
        String::new()
    };
    let rental = live.as_ref().filter(|l| l.get("running") == Some(&json!(true)) || truthy(l.get("podLeft"))).map(|l| {
        json!({ "plan": js::or(l.get("plan"), &Value::Null), "hours": js::or(l.get("hours"), &Value::Null), "dollars": js::or(l.get("dollars"), &Value::Null), "running": l.get("running") == Some(&json!(true)), "left": truthy(l.get("podLeft")), "door": door.as_ref().map(|d| d.1.clone()).unwrap_or_default(), "resumed": js::read_json(&crate::forge_run::live_file(&cfg)).is_some_and(|r| truthy(r.get("resumed"))) })
    });
    let job = st.job.as_ref().map(|j| json!({ "label": if remote { hide_paths(&j.label) } else { j.label.clone() }, "at": js::num(j.at) }));
    let pending: Vec<Value> = if remote { vec![] } else { st.pending.values().filter(|p| p.decided.is_none()).map(|p| json!({ "id": p.id, "method": p.method, "url": p.url, "body": p.body })).collect() };
    let mut v = json!({
        "allowed": allowed(b), "local": !remote, "next": st.seq, "first": st.entries.front().map(|e| e.seq).unwrap_or(0), "lines": lines,
        "server": server, "target": target,
        "bob": { "on": st.bob_target, "ready": !bob_url.is_empty(), "name": bob_name, "why": bob_why },
        "relay": if remote { String::new() } else { st.relay.as_ref().map(|r| r.url.clone()).unwrap_or_default() },
        "job": job, "replying": st.reply.is_some(), "hold": st.hold, "toJob": st.to_job,
    });
    let talk_rev = st.talk_rev;
    let talk_val = if talk != Some(talk_rev) { Some(if remote { st.talk.iter().map(|t| { let mut t = t.clone(); t["text"] = json!(hide_paths(t["text"].as_str().unwrap_or(""))); t }).collect::<Vec<_>>() } else { st.talk.clone() }) } else { None };
    let waiting: Vec<Value> = Console::waiting_calls(&st).iter().map(|k| k["id"].clone()).collect();
    let history = if remote { json!({ "server": [], "chat": [] }) } else { json!({ "server": st.history_server, "chat": st.history_chat }) };
    let setup = st.setup.clone();
    drop(st);
    let o = v.as_object_mut().unwrap();
    o.insert("labJobs".into(), json!(lab_jobs(b)));
    o.insert("pending".into(), json!(pending));
    o.insert("rental".into(), rental.unwrap_or(Value::Null));
    o.insert("setup".into(), setup);
    o.insert("talkRev".into(), json!(talk_rev));
    if let Some(t) = talk_val {
        o.insert("talk".into(), json!(t));
    }
    o.insert("waiting".into(), json!(waiting));
    o.insert("buttons".into(), json!(c.buttons()));
    o.insert("brains".into(), json!(if remote { vec![] } else { brains(b).iter().map(|m| json!({ "id": m["id"], "name": m["name"] })).collect::<Vec<_>>() }));
    o.insert("history".into(), history);
    v
}

/// allow: "Let the Lab run commands here". Off stops the running command and the reply.
pub fn allow(b: &Brain, c: &Console, on: bool) -> Result<Value, String> {
    crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "labConsole": on })).map_err(|e| e.to_string())?;
    if !on {
        c.stop();
        c.stop_reply();
    }
    Ok(json!({ "allowed": allowed(b) }))
}

/// stopHere (STOP): everything running here stops. A rented GPU is never ended by it: the Forge stops watching, the
/// GPU stays up, and the console says so.
pub fn stop_here(b: &Brain, c: &Console) -> Value {
    let mut done: Vec<&str> = vec![];
    let (job, reply, loading) = {
        let st = c.lock();
        (st.job.is_some(), st.reply.is_some(), st.loading.is_some())
    };
    if job {
        c.stop();
        done.push("the command");
    }
    if reply {
        c.stop_reply();
        done.push("the reply");
    }
    if loading {
        c.unload();
        done.push("loading");
    }
    let stopped = |r: Reply| r.status == 200 && r.body.get("stopped") == Some(&json!(true));
    if js::read_json(&lab_dir(&b.cfg()).join("protocol").join("step-job.json")).is_some_and(|j| j.get("state") == Some(&json!("running"))) && stopped(crate::lab_steps::step_stop(b, &Call::post("/api/lab/step/stop", json!({})))) {
        done.push("the Lab step");
    }
    if js::read_json(&lab_dir(&b.cfg()).join("protocol").join("job.json")).is_some_and(|j| j.get("state") == Some(&json!("running"))) && stopped(crate::lab_steps::protocol_stop(b, &Call::post("/api/lab/protocol/stop", json!({})))) {
        done.push("the protocol step");
    }
    if b.lab.busy() && b.lab.stop() {
        done.push("the Lab job");
    }
    let mut rented = false;
    let h = crate::lab_console_rent::forge_halt(b);
    if h.get("halted") == Some(&json!(true)) {
        done.push("the Forge run");
        rented = h.get("pod") == Some(&json!(true));
    }
    note(c, &if done.is_empty() { "Nothing was running.".to_string() } else { format!("Stopped {}.", done.join(", ")) });
    if rented {
        c.push("server", "The rented card is still up, and costs money until it's ended. Nothing watches its caps now. END RENTAL deletes it.", true, "error");
    }
    json!({ "stopped": done, "cardUp": rented })
}

/// The held request's decision: Send (with its body as fixed) or Drop.
pub fn decide(c: &Console, id: &Value, send: bool, body: Option<String>) -> Result<Value, String> {
    let id = js::number(Some(id));
    let mut st = c.lock();
    let p = (id.is_finite() && id >= 0.0).then(|| st.pending.get_mut(&(id as u64))).flatten().filter(|p| p.decided.is_none()).ok_or("That request isn't held any more.")?;
    if send {
        if let Some(b) = &body {
            if p.body.trim_start().starts_with(['[', '{']) && serde_json::from_str::<Value>(b).is_err() {
                return Err("That isn't readable JSON yet. Fix it, or Drop the request.".into());
            }
        }
    }
    p.decided = Some((send, if send { body } else { None }));
    c.decided.notify_all();
    Ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- the routes

fn body_of(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// The route's error, in words: on the Chat's side as a turn, on the server's as a line.
fn failed(con: &Console, side: &str, e: String) -> Reply {
    if side == "chat" || side == "model" {
        con.say("error", &e);
    } else if !side.is_empty() {
        con.push("server", &e, true, "error");
    }
    Reply::err(400, &e)
}

fn post_route(b: &Brain, c: &Call, side: &str, f: impl FnOnce(&Console, &Value) -> Result<Value, String>) -> Reply {
    if !c.local {
        return Reply::err(403, "The console only takes commands on this computer itself. Other devices can watch it.");
    }
    let con = b.lab.console(b);
    let bd = body_of(c);
    let side = if side == "=" { js::string_or_empty(bd.get("side")) } else { side.to_string() };
    match f(&con, &bd) {
        Ok(v) => Reply::ok(v),
        Err(e) => failed(&con, &side, e),
    }
}

/// GET /api/lab/console: reading is open to any device the app lets in (paths hidden).
pub fn get_view(b: &Brain, c: &Call) -> Reply {
    let con = b.lab.console(b);
    let since = js::str_number(c.q("since").unwrap_or(""));
    let since = if since.is_finite() && since > 0.0 { since as u64 } else { 0 };
    let talk = c.q("talk").map(js::str_number).map(|t| if t.is_finite() && t >= 0.0 { t as u64 } else { u64::MAX });
    Reply::ok(view(b, &con, since, !c.local, Some(talk.unwrap_or(u64::MAX))))
}

/// GET /api/lab/console/choices: the engines, models and rental choices for the two set-up windows.
pub fn get_choices(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::ok(json!({ "engines": [], "brains": [], "rental": { "brains": [], "cards": [], "engines": [] } }));
    }
    let dir = forge_dir(&b.cfg(), &b.machine);
    Reply::ok(json!({ "engines": engines(b), "brains": brains(b).iter().map(|m| json!({ "id": m["id"], "name": m["name"] })).collect::<Vec<_>>(), "rental": crate::lab_console_rent::rental_choices(&dir) }))
}

pub fn post_allow(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| allow(b, con, bd.get("on") == Some(&json!(true))))
}

pub fn post_send(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| {
        let side = bd.get("side").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "server".into());
        let text = js::slice(&bd.get("text").filter(|v| !v.is_null()).map(|v| js::string(Some(v))).unwrap_or_default(), 20000);
        send(b, con, &side, &text)
    })
}

pub fn post_stop(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| {
        let w = bd.get("what").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "all".into());
        Ok(match w.as_str() {
            "server" => con.unload(),
            "reply" | "model" => con.stop_reply(),
            "command" | "tool" => con.stop(),
            _ => stop_here(b, con),
        })
    })
}

pub fn post_setup(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| Ok(con.save_setup(bd.get("setup").filter(|s| s.is_object()).unwrap_or(&json!({})))))
}

pub fn post_newchat(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, _| Ok(con.new_chat()))
}

pub fn post_answer(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "chat", |con, bd| tool_answer(b, con, &js::string_or_empty(bd.get("id")), &bd.get("text").filter(|v| !v.is_null()).map(|v| js::string(Some(v))).unwrap_or_default()))
}

pub fn post_tojob(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| {
        let on = bd.get("on") != Some(&json!(false));
        con.lock().to_job = on;
        Ok(json!({ "toJob": on }))
    })
}

pub fn post_load(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "server", |con, bd| {
        con.must(b)?;
        load_form(b, con, bd)
    })
}

pub fn post_rental_plan(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| {
        let cfg = b.cfg();
        let dir = forge_dir(&cfg, &b.machine);
        let r = crate::lab_console_rent::make_rental_plan(bd.get("form").filter(|f| f.is_object()).unwrap_or(&json!({})), &dir, &con.door_file(), &lab_dir(&cfg).join("forge-plans"));
        let card = if r["problems"].as_array().is_some_and(|p| p.is_empty()) {
            let rep = crate::forge::post_card(b, &Call::post("/api/lab/forge/card", json!({ "id": r["id"] })));
            if rep.status == 200 { rep.body } else { return Err(js::string_or_empty(rep.body.get("error"))) }
        } else {
            Value::Null
        };
        Ok(json!({ "problems": r["problems"], "notes": r["notes"], "summary": r["summary"], "card": card }))
    })
}

pub fn post_rental_end(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "server", |con, _| crate::lab_console_rent::end_rental(b, con))
}

pub fn post_rentals(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "server", |con, _| crate::lab_console_rent::rentals_look(b, con))
}

pub fn post_takeover(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "server", |con, bd| crate::lab_console_rent::take_over(b, con, &js::string_or_empty(bd.get("pod")), bd.get("hours"), bd.get("dollars")))
}

pub fn post_endpod(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "server", |con, bd| crate::lab_console_rent::end_pod(b, con, &js::string_or_empty(bd.get("pod"))))
}

pub fn post_usebob(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "server", |con, bd| use_bob(b, con, bd.get("on") != Some(&json!(false))))
}

pub fn post_decide(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| decide(con, bd.get("id").unwrap_or(&Value::Null), bd.get("send") == Some(&json!(true)), bd.get("body").and_then(Value::as_str).map(|s| js::slice(s, 2_000_000))))
}

pub fn post_hold(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| {
        con.must(b)?;
        let on = bd.get("on") == Some(&json!(true));
        set_hold(con, on);
        Ok(json!({ "hold": on }))
    })
}

pub fn post_clear(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, _| Ok(con.clear()))
}

pub fn post_button(b: &Brain, c: &Call) -> Reply {
    post_route(b, c, "=", |con, bd| {
        let int = |k: &str| bd.get(k).and_then(Value::as_f64).filter(|n| n.fract() == 0.0);
        if let Some(add) = bd.get("add").filter(|v| truthy(Some(v))) {
            return con.add_button(add);
        }
        if let Some(i) = int("remove") {
            return if i >= 0.0 { con.remove_button(i as usize) } else { Err("There's no such button.".into()) };
        }
        if let Some(i) = int("press") {
            let list = con.buttons();
            let Some(btn) = (i >= 0.0).then(|| list.get(i as usize)).flatten() else { return Err("There's no such button.".into()) };
            return send(b, con, &js::string_or_empty(btn.get("side")), &js::string_or_empty(btn.get("line")));
        }
        let seq = con.lock().seq;
        Ok(view(b, con, seq, false, None))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_words_never_a_shell() {
        assert_eq!(parse_line("node a.mjs --name \"two words\" 'x y'").unwrap(), ["node", "a.mjs", "--name", "two words", "x y"]);
        assert_eq!(parse_line(r"node C:\lab\a.mjs").unwrap()[1], r"C:\lab\a.mjs");
        assert_eq!(parse_line("node a.mjs ; rm -rf x && y | z").unwrap(), ["node", "a.mjs", ";", "rm", "-rf", "x", "&&", "y", "|", "z"]);
        assert_eq!(parse_line("a \"\" b").unwrap().len(), 3);
        assert!(parse_line("a \"b").unwrap_err().contains("quote"));
        assert!(parse_line("a\nb").unwrap_err().contains("One line"));
        assert!(parse_line(&"x".repeat(1001)).unwrap_err().contains("too long"));
    }

    #[test]
    fn lines_go_to_their_readout() {
        assert_eq!(channel_of("anything at all", "server"), "server");
        for l in ["10:00:01 rented A40: pod abc123, $0.44/h, in EU", "10:01:00 waiting for the pod door at https://x", "10:05:00 downloaded bobs/20Bob/model.gguf -> C:/x"] {
            assert_eq!(channel_of(l, "forge"), "server", "{l}");
        }
        assert_eq!(channel_of("  step 120/900 loss 1.234", "forge"), "model");
        assert_eq!(channel_of("  heal: epoch 1", "forge"), "model");
        assert_eq!(channel_of("wrote 40 files", "tool"), "tool");
        assert_eq!(channel_of("score 71 of 100", "tool"), "model");
    }

    #[test]
    fn no_key_reaches_a_script() {
        let env: Vec<(String, String)> = [("PATH", "/bin"), ("RUNPOD_API_KEY", "x"), ("HF_TOKEN", "y"), ("MY_SECRET", "z"), ("DB_PASSWORD", "p"), ("OPENAI_API_KEY", "k")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let out = clean_env(&env, &[("LAB_URL".into(), "http://127.0.0.1:1".into())]);
        let names: Vec<&str> = out.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["PATH", "LAB_URL"]);
    }

    #[test]
    fn what_a_command_may_run() {
        let t = std::env::temp_dir().join(format!("ls-console-cmd {}", std::process::id()));
        let dir = t.join("model-lab");
        std::fs::create_dir_all(dir.join("forge")).unwrap();
        std::fs::write(dir.join("forge").join("forge.mjs"), "").unwrap();
        std::fs::write(dir.join("echo.mjs"), "").unwrap();
        std::fs::write(dir.join("check.py"), "print(1)\n").unwrap();
        let d = js::ps(&dir);
        let node = PathBuf::from("node");
        let cc = |line: &str, platform: &str, url: &str| check_command(&parse_line(line).unwrap(), &Where { dir: &d, url, platform, node: &node });
        let c = cc("node echo.mjs --x 1", "linux", "").unwrap();
        assert_eq!((c.args[1..].to_vec(), c.forge), (vec!["--x".to_string(), "1".into()], false));
        assert!(c.args[0].ends_with("echo.mjs"));
        assert!(cc("node ../outside.mjs", "linux", "").unwrap_err().contains("Only scripts in the model-lab"));
        assert!(cc("node check.py", "linux", "").unwrap_err().contains("isn't a"));
        assert_eq!(cc("python check.py", "win32", "").unwrap().exe, PathBuf::from("python"));
        assert_eq!(cc("python check.py", "linux", "").unwrap().exe, PathBuf::from("python3"));
        let s = cc("forge --status", "linux", "").unwrap();
        assert!(s.forge && s.ch == "server" && s.args.last().unwrap() == "--status");
        assert!(cc("forge --places A40", "linux", "").unwrap().args.contains(&"A40".to_string()));
        assert!(cc("forge --kill abc123def", "linux", "").unwrap().args.join(" ").ends_with("--kill abc123def"));
        for l in ["forge --plan p.json", "forge --resume abc123 --plan p.json", "forge --restart abc123", "forge --send-token abc123", "forge --drop-volume v1", "forge"] {
            assert!(cc(l, "linux", "").unwrap_err().contains("purchase card"), "{l}");
        }
        assert!(cc("node echo.mjs --url {url}", "linux", "http://127.0.0.1:9").unwrap().args.contains(&"http://127.0.0.1:9".to_string()));
        for l in ["cmd /c dir", "powershell -c x", "bash -c x"] {
            assert!(cc(l, "linux", "").unwrap_err().contains("isn't a command here"));
        }
        assert!(!kill_tree(0), "pid 0 is never killed");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn another_device_sees_no_folders_and_no_keys() {
        let h = hide_headers(&[("authorization".into(), "Bearer abc".into()), ("x-forge-token".into(), "t".into()), ("content-type".into(), "application/json".into())]);
        assert_eq!(h, json!({ "authorization": "[hidden]", "x-forge-token": "[hidden]", "content-type": "application/json" }));
        for (inp, want) in [
            (r"C:\Game Projects\secret-folder\file.txt", "\u{2026}/file.txt"),
            (r"C:\Program Files\Some App\inner\run.log done", "\u{2026}/run.log done"),
            (r"saved to D:\a b\c d\x.gguf.", "\u{2026}/x.gguf."),
            ("/home/someone/secret-folder/file.txt", "\u{2026}/file.txt"),
            (r#""C:\Users\you\My Lab\out.json""#, "\"\u{2026}/out.json\""),
        ] {
            let got = hide_paths(inp);
            assert!(got.ends_with(want), "{inp} -> {got}");
            for w in ["secret", "Game Projects", "Program", "Some App", "inner", "a b", "c d", "someone", "Users", "My Lab"] {
                assert!(!got.contains(w), "{inp} -> {got}");
            }
        }
    }

    #[test]
    fn set_up_keeps_every_number_in_its_range() {
        let x = clean_setup(&json!({ "temperature": 9, "top_k": -4, "max_tokens": "lots", "tools": "evil", "think": "yes" }), &json!({}));
        assert_eq!((x["temperature"].clone(), x["top_k"].clone(), x["max_tokens"].clone(), x["tools"].clone(), x["think"].clone(), x["stream"].clone()), (json!(2), json!(0), json!(2048), json!("none"), json!(false), json!(true)));
        let b = chat_body(&json!({ "temperature": 0.2, "seed": -1, "system": "S" }), &[json!({ "role": "user", "content": "x" })], &[]);
        assert_eq!((b["temperature"].clone(), b["messages"][0]["role"].clone()), (json!(0.2), json!("system")));
        assert!(b.get("seed").is_none() && b.get("tools").is_none());
        assert_eq!(chat_body(&json!({ "seed": 7 }), &[], &[])["seed"], 7);
        assert_eq!(pretty("{\"a\":[1,2]}"), "{\n \"a\": [\n  1,\n  2\n ]\n}");
    }
}
