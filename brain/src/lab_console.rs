// The Forge console (lab-console.js, with lab-forge-jobs.js forgeLook, forgeResume, forgeEndPod and forgeHalt): one
// window with the Server (a terminal: every request and reply through the Lab's relay, and what scripts print), the
// Chat (talk to a brain) and Set up. Group "forge-console", cut-over: the console is memory held while the brain runs
// (its record, the relay, the running command, the chat), as Node holds it.
//
// Rules kept from Node: running anything needs "Let the Lab run commands here" (labConsole, off by default) and this
// computer itself. Commands run scripts from the model-lab folder only, as a list of words, never through a shell. It
// never rents: a rental starts only from the purchase card, and ending one names its pod. Keys never reach a script
// that isn't the Forge and never show: every line is scrubbed.
//
// The relay is a small HTTP server on 127.0.0.1 (never another address), which forwards each request to the server
// the console uses with a connect timeout and no whole-request timeout; replies stream through as they come.
// Not ported (answered 501 by name): loading a brain here (lab-test.js startServer), the chat's "Bob's tools" set
// (Node's tool table) and "Use Bob's brain" while Bob has one loaded (the engine is the chat desk's).

use crate::forge::{scrub, write_json, FORGE_KEY};
use crate::forge_run::{forge_live, forge_stop, run_pod_id};
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_pages::forge_dir;
use crate::outside::{Cut, Plain};
use crate::procs::{JobIn, Launch};
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

const MAX_ENTRIES: usize = 6000;
const MAX_TEXT: usize = 16000;
const MAX_LINE: usize = 1000;
const MAX_BUTTONS: usize = 24;

/// What a console call ends in when it can't answer: Node's thrown words (400), or not ported (501).
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Words(String),
    NotPorted(String),
    Reply(Reply),
}

type Out<T> = Result<T, Fail>;

fn words<T>(s: impl Into<String>) -> Out<T> {
    Err(Fail::Words(s.into()))
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

// ---------------------------------------------------------------- the command line (parseLine, checkCommand)

/// lab-console.js parseLine: words, never a shell. Quotes keep spaces; a backslash is an ordinary letter.
pub fn parse_line(text: &str) -> Out<Vec<String>> {
    if js::len16(text) > MAX_LINE {
        return words(format!("That line is too long ({MAX_LINE} letters at most)."));
    }
    if text.contains(['\0', '\r', '\n']) {
        return words("One line at a time.");
    }
    let (mut out, mut cur, mut q, mut had) = (vec![], String::new(), None::<char>, false);
    for c in text.chars() {
        if let Some(qc) = q {
            if c == qc {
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
        if js::is_js_space(c) {
            if !cur.is_empty() || had {
                out.push(std::mem::take(&mut cur));
            }
            had = false;
            continue;
        }
        cur.push(c);
    }
    if q.is_some() {
        return words("A quote is left open.");
    }
    if !cur.is_empty() || had {
        out.push(cur);
    }
    Ok(out)
}

/// lab-console.js channelOf: which readout a line belongs in.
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
        "server"
    } else if model.is_match(line) {
        "model"
    } else {
        "tool"
    }
}

/// lab-console.js cleanEnv: no key, token, secret or password, ever; then the additions as they are.
pub fn clean_env(env: &BTreeMap<String, String>, add: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    static SECRET: OnceLock<Regex> = OnceLock::new();
    let s = re(&SECRET, "(?i)(KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL|COOKIE)");
    let mut out: BTreeMap<String, String> = env.iter().filter(|(k, _)| !s.is_match(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    out.extend(add.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

fn pod_id_ok(s: &str) -> bool {
    (6..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// What a typed command runs, checked (lab-console.js checkCommand).
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub exe: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub label: String,
    pub forge: bool,
    pub ch: &'static str,
}

/// lab-console.js checkCommand. `exists` and `read_src` look at the model-lab folder's files.
pub fn check_command(w: &[String], dir: &str, url: &str, platform: &str, node: &str, exists: &dyn Fn(&Path) -> bool, read_src: &dyn Fn(&Path) -> String) -> Out<Checked> {
    if w.is_empty() {
        return words("Type a command. \"help\" lists them.");
    }
    if dir.is_empty() {
        return words("Bob can't find the model-lab folder, so there are no scripts to run.");
    }
    let (verb, rest) = (w[0].as_str(), &w[1..]);
    let sub = |a: &str| -> Out<String> {
        if !a.contains("{url}") {
            return Ok(a.to_string());
        }
        if url.is_empty() {
            return words("{url} is the server loaded here, and none is. Load one on the server side first (\"load <brain>\").");
        }
        Ok(a.replace("{url}", url))
    };
    let root = js::resolve(Path::new(dir));
    let inside = |p: &str| -> Option<PathBuf> {
        let f = if js::is_abs(p) { js::resolve(Path::new(p)) } else { js::resolve(&root.join(p)) };
        (f == root || f.starts_with(&root)).then_some(f)
    };
    let script = |p: Option<&String>, exts: &[&str]| -> Out<PathBuf> {
        let Some(p) = p.filter(|p| !p.is_empty()) else { return words("Name the script, like \"node tool-pick.mjs --help\".") };
        let Some(f) = inside(p) else { return words("Only scripts in the model-lab folder run here.") };
        let ext = f.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
        if !exts.contains(&ext.as_str()) {
            return words(format!("That isn't a {} script.", exts.join(" or ")));
        }
        let base = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if base.to_lowercase() == "forge.mjs" {
            return words("Run the Forge as \"forge --status\", \"forge --places\" or \"forge --kill <podId>\". It never rents from here: a rental starts only from its purchase card.");
        }
        if !exists(&f) {
            return words(format!("{p} isn't in the model-lab folder."));
        }
        static RENTS: OnceLock<Regex> = OnceLock::new();
        if re(&RENTS, r"RUNPOD_API_KEY|api\.runpod\.io|rest\.runpod\.io").is_match(&read_src(&f)) {
            return words(format!("{base} can rent a card, so it doesn't run from the command line. Rentals start only from a purchase card."));
        }
        Ok(f)
    };
    let subs = |a: &[String]| -> Out<Vec<String>> { a.iter().map(|x| sub(x)).collect() };
    match verb {
        "node" => {
            let f = script(rest.first(), &[".mjs", ".js", ".cjs"])?;
            let mut args = vec![js::ps(&f)];
            args.extend(subs(&rest[1.min(rest.len())..])?);
            Ok(Checked { exe: node.into(), args, cwd: PathBuf::from(dir), label: std::iter::once("node".to_string()).chain(rest.iter().cloned()).collect::<Vec<_>>().join(" "), forge: false, ch: "" })
        }
        "python" | "python3" | "py" => {
            let f = script(rest.first(), &[".py"])?;
            let mut args = vec![js::ps(&f)];
            args.extend(subs(&rest[1.min(rest.len())..])?);
            Ok(Checked { exe: (if platform == "win32" { "python" } else { "python3" }).into(), args, cwd: PathBuf::from(dir), label: std::iter::once("python".to_string()).chain(rest.iter().cloned()).collect::<Vec<_>>().join(" "), forge: false, ch: "" })
        }
        "forge" => {
            let f = Path::new(dir).join("forge").join("forge.mjs");
            if !exists(&f) {
                return words("The Forge isn't in this model-lab folder.");
            }
            let cwd = Path::new(dir).join("forge");
            let (flag, arg, more) = (rest.first().map(String::as_str), rest.get(1), rest.get(2..).unwrap_or(&[]));
            let fs = js::ps(&f);
            if flag == Some("--status") && arg.is_none() {
                return Ok(Checked { exe: node.into(), args: vec![fs, "--status".into()], cwd, label: "forge --status".into(), forge: true, ch: "server" });
            }
            if flag == Some("--places") && more.is_empty() {
                let mut args = vec![fs, "--places".into()];
                if let Some(a) = arg.filter(|a| !a.is_empty()) {
                    args.push(a.chars().filter(|c| c.is_ascii_alphanumeric() || "_,.-".contains(*c)).collect());
                }
                let label = match arg.filter(|a| !a.is_empty()) {
                    Some(a) => format!("forge --places {a}"),
                    None => "forge --places".into(),
                };
                return Ok(Checked { exe: node.into(), args, cwd, label, forge: true, ch: "server" });
            }
            if flag == Some("--kill") {
                let Some(a) = arg.filter(|a| !a.is_empty()) else { return words("Name the pod: \"forge --kill <podId>\". A bare --kill would delete every Forge card.") };
                if !pod_id_ok(a) || !more.is_empty() {
                    return words("That isn't a pod id. \"forge --status\" lists them.");
                }
                return Ok(Checked { exe: node.into(), args: vec![fs, "--kill".into(), a.clone()], cwd, label: format!("forge --kill {a}"), forge: true, ch: "server" });
            }
            words("From here the Forge only lists cards (--status), looks for free ones (--places) or deletes one by name (--kill <podId>). A run starts from its purchase card.")
        }
        v => words(format!("\"{v}\" isn't a command here. Use node, python or forge, or \"help\".")),
    }
}

/// lab-console.js hidePaths: paths shown to another device are only their last part.
pub fn hide_paths(t: &str) -> String {
    static WIN: OnceLock<Regex> = OnceLock::new();
    static NIX: OnceLock<Regex> = OnceLock::new();
    let a = re(&WIN, r#"[A-Za-z]:\\(?:[^"'<>|\r\n\\/]*[\\/])*([^\s"'<>|\\/]*)"#).replace_all(t, "…/$1");
    re(&NIX, r#"/(?:[^\s"'<>|]+/)+([^\s"'<>|\\/]*)"#).replace_all(&a, "…/$1").into_owned()
}

/// lab-console.js hideHeaders: header values that are keys never show.
fn hide_headers(h: &[(String, String)]) -> Value {
    static K: OnceLock<Regex> = OnceLock::new();
    let k = re(&K, "(?i)auth|token|key|cookie|secret");
    Value::Object(h.iter().map(|(n, v)| (n.clone(), json!(if k.is_match(n) { "[hidden]".to_string() } else { v.clone() }))).collect())
}

fn pretty(s: &str) -> String {
    match serde_json::from_str::<Value>(s) {
        Ok(mut v) => {
            js::normalize(&mut v);
            crate::saving::spaced(&v, 1)
        }
        Err(_) => s.to_string(),
    }
}

fn cut_text(s: &str) -> String {
    let n = js::len16(s);
    if n > MAX_TEXT {
        format!("{}\n… {} KB more in the traffic log", js::slice(s, MAX_TEXT), js::round((n - MAX_TEXT) as f64 / 1024.0))
    } else {
        s.to_string()
    }
}

// ---------------------------------------------------------------- Set up (cleanSetup, chatBody)

const SETUP: [(&str, f64, f64, f64); 8] = [("temperature", 0.7, 0.0, 2.0), ("top_p", 0.95, 0.0, 1.0), ("top_k", 40.0, 0.0, 200.0), ("min_p", 0.05, 0.0, 1.0), ("repeat_penalty", 1.0, 1.0, 2.0), ("max_tokens", 2048.0, 16.0, 32768.0), ("seed", -1.0, -1.0, 2147483647.0), ("ctx", 8192.0, 512.0, 262144.0)];
const TICKS: [(&str, bool); 5] = [("think", false), ("showThink", true), ("stream", true), ("toolReplies", true), ("cpuOk", true)];

/// `a ?? b`: a unless it is missing or null.
fn nn<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    a.filter(|v| !v.is_null()).or(b.filter(|v| !v.is_null()))
}

/// lab-console.js cleanSetup.
pub fn clean_setup(x: &Value, base: &Value) -> Value {
    let mut o = Map::new();
    for (k, d, lo, hi) in SETUP {
        let v = match nn(get(x, k), get(base, k)) {
            Some(v) => js::number(Some(v)),
            None => d,
        };
        let r = if !v.is_finite() {
            d
        } else if ["top_k", "max_tokens", "seed", "ctx"].contains(&k) {
            js::round(v).clamp(lo, hi)
        } else {
            (js::round(v * 100.0) / 100.0).clamp(lo, hi)
        };
        o.insert(k.into(), js::num(r));
    }
    for (k, d) in TICKS {
        let v = match (get(x, k), get(base, k)) {
            (Some(Value::Bool(b)), _) => *b,
            (_, Some(Value::Bool(b))) => *b,
            _ => d,
        };
        o.insert(k.into(), json!(v));
    }
    let t = nn(get(x, "tools"), get(base, "tools"));
    let tools = t.and_then(Value::as_str).filter(|s| ["none", "practice", "bob"].contains(s)).unwrap_or("none");
    o.insert("tools".into(), json!(tools));
    let sys = match nn(get(x, "system"), get(base, "system")) {
        Some(v) => js::string(Some(v)),
        None => String::new(),
    };
    o.insert("system".into(), json!(js::slice(&sys, 8000)));
    Value::Object(o)
}

/// lab-test.js TOOLS: the four practice tools.
fn practice_tools() -> Value {
    let f = |name: &str, d: &str, props: Value, req: Value| json!({ "type": "function", "function": { "name": name, "description": d, "parameters": { "type": "object", "properties": props, "required": req } } });
    json!([
        f("get_weather", "The weather now or the forecast for a city.", json!({ "city": { "type": "string" }, "when": { "type": "string" } }), json!(["city"])),
        f("make_picture", "Make a picture from a description.", json!({ "prompt": { "type": "string" } }), json!(["prompt"])),
        f("set_reminder", "Remind the user about something at a time.", json!({ "when": { "type": "string" }, "text": { "type": "string" } }), json!(["when", "text"])),
        f("search_files", "Search the user's files by words in their name or contents.", json!({ "query": { "type": "string" } }), json!(["query"])),
    ])
}

/// lab-console.js chatBody.
pub fn chat_body(setup: &Value, messages: &[Value], tools: &Value) -> Value {
    let s = clean_setup(setup, &json!({}));
    let mut msgs = vec![];
    if !s["system"].as_str().unwrap_or("").is_empty() {
        msgs.push(json!({ "role": "system", "content": s["system"] }));
    }
    msgs.extend(messages.iter().cloned());
    let mut o = Map::new();
    o.insert("messages".into(), json!(msgs));
    for k in ["stream", "max_tokens", "temperature", "top_p", "top_k", "min_p", "repeat_penalty"] {
        o.insert(k.into(), s[k].clone());
    }
    if s["seed"].as_f64().unwrap_or(-1.0) >= 0.0 {
        o.insert("seed".into(), s["seed"].clone());
    }
    if tools.as_array().is_some_and(|a| !a.is_empty()) {
        o.insert("tools".into(), tools.clone());
    }
    o.insert("chat_template_kwargs".into(), json!({ "enable_thinking": s["think"] }));
    Value::Object(o)
}

fn help_lines() -> Vec<&'static str> {
    vec![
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
        "  node <script.mjs> [words…]             a model-lab script; {url} is the server loaded here (through the relay)",
        "  python <script.py> [words…]            the same, for Python",
        "  forge --status | --places | --kill <podId>",
        "  stop                                   stop the running command and everything it started (never a rental)",
        "  status | clear | help",
        "While a command runs, what you type goes to it, as if typed in its window. Untick \"to the command\" to talk to the server.",
    ]
}

// ---------------------------------------------------------------- the console's memory

/// A process's text, split into lines; a part line shows after half a second (feeder).
struct Feeder {
    kind: &'static str,
    ch: &'static str,
    part: String,
    gen: u64,
}

struct Job {
    id: u64,
    label: String,
    at: f64,
    input: Box<dyn JobIn>,
    stopped: bool,
}

struct Pending {
    method: String,
    url: String,
    body: String,
    tell: Sender<Decision>,
}

#[derive(Debug, Clone, Default)]
struct Decision {
    send: bool,
    drop: bool,
    gone: bool,
    body: Option<String>,
}

struct Chatting {
    turn: u64,
    cut: Option<Arc<Cut>>,
    text: String,
    calls: Vec<Value>,
}

struct Looked {
    at: f64,
    pods: Vec<Value>,
}

#[derive(Default)]
struct St {
    entries: Vec<Value>,
    seq: u64,
    req_seq: u64,
    target: String,
    bob_target: bool,
    relay: Option<String>,
    job: Option<Job>,
    job_ids: u64,
    reply: Option<Chatting>,
    hold: bool,
    pending: BTreeMap<u64, Pending>,
    messages: Vec<Value>,
    talk: Vec<Value>,
    talk_rev: u64,
    to_job: bool,
    setup: Value,
    files: HashMap<String, (u64, Arc<Mutex<Feeder>>)>,
    watch: String,
    history_server: Vec<String>,
    history_chat: Vec<String>,
    disk_buf: Vec<String>,
    disk_timer: bool,
    looked: Option<Looked>,
}

/// The console for one brain (lab.labConsole()).
pub struct Console {
    st: Mutex<St>,
    brain: Brain,
    me: Weak<Console>,
}

fn now() -> f64 {
    js::now_ms()
}

impl Console {
    pub fn new(b: &Brain) -> Arc<Console> {
        let cfg = b.cfg();
        let setup = clean_setup(&js::read_json_strict(&lab_dir(&cfg).join("console").join("setup.json")).unwrap_or(json!({})), &json!({}));
        // The console's own brain has a console field of its own that stays empty, so nothing holds the console in a
        // circle: it ends (its relay and command with it) when the last brain holding it does.
        let brain = Brain { console: Default::default(), ..b.twin() };
        Arc::new_cyclic(|me| Console { st: Mutex::new(St { setup, to_job: true, ..Default::default() }), brain, me: me.clone() })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn arc(&self) -> Arc<Console> {
        self.me.upgrade().expect("the console is held by its brain")
    }

    fn cfg(&self) -> Value {
        self.brain.cfg()
    }

    fn dir(&self) -> PathBuf {
        lab_dir(&self.cfg()).join("console")
    }

    fn allowed(&self) -> bool {
        self.cfg().get("labConsole") == Some(&json!(true))
    }

    fn must(&self) -> Out<()> {
        if self.allowed() {
            Ok(())
        } else {
            words("Running things from the console is off. Turn on \"Let the Lab run commands here\" first.")
        }
    }

    // ---- the record

    /// push: one entry { seq, ch, text, nl, kind, at }, scrubbed and cut, and on its way to the day's file.
    pub fn push(&self, ch: &str, text: &str, nl: bool, kind: &str) {
        let t = js::slice(&scrub(text), MAX_TEXT);
        if t.is_empty() && !nl {
            return;
        }
        let mut st = self.st();
        st.seq += 1;
        let e = json!({ "seq": st.seq, "ch": ch, "text": t, "nl": nl, "kind": kind, "at": js::num(now()) });
        st.entries.push(e);
        if st.entries.len() > MAX_ENTRIES {
            let n = st.entries.len() - MAX_ENTRIES;
            st.entries.drain(..n);
        }
        let line = format!("{ch}{}\t{t}{}", if kind.is_empty() { String::new() } else { format!("/{kind}") }, if nl { "\n" } else { "" });
        st.disk_buf.push(line);
        if !st.disk_timer {
            st.disk_timer = true;
            let me = self.me.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                if let Some(c) = me.upgrade() {
                    c.flush();
                }
            });
        }
    }

    fn note(&self, ch: &str, text: &str) {
        self.push(ch, text, true, "note");
    }

    /// The day's record on disk, a second at a time.
    fn flush(&self) {
        let text = {
            let mut st = self.st();
            st.disk_timer = false;
            if st.disk_buf.is_empty() {
                return;
            }
            std::mem::take(&mut st.disk_buf).concat()
        };
        let d = self.dir();
        let _ = std::fs::create_dir_all(&d);
        let day: String = js::iso_time(now()).chars().take(10).collect();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join(format!("console-{day}.log"))) {
            let _ = f.write_all(text.as_bytes());
        }
    }

    fn traffic_log(&self, rec: Map<String, Value>) {
        let d = self.dir();
        let _ = std::fs::create_dir_all(&d);
        let mut o = Map::new();
        o.insert("at".into(), json!(js::iso_time(now())));
        for (k, v) in rec {
            o.insert(k, v);
        }
        let b = scrub(&js::string_or_empty(o.get("body")));
        o.insert("body".into(), json!(b));
        let day: String = js::iso_time(now()).chars().take(10).collect();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join(format!("traffic-{day}.jsonl"))) {
            let _ = f.write_all(format!("{}\n", Value::Object(o)).as_bytes());
        }
    }

    fn feeder(&self, kind: &'static str, ch: &'static str) -> Arc<Mutex<Feeder>> {
        Arc::new(Mutex::new(Feeder { kind, ch, part: String::new(), gen: 0 }))
    }

    fn out_line(&self, f: &Feeder, line: &str, nl: bool) {
        let ch = if f.ch.is_empty() { channel_of(line, f.kind) } else { f.ch };
        self.push(ch, line, nl, "");
    }

    /// feeder.data: whole lines now, a part line after half a second.
    fn feed(&self, fd: &Arc<Mutex<Feeder>>, d: &str) {
        let mut f = fd.lock().unwrap_or_else(|e| e.into_inner());
        let s = format!("{}{}", f.part, d.replace("\r\n", "\n").replace('\r', "\n"));
        let mut lines: Vec<&str> = s.split('\n').collect();
        f.part = lines.pop().unwrap_or("").to_string();
        for l in lines {
            self.out_line(&f, l, true);
        }
        f.gen += 1;
        if !f.part.is_empty() {
            let (gen, me, fd) = (f.gen, self.me.clone(), fd.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                let Some(c) = me.upgrade() else { return };
                let mut f = fd.lock().unwrap_or_else(|e| e.into_inner());
                if f.gen == gen && !f.part.is_empty() {
                    let p = std::mem::take(&mut f.part);
                    c.out_line(&f, &p, false);
                }
            });
        }
    }

    fn feed_end(&self, fd: &Arc<Mutex<Feeder>>) {
        let mut f = fd.lock().unwrap_or_else(|e| e.into_inner());
        f.gen += 1;
        if !f.part.is_empty() {
            let p = std::mem::take(&mut f.part);
            self.out_line(&f, &p, true);
        }
    }

    // ---- logs written elsewhere, followed

    fn step_files(&self, cfg: &Value) -> Vec<(PathBuf, &'static str)> {
        let p = lab_dir(cfg).join("protocol");
        vec![(p.join("step-job.json"), "Lab step"), (p.join("job.json"), "Protocol step")]
    }

    /// lab-console.js sources: the Lab's Forge run while it runs, else Forge runs started elsewhere and written in the
    /// last quarter hour, running Lab steps, and the log being watched.
    fn sources(&self) -> Vec<(String, String, &'static str)> {
        let cfg = self.cfg();
        let mut out: Vec<(String, String, &'static str)> = vec![];
        let mut add = |f: String, label: String, kind: &'static str| {
            if !f.is_empty() && !out.iter().any(|x| x.0 == f) {
                out.push((f, label, kind));
            }
        };
        let live = forge_live(&self.brain, &cfg).ok().unwrap_or(Value::Null);
        let running = truthy(get(&live, "running"));
        let rec = js::read_json_strict(&lab_dir(&cfg).join("forge-live.json")).unwrap_or(Value::Null);
        if let (Some(Value::String(log)), true) = (get(&rec, "log").filter(|v| truthy(Some(v))), running) {
            add(log.clone(), format!("Forge run {}", js::string(get(&rec, "plan"))), "forge");
        }
        let dir = forge_dir(&cfg, &self.brain.machine);
        if !dir.is_empty() && !running {
            let fdir = Path::new(&dir).join("out").join("forge");
            let mut names: Vec<String> = std::fs::read_dir(&fdir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|x| forge_log_name(x)).collect()).unwrap_or_default();
            names.sort();
            let at = js::number(get(&rec, "at"));
            for f in names.iter().skip(names.len().saturating_sub(3)) {
                let Ok(m) = std::fs::metadata(fdir.join(f)) else { continue };
                let mt = ms_of(m.modified().ok());
                let born = ms_of(m.created().ok()).max(0.0);
                let born = if born > 0.0 { born } else { mt };
                let ours = truthy(get(&rec, "at")) && born >= at - 60e3 && born <= at + 15.0 * 60e3;
                if !ours && now() - mt < 15.0 * 60e3 {
                    add(js::ps(&fdir.join(f)), format!("Forge run {}", f.chars().skip(6).take(10).collect::<String>()), "forge");
                }
            }
        }
        for (f, label) in self.step_files(&cfg) {
            let j = js::read_json_strict(&f).unwrap_or(Value::Null);
            if get(&j, "state") == Some(&json!("running")) && truthy(get(&j, "log")) {
                let name = ["name", "step", "tool"].iter().map(|k| get(&j, k)).find(|v| truthy(*v)).map(|v| js::string(v)).unwrap_or_default();
                add(js::string(get(&j, "log")), format!("{label} {name}").trim().to_string(), "tool");
            }
        }
        let w = self.st().watch.clone();
        if !w.is_empty() {
            let base = Path::new(&w).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            add(w, format!("Watching {base}"), "tool");
        }
        out
    }

    /// lab-console.js follow: what each followed log added since the last look.
    fn follow(&self) {
        for (file, label, kind) in self.sources() {
            let Ok(m) = std::fs::metadata(&file) else { continue };
            let size = m.len();
            let known = self.st().files.get(&file).map(|(at, f)| (*at, f.clone()));
            let (mut at, fd) = match known {
                Some(x) => x,
                None => {
                    let fd = self.feeder(kind, "");
                    let at = size.saturating_sub(8192);
                    self.st().files.insert(file.clone(), (at, fd.clone()));
                    self.note("tool", &format!("— following {label} —"));
                    (at, fd)
                }
            };
            if size < at {
                at = 0;
            }
            if size == at {
                self.st().files.insert(file.clone(), (at, fd));
                continue;
            }
            let n = (size - at).min(256 * 1024);
            let mut buf = vec![0u8; n as usize];
            let read = std::fs::File::open(&file).and_then(|mut f| {
                use std::io::Seek;
                f.seek(std::io::SeekFrom::Start(at))?;
                f.read_exact(&mut buf)
            });
            if read.is_err() {
                continue;
            }
            self.st().files.insert(file.clone(), (at + n, fd.clone()));
            self.feed(&fd, &String::from_utf8_lossy(&buf));
        }
    }

    /// Logs under model-lab/out written in the last half hour, newest first.
    fn active_logs(&self) -> Vec<(PathBuf, f64)> {
        let dir = forge_dir(&self.cfg(), &self.brain.machine);
        if dir.is_empty() {
            return vec![];
        }
        let mut out = vec![];
        fn walk(d: &Path, depth: u32, out: &mut Vec<(PathBuf, f64)>, t: f64) {
            let Ok(r) = std::fs::read_dir(d) else { return };
            let mut ents: Vec<_> = r.flatten().collect();
            ents.sort_by_key(|e| e.file_name());
            for e in ents {
                let f = e.path();
                let Ok(ft) = e.file_type() else { continue };
                let name = e.file_name().to_string_lossy().to_lowercase();
                if ft.is_dir() && depth > 0 {
                    walk(&f, depth - 1, out, t);
                } else if ft.is_file() && (name.ends_with(".log") || name.ends_with(".txt")) {
                    let m = ms_of(std::fs::metadata(&f).ok().and_then(|m| m.modified().ok()));
                    if t - m < 30.0 * 60e3 {
                        out.push((f, m));
                    }
                }
            }
        }
        walk(&Path::new(&dir).join("out"), 3, &mut out, now());
        out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        out.truncate(20);
        out
    }

    // ---- the page

    fn door_file(&self) -> PathBuf {
        self.dir().join("rental-door.json")
    }

    /// The rented card's door: its address on this computer, while lab-door.mjs runs.
    fn door(&self) -> Option<(String, String)> {
        let d = js::read_json_strict(&self.door_file())?;
        let url = js::string_or_empty(get(&d, "url"));
        static URL: OnceLock<Regex> = OnceLock::new();
        if !re(&URL, r"(?-u)^http://127\.0\.0\.1:\d{2,5}$").is_match(&url) {
            return None;
        }
        let pid = js::number(get(&d, "pid"));
        if pid.is_nan() || pid <= 0.0 {
            return None;
        }
        if !(pid.fract() == 0.0 && pid <= u32::MAX as f64 && self.brain.outside.alive(pid as u32)) {
            let _ = std::fs::remove_file(self.door_file());
            return None;
        }
        let name = match get(&d, "name") {
            x if truthy(x) => js::string(x),
            _ => "the brain".into(),
        };
        Some((url, js::slice(&name, 60)))
    }

    /// Bob's own brain for "Use Bob's brain". Lightsmith's engine belongs to the chat desk and isn't asked from here,
    /// so it reads as Node's with no brain loaded.
    fn bob_brain(&self) -> (String, String, String) {
        (String::new(), String::new(), "Bob has no brain loaded right now. Say anything to him in the chat, then come back.".into())
    }

    fn target_url(&self) -> String {
        let (t, bob) = {
            let st = self.st();
            (st.target.clone(), st.bob_target)
        };
        if !t.is_empty() {
            return t;
        }
        if bob {
            let u = self.bob_brain().0;
            if !u.is_empty() {
                return u;
            }
        }
        self.door().map(|d| d.0).unwrap_or_default()
    }

    fn lab_jobs(&self) -> Vec<String> {
        let cfg = self.cfg();
        let mut out = vec![];
        for (f, label) in self.step_files(&cfg) {
            let j = js::read_json_strict(&f).unwrap_or(Value::Null);
            if get(&j, "state") == Some(&json!("running")) {
                let name = ["name", "step", "tool"].iter().map(|k| get(&j, k)).find(|v| truthy(*v)).map(|v| js::string(v)).unwrap_or_default();
                out.push(format!("{label} {name}").trim().to_string());
            }
        }
        out
    }

    fn buttons_file(&self) -> PathBuf {
        self.dir().join("buttons.json")
    }

    fn buttons(&self) -> Vec<Value> {
        match js::read_json_strict(&self.buttons_file()) {
            Some(Value::Array(a)) => a.into_iter().take(MAX_BUTTONS).collect(),
            _ => vec![],
        }
    }

    fn brains(&self) -> Vec<Value> {
        let cfg = self.cfg();
        crate::lab::lab_brains(&cfg, &self.brain.machine).into_iter().map(|b| json!({ "id": b["id"], "name": b["name"] })).collect()
    }

    /// lab-console.js waitingCalls: tool calls from the chat's last reply still wanting an answer.
    fn waiting_calls(st: &St) -> Vec<Value> {
        let Some(t) = st.talk.iter().rev().find(|x| x["who"] == "brain" && !truthy(get(x, "to"))) else { return vec![] };
        if truthy(get(t, "live")) {
            return vec![];
        }
        t["calls"].as_array().map(|a| a.iter().filter(|c| c.get("answer").is_none()).cloned().collect()).unwrap_or_default()
    }

    /// GET /api/lab/console: lab-console.js view.
    pub fn view(&self, since: f64, remote: bool, talk: f64) -> Value {
        self.follow();
        let door = self.door();
        let bob = self.bob_brain();
        let cfg = self.cfg();
        let live = forge_live(&self.brain, &cfg).ok().unwrap_or(Value::Null);
        let jobs = self.lab_jobs();
        let buttons = self.buttons();
        let brains = if remote { vec![] } else { self.brains() };
        let allowed = self.allowed();
        let st = self.st();
        let all: Vec<&Value> = st.entries.iter().filter(|e| e["seq"].as_f64().unwrap_or(0.0) > since).collect();
        let lines: Vec<Value> = all[all.len().saturating_sub(if all.len() > 3000 { 3000 } else { all.len() })..]
            .iter()
            .map(|e| {
                let mut o = e.as_object().cloned().unwrap_or_default();
                o.shift_remove("at");
                if remote {
                    let t = hide_paths(o["text"].as_str().unwrap_or(""));
                    o.insert("text".into(), json!(t));
                }
                Value::Object(o)
            })
            .collect();
        let target = if !st.target.is_empty() {
            if remote { "a server elsewhere".to_string() } else { st.target.clone() }
        } else if st.bob_target {
            if bob.1.is_empty() { "Bob's brain (not loaded now)".into() } else { format!("Bob's brain, {}", bob.1) }
        } else if let Some(d) = &door {
            format!("{} on the rented card", d.1)
        } else {
            String::new()
        };
        let rental = if truthy(get(&live, "running")) || truthy(get(&live, "podLeft")) {
            // forgeLive's answer has no "resumed", so Node's Boolean(live.resumed) is always false.
            json!({ "plan": live.get("plan"), "hours": live.get("hours"), "dollars": live.get("dollars"), "running": truthy(get(&live, "running")), "left": truthy(get(&live, "podLeft")), "door": door.as_ref().map(|d| d.1.clone()).unwrap_or_default(), "resumed": false })
        } else {
            Value::Null
        };
        let mut o = Map::new();
        o.insert("allowed".into(), json!(allowed));
        o.insert("local".into(), json!(!remote));
        o.insert("next".into(), json!(st.seq));
        o.insert("first".into(), st.entries.first().map(|e| e["seq"].clone()).unwrap_or(json!(0)));
        o.insert("lines".into(), json!(lines));
        o.insert("server".into(), json!({ "state": "off" }));
        o.insert("target".into(), json!(target));
        o.insert("bob".into(), json!({ "on": st.bob_target, "ready": !bob.0.is_empty(), "name": bob.1, "why": bob.2 }));
        o.insert("relay".into(), json!(if remote { String::new() } else { st.relay.clone().unwrap_or_default() }));
        o.insert("job".into(), st.job.as_ref().map(|j| json!({ "label": if remote { hide_paths(&j.label) } else { j.label.clone() }, "at": js::num(j.at) })).unwrap_or(Value::Null));
        o.insert("replying".into(), json!(st.reply.is_some()));
        o.insert("hold".into(), json!(st.hold));
        o.insert("toJob".into(), json!(st.to_job));
        o.insert("labJobs".into(), json!(jobs));
        o.insert("pending".into(), if remote { json!([]) } else { json!(st.pending.iter().map(|(id, p)| json!({ "id": id, "method": p.method, "url": p.url, "body": p.body })).collect::<Vec<_>>()) });
        o.insert("rental".into(), rental);
        o.insert("setup".into(), st.setup.clone());
        o.insert("talkRev".into(), json!(st.talk_rev));
        if talk != st.talk_rev as f64 {
            let t: Vec<Value> = if remote {
                st.talk.iter().map(|t| {
                    let mut t = t.clone();
                    t["text"] = json!(hide_paths(t["text"].as_str().unwrap_or("")));
                    t
                }).collect()
            } else {
                st.talk.clone()
            };
            o.insert("talk".into(), json!(t));
        }
        o.insert("waiting".into(), json!(Self::waiting_calls(&st).iter().map(|c| c["id"].clone()).collect::<Vec<_>>()));
        o.insert("buttons".into(), json!(buttons));
        o.insert("brains".into(), json!(brains));
        o.insert("history".into(), if remote { json!({ "server": [], "chat": [] }) } else { json!({ "server": st.history_server, "chat": st.history_chat }) });
        Value::Object(o)
    }

    fn engine_found(&self, engine: &str) -> bool {
        // engineExe: '' is lab.tools().server (the Lab's own pick); the others look with that engine picked.
        let mut cfg = self.cfg();
        if !engine.is_empty() {
            cfg["labEngine"] = json!(engine);
        }
        crate::place::lab_server_found(&cfg, &self.brain.machine)
    }

    /// lab-console.js engines: the engines a load can use and whether each is here.
    pub fn engines(&self) -> Value {
        let list = [("", "The one Bob's brains use"), ("brainengine", "Brain Engine"), ("llamacpp", "Plain llama.cpp")];
        json!(list.iter().map(|(id, name)| json!({ "id": id, "name": name, "found": self.engine_found(id) })).collect::<Vec<_>>())
    }

    // ---- small changes

    pub fn allow(&self, on: bool) -> Out<Value> {
        crate::config::Settings::open(&self.brain.home, &self.brain.machine).save(&json!({ "labConsole": on })).map_err(|e| Fail::Words(e.to_string()))?;
        if !on {
            self.stop();
            self.stop_reply();
        }
        Ok(json!({ "allowed": self.allowed() }))
    }

    pub fn clear(&self) -> Value {
        self.st().entries.clear();
        json!({ "cleared": true })
    }

    pub fn save_setup(&self, x: &Value) -> Value {
        let s = {
            let mut st = self.st();
            st.setup = clean_setup(x, &st.setup);
            st.setup.clone()
        };
        let _ = write_json(&self.dir().join("setup.json"), &s);
        json!({ "setup": s })
    }

    fn say(&self, st: &mut St, who: &str, text: &str, more: &[(&str, Value)]) -> u64 {
        let n = st.talk.last().map(|t| t["n"].as_u64().unwrap_or(0)).unwrap_or(0) + 1;
        let mut t = json!({ "n": n, "who": who, "text": text, "think": "", "calls": [], "to": "", "live": false });
        for (k, v) in more {
            t[*k] = v.clone();
        }
        st.talk.push(t);
        if st.talk.len() > 300 {
            st.talk.remove(0);
        }
        st.talk_rev += 1;
        n
    }

    pub fn say_error(&self, text: &str) {
        let mut st = self.st();
        self.say(&mut st, "error", text, &[]);
    }

    fn turn_mut(st: &mut St, n: u64) -> Option<&mut Value> {
        st.talk.iter_mut().find(|t| t["n"].as_u64() == Some(n))
    }

    pub fn new_chat(&self) -> Value {
        self.stop_reply();
        let mut st = self.st();
        st.messages.clear();
        st.talk.clear();
        st.talk_rev += 1;
        json!({ "ok": true })
    }

    pub fn set_to_job(&self, on: bool) -> Value {
        self.st().to_job = on;
        json!({ "toJob": on })
    }

    pub fn set_hold(&self, on: bool) -> Out<Value> {
        self.must()?;
        let mut st = self.st();
        st.hold = on;
        if !on {
            for p in st.pending.values() {
                let _ = p.tell.send(Decision { send: true, ..Default::default() });
            }
        }
        Ok(json!({ "hold": on }))
    }

    pub fn decide(&self, id: Option<&Value>, send: bool, body: Option<String>) -> Out<Value> {
        let n = js::number(id);
        let st = self.st();
        let Some(p) = (n.fract() == 0.0 && n >= 0.0).then(|| st.pending.get(&(n as u64))).flatten() else { return words("That request isn't held any more.") };
        if send {
            if let Some(b) = &body {
                static OBJ: OnceLock<Regex> = OnceLock::new();
                if re(&OBJ, r"^\s*[\[{]").is_match(&p.body) && serde_json::from_str::<Value>(b).is_err() {
                    return words("That isn't readable JSON yet. Fix it, or Drop the request.");
                }
            }
        }
        let _ = p.tell.send(if send { Decision { send: true, body, ..Default::default() } } else { Decision { drop: true, ..Default::default() } });
        Ok(json!({ "ok": true }))
    }

    // ---- buttons

    pub fn add_button(&self, add: &Value) -> Out<Value> {
        let s = |k: &str| match get(add, k) {
            None => String::new(),
            x => js::string(x),
        };
        static BREAKS: OnceLock<Regex> = OnceLock::new();
        let label = js::slice(js::trim(&re(&BREAKS, "[\r\n]+").replace_all(&s("label"), " ")), 30);
        let side = if matches!(get(add, "side").and_then(Value::as_str), Some("chat" | "model")) { "chat" } else { "server" };
        let line = js::trim(&s("line")).to_string();
        if label.is_empty() {
            return words("Give the button a name.");
        }
        parse_line(&line)?;
        if line.is_empty() {
            return words("Type the command the button runs.");
        }
        let mut list = self.buttons();
        if list.len() >= MAX_BUTTONS {
            return words(format!("{MAX_BUTTONS} buttons at most."));
        }
        list.push(json!({ "label": label, "side": side, "line": line }));
        write_json(&self.buttons_file(), &json!(list)).map_err(|e| Fail::Words(e.to_string()))?;
        Ok(json!({ "buttons": list }))
    }

    pub fn remove_button(&self, i: i64) -> Out<Value> {
        let mut list = self.buttons();
        if i < 0 || i as usize >= list.len() || !truthy(list.get(i as usize)) {
            return words("There's no such button.");
        }
        list.remove(i as usize);
        write_json(&self.buttons_file(), &json!(list)).map_err(|e| Fail::Words(e.to_string()))?;
        Ok(json!({ "buttons": list }))
    }

    pub fn press_button(&self, i: i64) -> Out<Value> {
        let list = self.buttons();
        let Some(b) = (i >= 0).then(|| list.get(i as usize)).flatten().filter(|b| truthy(Some(b))) else { return words("There's no such button.") };
        let side = js::string(get(b, "side"));
        let line = js::string(get(b, "line"));
        self.send(&side, &line)
    }

    // ---- input

    /// lab-console.js send: one line from either side.
    pub fn send(&self, side: &str, text: &str) -> Out<Value> {
        let chat = side == "chat" || side == "model";
        let line = text.trim_end_matches(['\r', '\n']).to_string();
        {
            let mut st = self.st();
            let h = if chat { &mut st.history_chat } else { &mut st.history_server };
            if !js::trim(&line).is_empty() && h.last() != Some(&line) {
                h.push(line.clone());
                if h.len() > 100 {
                    h.remove(0);
                }
            }
        }
        if chat {
            return self.model_say(&line);
        }
        let to_job = {
            let st = self.st();
            st.job.is_some() && (st.to_job || side == "tool")
        };
        if to_job {
            return self.tool_command(&line);
        }
        self.server_command(&line)
    }

    fn server_command(&self, line: &str) -> Out<Value> {
        let w = parse_line(line)?;
        let verb = w.first().map(String::as_str).unwrap_or("");
        let rest = &w[w.len().min(1)..];
        if ["node", "python", "forge", "stop"].contains(&verb) {
            return self.tool_command(line);
        }
        self.push("server", &format!("> {line}"), true, "cmd");
        if verb.is_empty() {
            return Ok(json!({ "ok": true }));
        }
        match verb {
            "help" => {
                for l in help_lines() {
                    self.note("server", l);
                }
                return Ok(json!({ "ok": true }));
            }
            "clear" => return Ok(self.clear()),
            "status" => {
                self.status();
                return Ok(json!({ "ok": true }));
            }
            "watch" => return self.watch_cmd(rest.first().map(String::as_str)),
            _ => {}
        }
        self.must()?;
        match verb {
            "load" => self.load(rest),
            "unload" => Ok(self.unload()),
            "hold" => {
                let on = rest.first().map(String::as_str) != Some("off");
                {
                    let mut st = self.st();
                    st.hold = on;
                }
                self.note("server", if on { "Holding each request from a tool: read it, fix it, then Send or Drop." } else { "Requests go straight through." });
                if !on {
                    for p in self.st().pending.values() {
                        let _ = p.tell.send(Decision { send: true, ..Default::default() });
                    }
                }
                Ok(json!({ "hold": on }))
            }
            "target" => {
                let u = rest.first().cloned().unwrap_or_default();
                if u == "off" || u.is_empty() {
                    self.st().target.clear();
                    self.note("server", "The relay has no server now.");
                    return Ok(json!({ "ok": true }));
                }
                static HTTPS: OnceLock<Regex> = OnceLock::new();
                static LOCAL: OnceLock<Regex> = OnceLock::new();
                if !re(&HTTPS, r#"^https://[\w.-]+(:\d+)?(/[^\s"'<>]*)?$"#).is_match(&u) && !re(&LOCAL, r#"^http://(127\.0\.0\.1|localhost)(:\d+)?(/[^\s"'<>]*)?$"#).is_match(&u) {
                    return words("A target is an https link, or http on this computer (127.0.0.1).");
                }
                {
                    let mut st = self.st();
                    st.target = u.trim_end_matches('/').to_string();
                    st.bob_target = false;
                }
                let relay = self.start_relay()?;
                let t = self.st().target.clone();
                self.note("server", &format!("The relay now goes to {t}. Tools use {relay}."));
                Ok(json!({ "ok": true }))
            }
            "health" => self.ask("GET", "/health", ""),
            "props" => self.ask("GET", "/props", ""),
            "slots" => self.ask("GET", "/slots", ""),
            "models" => self.ask("GET", "/v1/models", ""),
            "get" => {
                let p = rest.first().cloned().unwrap_or_default();
                if !p.starts_with('/') || p.chars().any(js::is_js_space) {
                    return words("get /path, like get /props.");
                }
                self.ask("GET", &p, "")
            }
            "post" => {
                let p = rest.first().cloned().unwrap_or_default();
                if !p.starts_with('/') || p.chars().any(js::is_js_space) {
                    return words("post /path {json}, like post /tokenize {\"content\":\"hello\"}.");
                }
                let body = rest[1.min(rest.len())..].join(" ");
                if serde_json::from_str::<Value>(if body.is_empty() { "{}" } else { &body }).is_err() {
                    return words("That body isn't readable JSON.");
                }
                self.ask("POST", &p, if body.is_empty() { "{}" } else { &body })
            }
            "pods" => self.run_command(&["forge".into(), "--status".into()], "forge --status"),
            "kill" => {
                let Some(p) = rest.first().filter(|p| !p.is_empty()) else { return words("Name the pod: kill <podId>. \"pods\" lists them.") };
                let w = vec!["forge".to_string(), "--kill".into(), p.clone()];
                self.run_command(&w, &w.join(" "))
            }
            v => words(format!("\"{v}\" isn't a command here. Type help: server commands, and node, python or forge.")),
        }
    }

    fn status(&self) {
        let seq = self.st().seq as f64;
        let v = self.view(seq, false, -1.0);
        self.note("server", "No brain is loaded here.");
        let (relay, target, hold) = {
            let st = self.st();
            (st.relay.clone(), st.target.clone(), st.hold)
        };
        let relay_line = match relay {
            Some(u) => format!("{u} → {}", if target.is_empty() { "nothing yet".to_string() } else { target }),
            None => "not started".into(),
        };
        self.note("server", &format!("Relay: {relay_line}{}.", if hold { ", holding each request" } else { "" }));
        let job = self.st().job.as_ref().map(|j| j.label.clone());
        self.note("server", &match job {
            Some(l) => format!("Running: {l}"),
            None => "No command is running.".into(),
        });
        if !v["rental"].is_null() {
            let r = &v["rental"];
            self.note("server", &format!("Forge run {} on a rented card, caps {} hours or ${}.", js::string(r.get("plan")), js::string(r.get("hours")), js::string(r.get("dollars"))));
        }
    }

    fn watch_cmd(&self, arg: Option<&str>) -> Out<Value> {
        let logs = self.active_logs();
        if arg == Some("off") {
            self.st().watch.clear();
            self.note("server", "Not following another log.");
            return Ok(json!({ "ok": true }));
        }
        let Some(arg) = arg.filter(|a| !a.is_empty()) else {
            if logs.is_empty() {
                self.note("server", "No log in the model-lab out folder changed in the last half hour.");
            }
            for (i, (f, m)) in logs.iter().enumerate() {
                self.note("server", &format!("  {}  {}  ({} min ago)", i + 1, f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), js::round((now() - m) / 60e3)));
            }
            return Ok(json!({ "logs": logs.len() }));
        };
        let n = js::str_number(arg);
        let pick = if n.fract() == 0.0 && n >= 1.0 { logs.get(n as usize - 1) } else { None }.or_else(|| logs.iter().find(|(f, _)| f.file_name().is_some_and(|x| x.to_string_lossy() == arg)));
        let Some((f, _)) = pick else { return words("No such log. Type watch to list them.") };
        let f = js::ps(f);
        {
            let mut st = self.st();
            st.watch = f.clone();
            st.files.remove(&f);
        }
        self.follow();
        Ok(json!({ "ok": true }))
    }

    /// "load <brain>": the brains here are listed, and a name is looked up, as Node does; loading one is not ported.
    fn load(&self, w: &[String]) -> Out<Value> {
        let ci = w.iter().position(|x| x == "--ctx");
        let ctx = ci.map(|i| js::round(js::number(w.get(i + 1).map(|s| json!(s)).as_ref()))).unwrap_or(8192.0);
        if ctx.is_nan() || !(512.0..=262144.0).contains(&ctx) {
            return words("--ctx is a number from 512 to 262144.");
        }
        let name = w.iter().enumerate().filter(|(i, x)| !x.starts_with("--") && !ci.is_some_and(|c| *i == c + 1)).map(|(_, x)| x.as_str()).collect::<Vec<_>>().join(" ");
        let name = js::trim(&name).to_lowercase();
        let brains = self.brains();
        if name.is_empty() {
            let names: Vec<String> = brains.iter().map(|b| js::string(get(b, "name"))).collect();
            self.note("server", &if names.is_empty() { "No brains here yet. Get one in Get models.".to_string() } else { format!("Brains here: {}", names.join(", ")) });
            return Ok(json!({ "ok": true }));
        }
        let low = |b: &Value, k: &str| js::string(get(b, k)).to_lowercase();
        let found = brains.iter().find(|b| low(b, "id") == name).or_else(|| brains.iter().find(|b| low(b, "name") == name)).or_else(|| brains.iter().find(|b| low(b, "name").contains(&name)));
        if found.is_none() {
            return words(format!("No brain here is called \"{name}\". Type load to list them."));
        }
        if self.cfg().get("session") == Some(&json!("light")) {
            return words("Gaming is on, so nothing loads on the card. Switch the session to Normal first.");
        }
        Err(Fail::NotPorted("loading a brain here for the console (lab-test.js startServer)".into()))
    }

    /// The Load model locally window.
    pub fn load_form(&self, b: &Value) -> Out<Value> {
        let id = js::string(get(b, "brain").or(Some(&json!(""))));
        if !self.brains().iter().any(|x| js::string(get(x, "id")) == id) {
            return words("Pick a brain.");
        }
        // Node keeps the window's context and processor choice in Set up before it loads.
        let (ctx0, cpu0) = {
            let st = self.st();
            (st.setup["ctx"].clone(), st.setup["cpuOk"].clone())
        };
        let ctx = js::number(Some(get(b, "ctx").unwrap_or(&ctx0)));
        let cpu = get(b, "cpuOk").unwrap_or(&cpu0) != &json!(false);
        // A number that isn't one goes back to its default, as cleanSetup does with Number's NaN.
        self.save_setup(&json!({ "ctx": if ctx.is_finite() { js::num(ctx) } else { json!("NaN") }, "cpuOk": cpu }));
        let ctx = js::string(Some(&self.st().setup["ctx"]));
        let mut w = vec![id, "--ctx".to_string(), ctx];
        if truthy(get(b, "unload")) {
            w.push("--unload".into());
        }
        self.load(&w)
    }

    pub fn unload(&self) -> Value {
        self.note("server", "Nothing is loaded here.");
        json!({ "stopped": false })
    }

    pub fn use_bob(&self, on: bool) -> Out<Value> {
        if !on {
            self.st().bob_target = false;
            self.note("server", "The Chat and tools no longer use Bob's brain.");
            return Ok(json!({ "bob": false }));
        }
        self.must()?;
        let b = self.bob_brain();
        if b.0.is_empty() {
            return words(b.2);
        }
        Err(Fail::NotPorted("Use Bob's brain while he has one loaded".into()))
    }

    // ---- the relay

    /// startRelay: a server on 127.0.0.1 only, on a port the system picks.
    fn start_relay(&self) -> Out<String> {
        if let Some(u) = self.st().relay.clone() {
            return Ok(u);
        }
        let l = TcpListener::bind("127.0.0.1:0").map_err(|e| Fail::Words(e.to_string()))?;
        let url = format!("http://127.0.0.1:{}", l.local_addr().map_err(|e| Fail::Words(e.to_string()))?.port());
        self.st().relay = Some(url.clone());
        let me = self.me.clone();
        std::thread::Builder::new()
            .name("lab-relay".into())
            .spawn(move || {
                for s in l.incoming() {
                    let Some(c) = me.upgrade() else { break };
                    let Ok(s) = s else { continue };
                    std::thread::spawn(move || {
                        let mut w = s.try_clone().ok();
                        if let Err(e) = c.relay_one(s) {
                            if let Some(w) = w.as_mut() {
                                let b = json!({ "error": e }).to_string();
                                let _ = w.write_all(format!("HTTP/1.1 502 Bad Gateway\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len()).as_bytes());
                            }
                        }
                    });
                }
            })
            .map_err(|e| Fail::Words(e.to_string()))?;
        Ok(url)
    }

    fn relay_one(&self, s: TcpStream) -> Result<(), String> {
        let mut out = s.try_clone().map_err(|e| e.to_string())?;
        let mut r = BufReader::new(s);
        let mut first = String::new();
        r.read_line(&mut first).map_err(|e| e.to_string())?;
        let mut it = first.split_whitespace();
        let (method, url) = (it.next().unwrap_or("GET").to_string(), it.next().unwrap_or("/").to_string());
        let mut headers: Vec<(String, String)> = vec![];
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).map_err(|e| e.to_string())? == 0 {
                break;
            }
            let h = h.trim_end_matches(['\r', '\n']);
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        let hv = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let mut raw = vec![];
        if let Some(n) = hv("content-length").and_then(|v| v.parse::<usize>().ok()) {
            raw.resize(n, 0);
            r.read_exact(&mut raw).map_err(|e| e.to_string())?;
        } else if hv("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
            loop {
                let mut l = String::new();
                r.read_line(&mut l).map_err(|e| e.to_string())?;
                let n = usize::from_str_radix(l.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
                if n == 0 {
                    break;
                }
                let mut c = vec![0u8; n + 2];
                r.read_exact(&mut c).map_err(|e| e.to_string())?;
                raw.extend_from_slice(&c[..n]);
            }
        }
        let mut body = String::from_utf8_lossy(&raw).into_owned();
        let target = self.target_url();
        let mine = hv("x-lab-console").as_deref() == Some("1");
        let id = {
            let mut st = self.st();
            st.req_seq += 1;
            st.req_seq
        };
        let who = if mine { "you" } else { "a tool" };
        if target.is_empty() {
            let b = json!({ "error": "No server is loaded in the Lab console." }).to_string();
            let _ = out.write_all(format!("HTTP/1.1 503 Service Unavailable\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len()).as_bytes());
            self.push("traffic", &format!("→ #{id} {method} {url} from {who}: no server to send it to"), true, "error");
            return Ok(());
        }
        let fwd: Vec<(String, String)> = headers.iter().filter(|(k, _)| !["host", "connection", "content-length", "x-lab-console", "accept-encoding"].contains(&k.as_str())).cloned().collect();
        static KEYISH: OnceLock<Regex> = OnceLock::new();
        let keyed = fwd.iter().any(|(k, _)| re(&KEYISH, "(?i)auth|token|key").is_match(k));
        self.push("traffic", &format!("→ #{id} {method} {url} from {who}{}", if keyed { " (with a key, hidden)" } else { "" }), true, "sent");
        if !body.is_empty() {
            self.push("traffic", &cut_text(&pretty(&body)), true, "sent");
        }
        let mut rec = Map::new();
        rec.insert("id".into(), json!(id));
        rec.insert("dir".into(), json!("sent"));
        rec.insert("method".into(), json!(method));
        rec.insert("url".into(), json!(url));
        rec.insert("headers".into(), hide_headers(&fwd));
        rec.insert("body".into(), json!(body));
        self.traffic_log(rec);
        let holding = self.st().hold && !mine && ["POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str());
        if holding {
            let (tx, rx) = channel();
            self.st().pending.insert(id, Pending { method: method.clone(), url: url.clone(), body: body.clone(), tell: tx });
            self.note("traffic", &format!("#{id} is held. Read it, fix it, then Send or Drop."));
            let d = loop {
                match rx.recv_timeout(Duration::from_millis(300)) {
                    Ok(d) => break d,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        // The tool gave up: its connection closed.
                        let mut b = [0u8; 1];
                        let _ = out.set_nonblocking(true);
                        let gone = matches!(out.peek(&mut b), Ok(0));
                        let _ = out.set_nonblocking(false);
                        if gone {
                            break Decision { drop: true, gone: true, ..Default::default() };
                        }
                    }
                    Err(_) => break Decision { drop: true, ..Default::default() },
                }
            };
            self.st().pending.remove(&id);
            if d.drop || !d.send {
                self.note("traffic", &format!("#{id} {}.", if d.gone { "was given up by the tool" } else { "dropped" }));
                if !d.gone {
                    let b = json!({ "error": "Dropped in the Lab console." }).to_string();
                    let _ = out.write_all(format!("HTTP/1.1 499 Dropped\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len()).as_bytes());
                }
                return Ok(());
            }
            if let Some(nb) = d.body {
                let same = match (serde_json::from_str::<Value>(&nb), serde_json::from_str::<Value>(&body)) {
                    (Ok(a), Ok(b)) => same_json(&a, &b),
                    _ => nb == body,
                };
                if !same {
                    body = nb;
                    self.push("traffic", &format!("→ #{id} sent as edited:"), true, "sent");
                    self.push("traffic", &cut_text(&pretty(&body)), true, "sent");
                    let mut rec = Map::new();
                    rec.insert("id".into(), json!(id));
                    rec.insert("dir".into(), json!("sent-edited"));
                    rec.insert("method".into(), json!(method));
                    rec.insert("url".into(), json!(url));
                    rec.insert("body".into(), json!(body));
                    self.traffic_log(rec);
                }
            }
        }
        let t0 = now();
        let cut = Cut::new();
        if mine {
            if let Some(rp) = self.st().reply.as_mut() {
                rp.cut = Some(cut.clone());
            }
        }
        let send_body = if ["GET", "HEAD"].contains(&method.as_str()) { Vec::new() } else { body.clone().into_bytes() };
        let full = format!("{target}{url}");
        let opened = if full.starts_with("http://127.0.0.1:") || full.starts_with("http://localhost:") {
            Plain.send(&method, &full, &fwd, &send_body, &cut)
        } else {
            crate::outside::Curl.send(&method, &full, &fwd, &send_body, &cut)
        };
        let mut o = match opened {
            Ok(o) => o,
            Err(e) => {
                self.push("traffic", &format!("← #{id} failed: {e}"), true, "error");
                let mut rec = Map::new();
                rec.insert("id".into(), json!(id));
                rec.insert("dir".into(), json!("back"));
                rec.insert("error".into(), json!(e));
                self.traffic_log(rec);
                // Lightsmith's rule: before a server is called lost, /health is asked (a connect timeout only).
                self.health_note(&target);
                let b = json!({ "error": e }).to_string();
                let _ = out.write_all(format!("HTTP/1.1 502 Bad Gateway\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len()).as_bytes());
                return Ok(());
            }
        };
        let ct = o.header("content-type").unwrap_or("application/json").to_string();
        let _ = out.write_all(format!("HTTP/1.1 {} {}\r\ncontent-type: {ct}\r\nconnection: close\r\n\r\n", o.status, reason(o.status)).as_bytes());
        let sse = ct.to_ascii_lowercase().contains("event-stream");
        self.push("traffic", &format!("← #{id} {}{}", o.status, if sse { ", streaming" } else { "" }), true, "back");
        static CHAT: OnceLock<Regex> = OnceLock::new();
        let is_chat = o.status < 300 && re(&CHAT, "chat|completion").is_match(&url);
        let turn: Option<u64> = if !is_chat {
            None
        } else if mine {
            self.st().reply.as_ref().map(|r| r.turn)
        } else if self.st().setup["toolReplies"] == json!(true) {
            let mut st = self.st();
            Some(self.say(&mut st, "brain", "", &[("to", json!(format!("#{id}"))), ("live", json!(true))]))
        } else {
            None
        };
        let mut said = String::new();
        let mut raw_back: Vec<u8> = vec![];
        let mut calls: BTreeMap<i64, (String, String, String)> = BTreeMap::new();
        let mut thinking = false;
        let mut buf = String::new();
        let model = |st: &mut St, t: &str, think: bool, said: &mut String, thinking: &mut bool| {
            if t.is_empty() {
                return;
            }
            if think {
                *thinking = true;
            } else {
                said.push_str(t);
            }
            if let Some(n) = turn {
                if let Some(tv) = Self::turn_mut(st, n) {
                    let k = if think { "think" } else { "text" };
                    let cur = tv[k].as_str().unwrap_or("").to_string();
                    tv[k] = json!(format!("{cur}{t}"));
                }
                st.talk_rev += 1;
            }
        };
        let mut chunk = [0u8; 8192];
        let mut cut_off = None;
        loop {
            match o.body.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    raw_back.extend_from_slice(&chunk[..n]);
                    let _ = out.write_all(&chunk[..n]);
                    if sse {
                        buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        let mut parts: Vec<String> = buf.split('\n').map(str::to_string).collect();
                        buf = parts.pop().unwrap_or_default();
                        let mut st = self.st();
                        for l in parts {
                            let l = l.trim();
                            let Some(d) = l.strip_prefix("data:").map(str::trim) else { continue };
                            if d == "[DONE]" {
                                continue;
                            }
                            let Ok(j) = serde_json::from_str::<Value>(d) else { continue };
                            let delta = js::at(&j, &["choices", "0", "delta"]).cloned().or_else(|| j.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("delta")).cloned()).unwrap_or(json!({}));
                            model(&mut st, &js::string_or_empty(get(&delta, "reasoning_content")), true, &mut said, &mut thinking);
                            let c = if truthy(get(&delta, "content")) { js::string(get(&delta, "content")) } else { js::string_or_empty(get(&j, "content")) };
                            model(&mut st, &c, false, &mut said, &mut thinking);
                            for tc in get(&delta, "tool_calls").and_then(Value::as_array).cloned().unwrap_or_default() {
                                let k = get(&tc, "index").and_then(Value::as_i64).unwrap_or(0);
                                let e = calls.entry(k).or_default();
                                if truthy(get(&tc, "id")) {
                                    e.0 = js::string(get(&tc, "id"));
                                }
                                if let Some(n) = js::at(&tc, &["function", "name"]).filter(|v| truthy(Some(v))) {
                                    e.1.push_str(&js::string(Some(n)));
                                }
                                if let Some(a) = js::at(&tc, &["function", "arguments"]).filter(|v| truthy(Some(v))) {
                                    e.2.push_str(&js::string(Some(a)));
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    cut_off = Some(e.to_string());
                    break;
                }
            }
        }
        if let Some(e) = cut_off {
            self.push("traffic", &format!("← #{id} cut off: {e}"), true, "error");
        }
        drop(out);
        let raw_text = String::from_utf8_lossy(&raw_back).into_owned();
        if !sse && re(&CHAT, "chat|completion").is_match(&url) {
            if let Ok(j) = serde_json::from_str::<Value>(&raw_text) {
                let m = j.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).cloned().unwrap_or(json!({}));
                let mut st = self.st();
                model(&mut st, &js::string_or_empty(get(&m, "reasoning_content")), true, &mut said, &mut thinking);
                let c = if truthy(get(&m, "content")) { js::string(get(&m, "content")) } else { js::string_or_empty(get(&j, "content")) };
                model(&mut st, &c, false, &mut said, &mut thinking);
                for (i, c) in get(&m, "tool_calls").and_then(Value::as_array).cloned().unwrap_or_default().iter().enumerate() {
                    calls.insert(i as i64, (js::string_or_empty(get(c, "id")), js::string_or_empty(js::at(c, &["function", "name"])), js::string_or_empty(js::at(c, &["function", "arguments"]))));
                }
            }
        }
        let call_list: Vec<Value> = calls.values().enumerate().map(|(i, (cid, name, args))| json!({ "id": if cid.is_empty() { format!("call_{id}_{i}") } else { cid.clone() }, "name": name, "args": js::slice(args, 20000) })).collect();
        if let Some(n) = turn {
            let mut st = self.st();
            if let Some(tv) = Self::turn_mut(&mut st, n) {
                tv["calls"] = json!(call_list);
                tv["live"] = json!(false);
                if said.is_empty() && !thinking && call_list.is_empty() && o.status >= 300 {
                    tv["who"] = json!("error");
                }
            }
            st.talk_rev += 1;
        }
        for c in &call_list {
            self.push("traffic", &format!("[calls {}({})]", js::string(get(c, "name")), js::slice(&js::string(get(c, "args")), 2000)), true, "back");
        }
        self.push("traffic", &if sse { cut_text(if said.is_empty() { &raw_text } else { &said }) } else { cut_text(&pretty(&raw_text)) }, true, "back");
        self.push("traffic", &format!("← #{id} done in {:.1} s, {} KB", (now() - t0) / 1000.0, js::num_text(js::round(raw_text.len() as f64 / 102.4) / 10.0)), true, "back");
        let mut rec = Map::new();
        rec.insert("id".into(), json!(id));
        rec.insert("dir".into(), json!("back"));
        rec.insert("status".into(), json!(o.status));
        rec.insert("body".into(), json!(raw_text));
        self.traffic_log(rec);
        if mine {
            if let Some(rp) = self.st().reply.as_mut() {
                rp.text = said;
                rp.calls = call_list;
            }
        }
        Ok(())
    }

    /// Whether the server still answers /health (a connect timeout, no whole-request timeout), as a note.
    fn health_note(&self, target: &str) {
        let url = format!("{target}/health");
        let cut = Cut::new();
        let ok = if url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:") { Plain.send("GET", &url, &[], &[], &cut) } else { crate::outside::Curl.send("GET", &url, &[], &[], &cut) }.is_ok_and(|o| o.status < 500);
        self.note("traffic", if ok { "The server still answers /health." } else { "The server doesn't answer /health." });
    }

    /// ask: a request from the server side, through the relay, so it is on the record like any other.
    fn ask(&self, method: &str, url: &str, body: &str) -> Out<Value> {
        if self.target_url().is_empty() {
            return words("No server is loaded. load <brain> first, or target <link>.");
        }
        let relay = self.start_relay()?;
        let cut = Cut::new();
        let h = vec![("content-type".to_string(), "application/json".to_string()), ("x-lab-console".to_string(), "1".to_string())];
        let mut o = Plain.send(method, &format!("{relay}{url}"), &h, if method == "GET" { &[] } else { body.as_bytes() }, &cut).map_err(Fail::Words)?;
        let mut sink = vec![];
        let _ = o.body.read_to_end(&mut sink);
        Ok(json!({ "status": o.status }))
    }

    // ---- the chat

    fn chat_tools(&self) -> Out<Value> {
        match self.st().setup["tools"].as_str() {
            Some("practice") => Ok(practice_tools()),
            Some("bob") => Err(Fail::NotPorted("the Chat with Bob's own tools (Node's tool table)".into())),
            _ => Ok(json!([])),
        }
    }

    fn model_say(&self, line: &str) -> Out<Value> {
        let t = js::trim(line).to_string();
        self.must()?;
        if t.is_empty() {
            return Ok(json!({ "ok": true }));
        }
        if self.target_url().is_empty() {
            return words("No brain is loaded. Press Load model locally, or Open rental.");
        }
        if self.st().reply.is_some() {
            return words("It's still answering. Press Stop first.");
        }
        let wait = Self::waiting_calls(&self.st());
        if let Some(w) = wait.first() {
            return self.tool_answer(&js::string(get(w, "id")), &t);
        }
        {
            let mut st = self.st();
            self.say(&mut st, "you", &t, &[]);
            st.messages.push(json!({ "role": "user", "content": t }));
        }
        self.ask_for_reply()
    }

    /// toolAnswer: the answer typed for a call the brain made (the Chat never runs a tool itself).
    pub fn tool_answer(&self, call_id: &str, text: &str) -> Out<Value> {
        self.must()?;
        {
            let mut st = self.st();
            let found = st.talk.iter_mut().rev().find(|x| x["who"] == "brain" && !truthy(get(x, "to")) && x["calls"].as_array().is_some_and(|a| a.iter().any(|c| c["id"] == call_id)));
            let Some(turn) = found else { return words("That tool call has its answer already.") };
            let call = turn["calls"].as_array_mut().and_then(|a| a.iter_mut().find(|c| c["id"] == call_id)).unwrap();
            if call.get("answer").is_some() {
                return words("That tool call has its answer already.");
            }
            let ans = js::slice(text, 20000);
            call["answer"] = json!(ans);
            let (cid, name) = (call["id"].clone(), call["name"].clone());
            st.talk_rev += 1;
            st.messages.push(json!({ "role": "tool", "tool_call_id": cid, "name": name, "content": ans }));
            if !Self::waiting_calls(&st).is_empty() {
                return Ok(json!({ "ok": true, "waiting": true }));
            }
        }
        self.ask_for_reply()
    }

    fn ask_for_reply(&self) -> Out<Value> {
        if self.target_url().is_empty() {
            return words("No brain is loaded. Press Load model locally, or Open rental.");
        }
        let tools = self.chat_tools()?;
        let body = {
            let st = self.st();
            chat_body(&st.setup, &st.messages, &tools).to_string()
        };
        let relay = self.start_relay()?;
        let turn = {
            let mut st = self.st();
            let n = self.say(&mut st, "brain", "", &[("live", json!(true))]);
            st.reply = Some(Chatting { turn: n, cut: None, text: String::new(), calls: vec![] });
            n
        };
        let me = self.arc();
        std::thread::spawn(move || {
            let cut = Cut::new();
            let h = vec![("content-type".to_string(), "application/json".to_string()), ("x-lab-console".to_string(), "1".to_string())];
            match Plain.send("POST", &format!("{relay}/v1/chat/completions"), &h, body.as_bytes(), &cut) {
                Ok(mut o) => {
                    let mut sink = vec![];
                    let _ = o.body.read_to_end(&mut sink);
                }
                Err(e) => {
                    let mut st = me.st();
                    if let Some(t) = Self::turn_mut(&mut st, turn).filter(|t| t["live"] == json!(true)) {
                        t["live"] = json!(false);
                        let has = !t["text"].as_str().unwrap_or("").is_empty();
                        t["who"] = json!(if has { "brain" } else { "error" });
                        if !has {
                            t["text"] = json!(format!("It stopped: {e}"));
                        }
                        st.talk_rev += 1;
                    }
                }
            }
            let mut st = me.st();
            let rp = st.reply.take();
            match rp {
                Some(r) if !r.text.is_empty() || !r.calls.is_empty() => {
                    let mut m = json!({ "role": "assistant", "content": r.text });
                    if !r.calls.is_empty() {
                        m["tool_calls"] = json!(r.calls.iter().map(|c| json!({ "id": c["id"], "type": "function", "function": { "name": c["name"], "arguments": c["args"] } })).collect::<Vec<_>>());
                    }
                    st.messages.push(m);
                }
                _ => {
                    if st.messages.last().is_some_and(|m| m["role"] == "user") {
                        st.messages.pop();
                    }
                }
            }
            if let Some(t) = Self::turn_mut(&mut st, turn).filter(|t| t["live"] == json!(true)) {
                t["live"] = json!(false);
                st.talk_rev += 1;
            }
        });
        Ok(json!({ "asked": true }))
    }

    pub fn stop_reply(&self) -> Value {
        let mut st = self.st();
        let Some(rp) = st.reply.as_ref() else { return json!({ "stopped": false }) };
        if let Some(c) = &rp.cut {
            c.cut();
        }
        let n = rp.turn;
        if let Some(t) = Self::turn_mut(&mut st, n) {
            t["live"] = json!(false);
            let cur = t["text"].as_str().unwrap_or("").to_string();
            t["text"] = json!(if cur.is_empty() { "(stopped)".to_string() } else { format!("{cur} (stopped)") });
            st.talk_rev += 1;
        }
        json!({ "stopped": true })
    }

    // ---- the command line

    fn tool_command(&self, line: &str) -> Out<Value> {
        let t = js::trim(line).to_string();
        if self.st().job.is_some() {
            if t == "stop" {
                return Ok(self.stop());
            }
            self.must()?;
            self.push("tool", &format!("> {line}"), true, "you");
            let r = self.st().job.as_mut().map(|j| j.input.write(&format!("{line}\n")));
            if let Some(Err(e)) = r {
                return words(format!("It isn't listening: {e}"));
            }
            return Ok(json!({ "typed": true }));
        }
        if t == "help" || t.is_empty() {
            for l in help_lines() {
                self.note("server", l);
            }
            return Ok(json!({ "ok": true }));
        }
        if t == "stop" {
            self.note("server", "Nothing is running.");
            return Ok(json!({ "stopped": false }));
        }
        if t == "clear" {
            return Ok(self.clear());
        }
        let w = parse_line(&t)?;
        self.run_command(&w, line)
    }

    fn run_command(&self, w: &[String], line: &str) -> Out<Value> {
        self.must()?;
        if let Some(j) = self.st().job.as_ref() {
            return words(format!("{} is running. One command at a time; stop it first.", j.label));
        }
        let cfg = self.cfg();
        let dir = forge_dir(&cfg, &self.brain.machine);
        let target = self.target_url();
        let relay = self.st().relay.clone().filter(|_| !target.is_empty()).unwrap_or_default();
        let node = crate::procs::node_exe(&self.brain.machine.env, &self.brain.machine.platform);
        let c = match check_command(w, &dir, &relay, &self.brain.machine.platform, &node, &|p| js::exists(p), &|p| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()) {
            Ok(c) => c,
            Err(e) => {
                self.push(if w.first().map(String::as_str) == Some("forge") { "server" } else { "tool" }, &format!("> {line}"), true, "cmd");
                return Err(e);
            }
        };
        let ch: &'static str = if c.ch.is_empty() { "tool" } else { c.ch };
        self.push(ch, &format!("> {line}"), true, "cmd");
        let mut add = BTreeMap::new();
        if !relay.is_empty() {
            add.insert("LAB_URL".to_string(), relay);
        }
        if c.forge {
            let k = crate::rooms::rent_key(&cfg, &self.brain.machine, &self.brain.locked_box(), FORGE_KEY);
            if !k.is_empty() {
                add.insert(FORGE_KEY.to_string(), k);
            }
        }
        add.insert("PYTHONUNBUFFERED".into(), "1".into());
        add.insert("FORCE_COLOR".into(), "0".into());
        let env = clean_env(&self.brain.machine.env, &add);
        if c.forge && !env.contains_key(FORGE_KEY) {
            self.note(ch, "There's no rental key, so the Forge can't reach the rental service. Settings > Rented brains says how to add it.");
        }
        let l = Launch { exe: c.exe.clone(), args: c.args.clone(), cwd: c.cwd.clone(), env, input: None, log: None, detached: self.brain.machine.platform != "win32" };
        let fd = self.feeder("tool", c.ch);
        let id = {
            let mut st = self.st();
            st.job_ids += 1;
            st.job_ids
        };
        let (me1, fd1) = (self.me.clone(), fd.clone());
        let (me2, fd2) = (self.me.clone(), fd.clone());
        let started = self.brain.outside.start_job(
            &l,
            Box::new(move |b: &[u8]| {
                if let Some(c) = me1.upgrade() {
                    c.feed(&fd1, &String::from_utf8_lossy(b));
                }
            }),
            Box::new(move |code| {
                if let Some(c) = me2.upgrade() {
                    c.job_done(id, &fd2, code, None, ch);
                }
            }),
        );
        match started {
            Ok(input) => {
                self.st().job = Some(Job { id, label: c.label.clone(), at: now(), input, stopped: false });
            }
            Err(e) => {
                // Node's spawn fails later, in its 'error' event: the job ends at once with why.
                self.job_done(id, &fd, Some(-1), Some(e), ch);
            }
        }
        Ok(json!({ "started": c.label }))
    }

    fn job_done(&self, id: u64, fd: &Arc<Mutex<Feeder>>, code: Option<i32>, err: Option<String>, ch: &str) {
        let stopped = {
            let mut st = self.st();
            match st.job.as_ref() {
                Some(j) if j.id == id => {
                    let s = j.stopped;
                    st.job = None;
                    Some(s)
                }
                Some(_) => return,
                None if err.is_some() => Some(false),
                None => return,
            }
        };
        self.feed_end(fd);
        let text = if stopped == Some(true) {
            "Stopped.".to_string()
        } else if let Some(e) = &err {
            format!("It didn't start: {e}")
        } else {
            format!("Finished (exit {}).", code.map(|c| c.to_string()).unwrap_or_else(|| "null".into()))
        };
        self.push(ch, &text, true, if code == Some(0) && err.is_none() { "note" } else { "error" });
    }

    pub fn stop(&self) -> Value {
        let pid = {
            let mut st = self.st();
            let Some(j) = st.job.as_mut() else { return json!({ "stopped": false }) };
            j.stopped = true;
            j.input.pid()
        };
        self.brain.outside.kill_tree(pid, &self.brain.machine.platform);
        self.brain.outside.kill(pid);
        json!({ "stopped": true })
    }

    /// STOP: everything running here stops. A rented card is never ended by it.
    pub fn stop_here(&self) -> Value {
        let mut done: Vec<&str> = vec![];
        if self.st().job.is_some() {
            self.stop();
            done.push("the command");
        }
        if self.st().reply.is_some() {
            self.stop_reply();
            done.push("the reply");
        }
        let cfg = self.cfg();
        if step_stop(&self.brain, &cfg, "step-job.json", true) {
            done.push("the Lab step");
        }
        if step_stop(&self.brain, &cfg, "job.json", false) {
            done.push("the protocol step");
        }
        let h = forge_halt(&self.brain, &cfg);
        let mut rented = false;
        if truthy(get(&h, "halted")) {
            done.push("the Forge run");
            rented = truthy(get(&h, "pod"));
        }
        self.note("server", &if done.is_empty() { "Nothing was running.".to_string() } else { format!("Stopped {}.", done.join(", ")) });
        if rented {
            self.push("server", "The rented card is still up, and costs money until it's ended. Nothing watches its caps now. END RENTAL deletes it.", true, "error");
        }
        json!({ "stopped": done, "cardUp": rented })
    }

    // ---- rentals

    pub fn rental_plan(&self, form: &Value) -> Out<Value> {
        let cfg = self.cfg();
        let dir = forge_dir(&cfg, &self.brain.machine);
        let r = make_rental_plan(form, &dir, &js::ps(&self.door_file()), &lab_dir(&cfg).join("forge-plans"))?;
        let card = if r.problems.is_empty() { crate::forge::forge_card(&self.brain, &cfg, &r.id).map_err(Fail::Reply)? } else { Value::Null };
        Ok(json!({ "problems": r.problems, "notes": r.notes, "summary": r.summary, "card": card }))
    }

    pub fn end_rental(&self) -> Out<Value> {
        let r = forge_stop(&self.brain, &self.cfg()).map_err(Fail::Reply)?;
        let _ = std::fs::remove_file(self.door_file());
        self.note("server", if truthy(get(&r, "pod")) { "The rental is ended: its card is deleted." } else { "The Forge run is stopped. It hadn't rented a card yet." });
        Ok(r)
    }

    pub fn rentals_look(&self) -> Out<Value> {
        self.must()?;
        let r = self.forge_look()?;
        let pods = r["pods"].as_array().cloned().unwrap_or_default();
        let text = if pods.is_empty() {
            "No Forge cards are up on the rental service.".to_string()
        } else {
            let list: Vec<String> = pods.iter().map(|p| {
                let run = js::string_or_empty(get(p, "run"));
                let gpu = js::string_or_empty(get(p, "gpu"));
                format!("{} ({}, ${}/h)", if run.is_empty() { js::string(get(p, "pod")) } else { run }, if gpu.is_empty() { "a card".to_string() } else { gpu }, js::string(get(p, "perHour")))
            }).collect();
            format!("{} rented card{} up: {}.", pods.len(), if pods.len() == 1 { " is" } else { "s are" }, list.join(", "))
        };
        self.note("server", &text);
        Ok(r)
    }

    fn forge_keys(&self, cfg: &Value) -> BTreeMap<String, String> {
        crate::forge_run::forge_keys(&self.brain, cfg)
    }

    /// runForgeCmd: forge.mjs with these words, its key from the environment, and what it printed.
    fn run_forge(&self, dir: &str, args: &[&str], timeout: Duration) -> (i32, String) {
        let cfg = self.cfg();
        let forge = Path::new(dir).join("forge");
        let mut env = self.brain.machine.env.clone();
        env.extend(self.forge_keys(&cfg));
        let mut a = vec![js::ps(&forge.join("forge.mjs"))];
        a.extend(args.iter().map(|s| s.to_string()));
        let l = Launch { exe: crate::procs::node_exe(&self.brain.machine.env, &self.brain.machine.platform), args: a, cwd: forge, env, input: None, log: None, detached: false };
        self.brain.outside.run_in(&l, Some(timeout))
    }

    /// lab-forge-jobs.js forgeLook: every Forge card up on the rental service (forge.mjs --status, read-only).
    fn forge_look(&self) -> Out<Value> {
        let cfg = self.cfg();
        let dir = forge_dir(&cfg, &self.brain.machine);
        if dir.is_empty() {
            return words("The Forge isn't next to this copy of Bob.");
        }
        if self.forge_keys(&cfg).is_empty() {
            return words(format!("There's no {FORGE_KEY} for the rental service, so the Lab can't ask which cards are up. Settings > Rented brains says how to add it."));
        }
        let at = now();
        let watching = forge_watching(&dir, at, at - 1000.0);
        let (code, out) = self.run_forge(&dir, &["--status"], Duration::from_secs(90));
        if code != 0 {
            return words("The rental service didn't answer the Forge. Try again in a minute.");
        }
        let recs = pod_records(&dir);
        let lr = lab_dir(&cfg);
        let live = js::read_json_strict(&lr.join("forge-live.json")).unwrap_or(Value::Null);
        let live_pid = js::number(get(&live, "pid"));
        let live_on = live_pid > 0.0 && live_pid.fract() == 0.0 && self.brain.outside.alive(live_pid as u32);
        let plan_dirs = [lr.join("forge-plans"), lr.join("forge-runs"), Path::new(&dir).join("forge").join("plans")];
        let mut pods = vec![];
        for p in parse_forge_status(&out).into_iter().filter(|p| p["forge"] == json!(true)) {
            let pod = js::string(get(&p, "pod"));
            let rec = recs.iter().find(|x| x["pod"] == pod.as_str());
            let plan = rec.and_then(|r| find_run_plan(&js::string(get(r, "run")), &plan_dirs));
            let lp = if truthy(get(&live, "planRun")) { get(&live, "planRun") } else { get(&live, "plan") };
            let ours = live_on && (get(&live, "pod") == Some(&json!(pod)) || run_pod_id(&dir, &if truthy(lp) { js::string(lp) } else { String::new() }).ok().as_deref() == Some(pod.as_str()));
            let why = if ours {
                "The console is already watching it.".to_string()
            } else if rec.is_none() {
                "This computer has no record of it (it was rented somewhere else), so it can only be ended.".into()
            } else if let (Some(r), None) = (rec, plan.as_ref()) {
                format!("The plan for {} isn't on this computer any more, so it can only be ended.", js::string(get(r, "run")))
            } else if plan.as_ref().is_some_and(|pl| !(pl["hours"].as_f64().unwrap_or(0.0) > 0.0 && pl["dollars"].as_f64().unwrap_or(0.0) > 0.0)) {
                "Its plan has no caps, so it can only be ended.".into()
            } else {
                String::new()
            };
            let plan_v = plan.as_ref().map(|pl| json!({ "id": Path::new(pl["file"].as_str().unwrap_or("")).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), "file": pl["file"], "hours": pl["hours"], "dollars": pl["dollars"], "brains": pl["rungs"], "benchmarkOnly": pl["benchmarkOnly"] })).unwrap_or(Value::Null);
            pods.push(json!({ "pod": pod, "status": p["status"], "gpu": p["gpu"], "perHour": p["perHour"], "run": rec.map(|r| r["run"].clone()).unwrap_or(json!("")), "started": rec.map(|r| r["started"].clone()).unwrap_or(json!(0)), "plan": plan_v, "ours": ours, "canTake": why.is_empty(), "why": why }));
        }
        let shown: Vec<Value> = pods.iter().map(|p| {
            let mut p = p.clone();
            if let Some(pl) = p.get_mut("plan").and_then(Value::as_object_mut) {
                pl.shift_remove("file");
            }
            p
        }).collect();
        self.st().looked = Some(Looked { at, pods });
        Ok(json!({ "at": js::num(at), "pods": shown, "watching": if watching > 0.0 { js::num(js::round((at - watching) / 1000.0)) } else { json!(0) } }))
    }

    fn looked_pod(&self, pod: &str) -> Out<Value> {
        let st = self.st();
        let Some(l) = st.looked.as_ref().filter(|l| now() - l.at <= 10.0 * 60e3) else { return words("Look for rented cards again first: the list is more than ten minutes old.") };
        match l.pods.iter().find(|p| p["pod"] == pod) {
            Some(p) => Ok(p.clone()),
            None => words("That card isn't in the list. Look for rented cards again."),
        }
    }

    /// Take over (lab-forge-jobs.js forgeResume): the Forge carries on watching a card that is already up.
    pub fn take_over(&self, pod: &str, hours: Option<&Value>, dollars: Option<&Value>) -> Out<Value> {
        self.must()?;
        let cfg = self.cfg();
        let dir = forge_dir(&cfg, &self.brain.machine);
        if dir.is_empty() {
            return words("The Forge isn't next to this copy of Bob.");
        }
        if cfg.get("labForgeStart") != Some(&json!(true)) {
            return words("Starting Forge runs from the Lab is off. Turn on \"Let the Lab start Forge runs\" first.");
        }
        let keys = self.forge_keys(&cfg);
        if keys.is_empty() {
            return words(format!("There's no {FORGE_KEY} for the rental service."));
        }
        if forge_live(&self.brain, &cfg).map_err(Fail::Reply)?.get("running") == Some(&json!(true)) {
            return words("A Forge run is already going from the Lab. One at a time.");
        }
        let x = self.looked_pod(pod)?;
        if x["canTake"] != json!(true) {
            return words(js::string(get(&x, "why")));
        }
        let pl = &x["plan"];
        if js::number(hours) != js::number(get(pl, "hours")) || js::number(dollars) != js::number(get(pl, "dollars")) {
            return words("The caps changed since the list was shown. Look again.");
        }
        let looked_at = self.st().looked.as_ref().map(|l| l.at).unwrap_or(0.0);
        let seen = forge_watching(&dir, now(), looked_at - 1000.0);
        if seen > 0.0 {
            return words(format!("A Forge window wrote to its log {} seconds ago, so it may still be watching this card, and two watchers on one card can both download and delete. Close that window first (Ctrl+C there leaves the card up), wait two minutes, then press Take over.", js::num_text(js::round((now() - seen) / 1000.0))));
        }
        let lr = lab_dir(&cfg);
        let run = js::string(get(&x, "run"));
        let stamp: String = js::iso_time(now()).replace([':', '.'], "-").chars().take(19).collect();
        let log = lr.join("forge-runs").join(format!("{}-resume-{stamp}.log", crate::place::slug_of(if run.is_empty() { pod } else { &run })));
        std::fs::create_dir_all(log.parent().unwrap()).map_err(|e| Fail::Words(e.to_string()))?;
        let settings = json!({ "plan": pl["id"], "run": run, "hours": pl["hours"], "dollars": pl["dollars"], "resumed": true });
        let rid = crate::forge_run::start_run(&lr, &settings, now()).unwrap_or_default();
        let plan_file = PathBuf::from(js::string(get(pl, "file")));
        let pid = crate::forge_run::launch_forge(&self.brain, &dir, &plan_file, &keys, &log, pod);
        let mut rec = Map::new();
        rec.insert("plan".into(), pl["id"].clone());
        rec.insert("planFile".into(), pl["file"].clone());
        rec.insert("log".into(), json!(js::ps(&log)));
        rec.insert("at".into(), js::num(now()));
        rec.insert("hours".into(), pl["hours"].clone());
        rec.insert("dollars".into(), pl["dollars"].clone());
        rec.insert("run".into(), json!(rid));
        rec.insert("planRun".into(), json!(run));
        rec.insert("pod".into(), json!(pod));
        rec.insert("resumed".into(), json!(true));
        if let Some(p) = pid {
            rec.insert("pid".into(), json!(p));
        }
        write_json(&lr.join("forge-live.json"), &Value::Object(rec)).map_err(|e| Fail::Words(e.to_string()))?;
        let shown = if run.is_empty() { pod.to_string() } else { run.clone() };
        self.note("server", &format!("Taken over: the Forge watches {shown} from here now. STOP and END RENTAL work on it, and its caps are watched again."));
        Ok(json!({ "started": true, "pod": pod, "run": run }))
    }

    /// End one card from the list (lab-forge-jobs.js forgeEndPod), by its pod id.
    pub fn end_pod(&self, pod: &str) -> Out<Value> {
        self.must()?;
        let cfg = self.cfg();
        let dir = forge_dir(&cfg, &self.brain.machine);
        if dir.is_empty() {
            return words("The Forge isn't next to this copy of Bob.");
        }
        let x = self.looked_pod(pod)?;
        let lf = lab_dir(&cfg).join("forge-live.json");
        let live = js::read_json_strict(&lf).unwrap_or(Value::Null);
        let r = if x["ours"] == json!(true) {
            let mut s = forge_stop(&self.brain, &cfg).map_err(Fail::Reply)?;
            s["ended"] = json!(true);
            s["out"] = json!("");
            s
        } else {
            let p = js::string(get(&x, "pod"));
            if !pod_id_ok(&p) {
                return words("That isn't a card id.");
            }
            let (code, out) = self.run_forge(&dir, &["--kill", &p], Duration::from_secs(600));
            if truthy(Some(&live)) && (get(&live, "pod") == Some(&json!(p)) || get(&live, "podLeft") == Some(&json!(p))) {
                if let Value::Object(mut o) = live.clone() {
                    o.insert("pid".into(), json!(0));
                    o.insert("stopped".into(), json!(true));
                    o.insert("halted".into(), json!(false));
                    o.insert("podLeft".into(), json!(""));
                    let _ = write_json(&lf, &Value::Object(o));
                }
            }
            if let Some(l) = self.st().looked.as_mut() {
                l.pods.retain(|q| q["pod"] != p.as_str());
            }
            let lines: Vec<String> = scrub(&out).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).filter(|l| !l.is_empty()).collect();
            json!({ "ended": code == 0, "out": lines[lines.len().saturating_sub(20)..].join("\n") })
        };
        let out = js::string_or_empty(get(&r, "out"));
        if !out.is_empty() {
            self.note("server", &out);
        }
        let ended = truthy(get(&r, "ended"));
        self.push("server", if ended { "That card is ended." } else { "The Forge couldn't end that card. Its log says why; look again before trying once more." }, true, if ended { "note" } else { "error" });
        Ok(r)
    }
}

impl Drop for Console {
    /// The relay stops listening and the running command stops with the console.
    fn drop(&mut self) {
        let st = self.st.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(j) = st.job.take() {
            let pid = j.input.pid();
            self.brain.outside.kill_tree(pid, &self.brain.machine.platform);
            self.brain.outside.kill(pid);
        }
        for p in std::mem::take(&mut st.pending).into_values() {
            let _ = p.tell.send(Decision { drop: true, ..Default::default() });
        }
        if let Some(u) = st.relay.take() {
            // The accept loop wakes, finds the console gone and ends, closing the listener.
            if let Ok(a) = u.trim_start_matches("http://").parse::<std::net::SocketAddr>() {
                let _ = TcpStream::connect_timeout(&a, Duration::from_secs(2));
            }
        }
    }
}

/// JSON.stringify(a) === JSON.stringify(b): the same values with their keys in the same order.
fn same_json(a: &Value, b: &Value) -> bool {
    serde_json::to_vec(a).ok() == serde_json::to_vec(b).ok()
}

fn reason(s: u16) -> &'static str {
    match s {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn ms_of(t: Option<std::time::SystemTime>) -> f64 {
    t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

/// /^forge-[\d-T]+\.log$/
fn forge_log_name(f: &str) -> bool {
    f.strip_prefix("forge-").and_then(|r| r.strip_suffix(".log")).is_some_and(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_digit() || c == '-' || c == 'T'))
}

/// lab-forge.js forgeWatching: a Forge window may still be watching a card when one of its logs was written in the
/// last two minutes (logs born at `before` or later are the console's own look).
pub fn forge_watching(dir: &str, at: f64, before: f64) -> f64 {
    let fdir = Path::new(dir).join("out").join("forge");
    let Ok(r) = std::fs::read_dir(&fdir) else { return 0.0 };
    let mut newest = 0.0f64;
    for e in r.flatten() {
        if !forge_log_name(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        let born = ms_of(m.created().ok());
        if born > 0.0 && born >= before {
            continue;
        }
        newest = newest.max(ms_of(m.modified().ok()));
    }
    if newest > 0.0 && at - newest < 120e3 {
        newest
    } else {
        0.0
    }
}

/// lab-forge.js podRecords: the Forge's per-run pod records, without their tokens, newest first.
pub fn pod_records(dir: &str) -> Vec<Value> {
    let fdir = Path::new(dir).join("out").join("forge");
    let Ok(r) = std::fs::read_dir(&fdir) else { return vec![] };
    let mut names: Vec<String> = r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.starts_with("pod-token") && f.ends_with(".json")).collect();
    names.sort();
    let mut out = vec![];
    for f in names {
        let Some(j) = js::read_json_strict(&fdir.join(&f)).filter(|j| !j.is_null()) else { continue };
        let pod = js::string_or_empty(get(&j, "pod"));
        if !pod_id_ok(&pod) || pod == "local" {
            continue;
        }
        let from_name = f.strip_prefix("pod-token-").or_else(|| f.strip_prefix("pod-token")).unwrap_or(&f).strip_suffix(".json").unwrap_or("").to_string();
        let run = if truthy(get(&j, "run")) { js::string(get(&j, "run")) } else { from_name };
        let n = |k: &str| {
            let v = js::number(get(&j, k));
            if v.is_nan() { 0.0 } else { v }
        };
        out.push(json!({ "pod": get(&j, "pod"), "run": run, "started": js::num(n("started")), "price": js::num(n("price")), "gpu": js::string_or_empty(get(&j, "gpu")) }));
    }
    out.sort_by(|a, b| b["started"].as_f64().unwrap_or(0.0).partial_cmp(&a["started"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// lab-forge.js findRunPlan: the newest plan file whose run name is this run's.
pub fn find_run_plan(run: &str, dirs: &[PathBuf]) -> Option<Value> {
    let mut best: Option<(f64, Value)> = None;
    for d in dirs {
        let Ok(r) = std::fs::read_dir(d) else { continue };
        let mut names: Vec<String> = r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".json")).collect();
        names.sort();
        for f in names {
            let file = d.join(&f);
            let Some(p) = js::read_json_strict(&file).filter(|p| !p.is_null()) else { continue };
            if js::string_or_empty(get(&p, "run")) != run {
                continue;
            }
            let m = ms_of(std::fs::metadata(&file).ok().and_then(|m| m.modified().ok()));
            let rungs: Option<Vec<Value>> = match get(&p, "rungs") {
                Some(Value::Array(a)) => a.iter().map(|r| if r.is_null() { None } else { Some(if truthy(get(r, "nickname")) { r["nickname"].clone() } else { get(r, "name").cloned().unwrap_or(Value::Null) }) }).collect(),
                x if !truthy(x) => Some(vec![]),
                _ => None,
            };
            let Some(rungs) = rungs else { continue };
            if best.as_ref().is_none_or(|b| m > b.0) {
                let n = |k: &str| {
                    let v = js::number(get(&p, k));
                    if v.is_nan() { 0.0 } else { v }
                };
                best = Some((m, json!({ "file": js::ps(&file), "m": js::num(m), "hours": js::num(n("hours_max")), "dollars": js::num(n("dollars_max")), "rungs": rungs, "benchmarkOnly": get(&p, "benchmark_only") == Some(&json!(true)) })));
            }
        }
    }
    best.map(|b| b.1)
}

/// lab-forge.js parseForgeStatus: "HH:MM:SS <id> <name> <status> <card> $<price>/h" per pod.
pub fn parse_forge_status(text: &str) -> Vec<Value> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    let r = re(&LINE, r"^\d\d:\d\d:\d\d (\S+) (\S+) (\S+) (.*?) ?\$([\d.]+)/h$");
    let mut out = vec![];
    for line in text.replace("\r\n", "\n").split('\n') {
        let Some(m) = r.captures(js::trim(line)) else { continue };
        if !pod_id_ok(&m[1]) {
            continue;
        }
        let ph = js::str_number(&m[5]);
        out.push(json!({ "pod": &m[1], "name": &m[2], "status": &m[3], "gpu": js::trim(&m[4]), "perHour": js::num(if ph.is_nan() { 0.0 } else { ph }), "forge": m[2].starts_with("bob-forge") }));
    }
    out
}

/// lab-step-run.js stepStop and lab-protocol.js protocolStop, from their records in <lab>/protocol: a running step's
/// process is stopped, its run record closed and its record marked stopped. A Lab step's half-made output goes too.
pub fn step_stop(b: &Brain, cfg: &Value, file: &str, step: bool) -> bool {
    let lab = lab_dir(cfg);
    let f = lab.join("protocol").join(file);
    let Some(job) = js::read_json_strict(&f).filter(|j| truthy(Some(j))) else { return false };
    if get(&job, "state") != Some(&json!("running")) {
        return false;
    }
    let pid = js::number(get(&job, "pid"));
    if pid > 0.0 && pid.fract() == 0.0 && pid <= u32::MAX as f64 {
        b.outside.kill(pid as u32);
    }
    if step || truthy(get(&job, "run")) {
        crate::forge_run::finish_run(&lab, &js::string(get(&job, "run")), "stopped", None, "Stopped by hand.", now());
    }
    if step && truthy(get(&job, "out")) {
        let out = PathBuf::from(js::string(get(&job, "out")));
        let _ = std::fs::remove_dir_all(&out).or_else(|_| std::fs::remove_file(&out));
    }
    let mut o = js::spread(Some(&job));
    o.insert("state".into(), json!("stopped"));
    o.insert("pid".into(), json!(0));
    o.insert("message".into(), json!("Stopped. Nothing it was making was kept."));
    let _ = write_json(&f, &Value::Object(o));
    true
}

/// lab-forge-jobs.js forgeHalt: the console's STOP. The Forge stops working here and its card stays up.
pub fn forge_halt(b: &Brain, cfg: &Value) -> Value {
    let lf = lab_dir(cfg).join("forge-live.json");
    let Some(rec) = js::read_json_strict(&lf).filter(|r| truthy(Some(r))) else { return json!({ "halted": false }) };
    let pid = js::number(get(&rec, "pid"));
    if !(pid > 0.0 && pid.fract() == 0.0 && pid <= u32::MAX as f64 && b.outside.alive(pid as u32)) {
        return json!({ "halted": false });
    }
    b.outside.kill(pid as u32);
    let dir = forge_dir(cfg, &b.machine);
    let pod = if truthy(get(&rec, "importing")) || dir.is_empty() {
        String::new()
    } else {
        match get(&rec, "pod") {
            Some(Value::String(p)) if pod_id_ok(p) => p.clone(),
            _ => {
                let plan_name = js::string(get(&rec, "plan"));
                let plan = js::read_json_strict(&lab_dir(cfg).join("forge-plans").join(format!("{plan_name}.json"))).unwrap_or(json!({}));
                let run = if truthy(get(&plan, "run")) { get(&plan, "run") } else { get(&rec, "plan") };
                run_pod_id(&dir, &if truthy(run) { js::string(run) } else { String::new() }).unwrap_or_default()
            }
        }
    };
    if let Value::Object(mut o) = rec {
        o.insert("pid".into(), json!(0));
        o.insert("stopped".into(), json!(true));
        o.insert("importing".into(), json!(false));
        o.insert("halted".into(), json!(!pod.is_empty()));
        o.insert("podLeft".into(), json!(pod));
        let _ = write_json(&lf, &Value::Object(o));
    }
    json!({ "halted": true, "pod": !pod.is_empty() })
}

// ---------------------------------------------------------------- Open rental (rentalChoices, makeRentalPlan)

const RENTAL_ID: &str = "console-rental";

fn hf_gguf(s: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?-u)^hf:[\w.-]{1,96}/[\w.-]{1,96}:[\w./-]{1,200}\.gguf$").is_match(s)
}

fn card_ok(s: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?-u)^[\w .()-]{3,60}$").is_match(s)
}

struct PlanFile {
    id: String,
    plan: Value,
    m: f64,
}

/// lab-console.js forgePlanFiles: the Forge's own saved plans that read as objects.
fn forge_plan_files(dir: &str) -> Vec<PlanFile> {
    if dir.is_empty() {
        return vec![];
    }
    let pd = Path::new(dir).join("forge").join("plans");
    let Ok(r) = std::fs::read_dir(&pd) else { return vec![] };
    let mut names: Vec<String> = r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".json")).collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|f| {
            let j = js::read_json_strict(&pd.join(&f))?;
            if !(j.is_object() || j.is_array()) {
                return None;
            }
            let m = ms_of(std::fs::metadata(pd.join(&f)).ok().and_then(|m| m.modified().ok()));
            Some(PlanFile { id: f[..f.len() - 5].to_string(), plan: j, m })
        })
        .collect()
}

/// A plan's list as for..of or spread reads it: a list, or a text's letters; anything else Node can't read.
fn iter_list(v: Option<&Value>, what: &str) -> Out<Vec<Value>> {
    match v {
        x if !truthy(x) => Ok(vec![]),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(Value::String(s)) => Ok(s.chars().map(|c| json!(c.to_string())).collect()),
        _ => Err(Fail::NotPorted(format!("a Forge plan whose {what} isn't a list"))),
    }
}

/// lab-console.js rentalChoices: the brains, cards, engines and plans the Open rental window offers.
pub fn rental_choices(dir: &str) -> Out<Value> {
    let mut plans = forge_plan_files(dir);
    let (mut brains, mut cards, mut seen): (Vec<Value>, Vec<String>, Vec<String>) = (vec![], vec![], vec![]);
    for p in &plans {
        for m in iter_list(js::at(&p.plan, &["benchmark", "models"]), "benchmark models")? {
            if m.is_null() {
                return words("Cannot read properties of null (reading 'file')");
            }
            let file = js::string_or_empty(get(&m, "file"));
            if hf_gguf(&file) && !seen.contains(&file) {
                seen.push(file.clone());
                brains.push(json!({ "file": file, "name": js::slice(&js::string_or_empty(get(&m, "name")), 40), "nickname": js::slice(&js::string_or_empty(get(&m, "nickname")), 60) }));
            }
        }
        let mut gs = iter_list(get(&p.plan, "gpus"), "gpus")?;
        gs.extend(iter_list(get(&p.plan, "step_up"), "step_up")?);
        for g in gs {
            let g = js::string(Some(&g));
            if card_ok(&g) && !cards.contains(&g) {
                cards.push(g);
            }
        }
    }
    let mut with_be: Vec<&PlanFile> = plans.iter().filter(|x| truthy(js::at(&x.plan, &["benchmark", "brain_engine", "ref"]))).collect();
    with_be.sort_by(|a, b| b.m.partial_cmp(&a.m).unwrap_or(std::cmp::Ordering::Equal));
    let be = with_be.first().map(|p| p.id.clone());
    let usual_src: Vec<Value> = match plans.iter().find(|x| x.id == "bench-bobert").and_then(|x| get(&x.plan, "gpus")).filter(|v| truthy(Some(v))) {
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(Fail::NotPorted("bench-bobert's gpus that aren't a list".into())),
        None => cards.iter().take(4).map(|c| json!(c)).collect(),
    };
    let usual: Vec<Value> = usual_src.into_iter().filter(|g| g.as_str().is_some_and(|s| cards.iter().any(|c| c == s))).collect();
    let mut engines = vec![];
    if let Some(id) = be {
        engines.push(json!({ "id": "brainengine", "name": "Brain Engine (Bob's patches)", "from": id }));
    }
    engines.push(json!({ "id": "plain", "name": "Plain llama.cpp" }));
    plans.sort_by(|a, b| b.m.partial_cmp(&a.m).unwrap_or(std::cmp::Ordering::Equal));
    let mut list = vec![];
    for p in &plans {
        let n = |k: &str| {
            let v = js::number(get(&p.plan, k));
            if v.is_nan() { 0.0 } else { v }
        };
        let cards6 = match get(&p.plan, "gpus") {
            x if !truthy(x) => json!([]),
            Some(Value::Array(a)) => json!(a.iter().take(6).collect::<Vec<_>>()),
            Some(Value::String(s)) => json!(js::slice(s, 6)),
            _ => return Err(Fail::NotPorted("a Forge plan whose gpus can't be sliced".into())),
        };
        list.push(json!({ "id": p.id, "note": js::slice(&js::string_or_empty(get(&p.plan, "note")), 300), "hours": js::num(n("hours_max")), "dollars": js::num(n("dollars_max")), "cards": cards6 }));
    }
    Ok(json!({ "brains": brains, "cards": cards, "usual": usual, "engines": engines, "plans": list }))
}

pub struct RentalPlan {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub summary: Vec<String>,
    pub id: String,
}

/// lab-console.js makeRentalPlan: a plan that rents one card, serves one brain on it and waits, or one of the Forge's
/// own plans as it is, with the caps typed. Written to <lab>/forge-plans/console-rental.json; it starts only from its
/// purchase card.
pub fn make_rental_plan(form: &Value, dir: &str, door: &str, lab_plans: &Path) -> Out<RentalPlan> {
    let (mut problems, mut notes) = (vec![], vec![]);
    let none = |problems: Vec<String>, notes: Vec<String>| Ok(RentalPlan { problems, notes, summary: vec![], id: String::new() });
    if dir.is_empty() {
        problems.push("Bob can't find the Forge: the model-lab folder of Bob's source.".to_string());
        return none(problems, notes);
    }
    let ch = rental_choices(dir)?;
    let plans = forge_plan_files(dir);
    let (hours, dollars) = (js::number(get(form, "hours")), js::number(get(form, "dollars")));
    if !(hours > 0.0 && hours <= 24.0) {
        problems.push("Type the most hours it may run (up to 24).".into());
    }
    if !(dollars > 0.0 && dollars <= 500.0) {
        problems.push("Type the most it may cost, in dollars (up to 500).".into());
    }
    let hs = js::num_text(hours);
    let ds = js::num_text(dollars);
    let plural = if hours == 1.0 { "" } else { "s" };
    if get(form, "kind") == Some(&json!("plan")) {
        let want = js::string_or_empty(get(form, "plan"));
        let pick = plans.iter().find(|x| x.id == want);
        if pick.is_none() {
            problems.push("Pick one of the Forge's plans.".into());
        }
        if !problems.is_empty() {
            return none(problems, notes);
        }
        let pick = pick.unwrap();
        let mut plan = js::spread(Some(&pick.plan));
        plan.insert("hours_max".into(), js::num(hours));
        plan.insert("dollars_max".into(), js::num(dollars));
        write_json(&lab_plans.join(format!("{RENTAL_ID}.json")), &Value::Object(plan.clone())).map_err(|e| Fail::Words(e.to_string()))?;
        notes.push("Everything it prints shows in the Server panel. It ends by itself when it finishes or at a cap. END RENTAL ends it sooner. STOP never ends it.".to_string());
        let cards = match plan.get("gpus") {
            Some(v) if truthy(Some(v)) => js::string(Some(&json!(js::concat_list(Some(v)).iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join(", ")))),
            _ => String::new(),
        };
        return Ok(RentalPlan { problems, notes, id: RENTAL_ID.into(), summary: vec![format!("Forge plan: {}", pick.id), format!("Cards: {}", if cards.is_empty() { "the Forge's usual list".to_string() } else { cards }), format!("Caps: {hs} hour{plural} or ${ds}")] });
    }
    if !js::exists(&Path::new(dir).join("lab-door.mjs")) {
        problems.push("lab-door.mjs isn't in this model-lab folder yet. Update Bob's source.".into());
    }
    let file = js::trim(&js::string_or_empty(get(form, "brain"))).to_string();
    if !hf_gguf(&file) {
        problems.push("Pick a brain, or type one on Hugging Face as hf:owner/repo:file.gguf.".into());
    }
    let known = ch["brains"].as_array().and_then(|a| a.iter().find(|x| x["file"] == file.as_str())).cloned();
    let fallback = file.rsplit(':').next().map(|s| s.strip_suffix(".gguf").unwrap_or(s).to_string()).unwrap_or_default();
    let raw_name = [js::string_or_empty(get(form, "name")), known.as_ref().map(|k| js::string_or_empty(get(k, "name"))).unwrap_or_default(), fallback].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "brain".into());
    let name = js::slice(&raw_name.chars().filter(|c| c.is_ascii_alphanumeric() || "_.-".contains(*c)).collect::<String>(), 40);
    let name = if name.is_empty() { "brain".to_string() } else { name };
    let n = |v: Option<&Value>, lo: f64, hi: f64, d: f64| {
        let x = js::number(v);
        let text = match v {
            None | Some(Value::Null) => String::new(),
            x => js::string(x),
        };
        if x.is_finite() && !text.is_empty() {
            x.clamp(lo, hi)
        } else {
            d
        }
    };
    let ctx = js::round(n(get(form, "ctx"), 2048.0, 131072.0, 32768.0));
    let slots = js::round(n(get(form, "slots"), 1.0, 4.0, 1.0));
    let cards: Vec<String> = match get(form, "cards") {
        Some(Value::Array(a)) => a.iter().map(|x| js::string(Some(x))).filter(|g| card_ok(g)).take(8).collect(),
        _ => vec![],
    };
    if cards.is_empty() {
        problems.push("Tick at least one kind of card.".into());
    }
    let engines = ch["engines"].as_array().cloned().unwrap_or_default();
    let eng = engines.iter().find(|e| Some(&e["id"]) == get(form, "engine")).cloned().unwrap_or_else(|| engines[0].clone());
    let from = eng.get("from").and_then(Value::as_str).and_then(|id| plans.iter().find(|x| x.id == id)).map(|x| x.plan.clone());
    if !problems.is_empty() {
        return none(problems, notes);
    }
    let base = plans.iter().find(|x| x.id == "bench-bobert").map(|x| x.plan.clone()).unwrap_or(json!({}));
    let or = |k: &str, d: Value| if truthy(get(&base, k)) { base[k].clone() } else { d };
    let mut plan = Map::new();
    plan.insert("run".into(), json!(RENTAL_ID));
    plan.insert("note".into(), json!(format!("Opened from the Lab console: the card serves {name} and waits for the console. Caps {hs} h or ${ds}.")));
    plan.insert("benchmark_only".into(), json!(true));
    plan.insert("teacher".into(), or("teacher", json!("Qwen/Qwen3.6-35B-A3B")));
    if truthy(get(&base, "counts")) {
        plan.insert("counts".into(), base["counts"].clone());
    }
    plan.insert("lessons".into(), or("lessons", json!("out/lessons")));
    plan.insert("gpus".into(), json!(cards));
    plan.insert("step_up".into(), json!([]));
    plan.insert("volume_wait_minutes".into(), or("volume_wait_minutes", json!(15)));
    let disk_d = if truthy(get(&base, "disk_gb")) { js::number(get(&base, "disk_gb")) } else { 80.0 };
    plan.insert("disk_gb".into(), js::num(js::round(n(get(form, "disk"), 40.0, 400.0, disk_d))));
    plan.insert("general_tokens".into(), json!(0));
    plan.insert("rungs".into(), json!([]));
    plan.insert("hours_max".into(), js::num(hours));
    plan.insert("dollars_max".into(), js::num(dollars));
    plan.insert("rent_minutes".into(), or("rent_minutes", json!(60)));
    plan.insert("download_quants".into(), json!([]));
    plan.insert("direct".into(), json!(true));
    if let Some(t) = from.as_ref().and_then(|f| get(f, "llama_tag")).filter(|v| truthy(Some(v))) {
        plan.insert("llama_tag".into(), t.clone());
    }
    let mut model = Map::new();
    model.insert("name".into(), json!(name));
    let nick = known.as_ref().map(|k| js::string_or_empty(get(k, "nickname"))).unwrap_or_default();
    if !nick.is_empty() {
        model.insert("nickname".into(), json!(nick));
    }
    model.insert("file".into(), json!(file));
    model.insert("ctx".into(), js::num(ctx));
    model.insert("slots".into(), js::num(slots));
    let mut bench = Map::new();
    bench.insert("hours_each".into(), js::num(hours));
    bench.insert("models".into(), json!([Value::Object(model)]));
    bench.insert("commands".into(), json!([format!("node lab-door.mjs --file \"{}\" --hours {hs}", door.replace('"', ""))]));
    if let Some(f) = &from {
        let patches: Vec<Value> = js::concat_list(js::at(f, &["benchmark", "brain_engine", "patches"])).into_iter().filter(|x| !js::string(Some(x)).starts_with("pod:")).collect();
        bench.insert("brain_engine".into(), json!({ "ref": js::at(f, &["benchmark", "brain_engine", "ref"]), "patches": patches }));
    }
    plan.insert("benchmark".into(), Value::Object(bench));
    write_json(&lab_plans.join(format!("{RENTAL_ID}.json")), &Value::Object(plan)).map_err(|e| Fail::Words(e.to_string()))?;
    notes.push("The card builds its engine first (10 to 15 minutes), then fetches the brain, then waits. The Server panel shows each step. The Chat and your tools use the brain once it answers.".to_string());
    notes.push("It ends by itself at a cap. END RENTAL ends it sooner. STOP never ends it.".into());
    let shown = if nick.is_empty() { name.clone() } else { format!("{nick} ({name})") };
    Ok(RentalPlan {
        problems,
        notes,
        id: RENTAL_ID.into(),
        summary: vec![format!("Brain: {shown}"), format!("Engine on the card: {}", js::string(get(&eng, "name"))), format!("Context: {}, {} at a time", js::num_text(ctx), js::num_text(slots)), format!("Cards: {}", cards.join(", ")), format!("Caps: {hs} hour{plural} or ${ds}")],
    })
}

// ---------------------------------------------------------------- the routes

fn fail_reply(c: &Console, side: &str, f: Fail) -> Reply {
    match f {
        Fail::Words(e) => {
            if side == "chat" || side == "model" {
                c.say_error(&e);
            } else if !side.is_empty() {
                c.push("server", &e, true, "error");
            }
            Reply::err(400, &e)
        }
        Fail::NotPorted(why) => Reply::err(501, &format!("Not ported yet: {why}")),
        Fail::Reply(r) => {
            if let Some(e) = r.body.get("error").and_then(Value::as_str).filter(|_| r.status == 400) {
                if side == "chat" || side == "model" {
                    c.say_error(e);
                } else if !side.is_empty() {
                    c.push("server", e, true, "error");
                }
            }
            r
        }
    }
}

/// GET /api/lab/console: reading is open to any device Bob lets in (paths hidden for another device).
pub fn get_console(b: &Brain, c: &Call) -> Reply {
    let con = b.console();
    let since = c.q("since").map(js::str_number).filter(|n| !n.is_nan() && *n != 0.0).unwrap_or(0.0);
    let talk = match c.q("talk") {
        Some(t) => js::str_number(t),
        None => -1.0,
    };
    Reply::ok(con.view(since, !c.local, talk))
}

/// GET /api/lab/console/choices.
pub fn get_choices(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::ok(json!({ "engines": [], "brains": [], "rental": { "brains": [], "cards": [], "engines": [] } }));
    }
    let con = b.console();
    let cfg = b.cfg();
    match rental_choices(&forge_dir(&cfg, &b.machine)) {
        Ok(r) => Reply::ok(json!({ "engines": con.engines(), "brains": con.brains(), "rental": r })),
        Err(f) => fail_reply(&con, "", f),
    }
}

/// Any other GET under /api/lab/console: Node's 404.
pub fn get_other(_b: &Brain, _c: &Call) -> Reply {
    Reply::err(404, "no")
}

/// POST /api/lab/console/*: this computer only.
pub fn post_console(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The console only takes commands on this computer itself. Other devices can watch it.");
    }
    let con = b.console();
    let body = c.body.clone().filter(|v| truthy(Some(v))).unwrap_or(json!({}));
    let sget = |k: &str| match get(&body, k) {
        x if truthy(x) => js::string(x),
        _ => String::new(),
    };
    let mut side = js::string_or_empty(get(&body, "side"));
    let p = c.path.as_str();
    let r: Out<Value> = match p {
        "/api/lab/console/allow" => con.allow(get(&body, "on") == Some(&json!(true))),
        "/api/lab/console/send" => {
            let s = if side.is_empty() { "server".to_string() } else { side.clone() };
            let text = match get(&body, "text") {
                None | Some(Value::Null) => String::new(),
                x => js::string(x),
            };
            con.send(&s, &js::slice(&text, 20000))
        }
        "/api/lab/console/stop" => {
            let w = if sget("what").is_empty() { "all".to_string() } else { sget("what") };
            Ok(match w.as_str() {
                "server" => con.unload(),
                "reply" | "model" => con.stop_reply(),
                "command" | "tool" => con.stop(),
                _ => con.stop_here(),
            })
        }
        "/api/lab/console/setup" => Ok(con.save_setup(get(&body, "setup").filter(|v| truthy(Some(v))).unwrap_or(&json!({})))),
        "/api/lab/console/newchat" => Ok(con.new_chat()),
        "/api/lab/console/answer" => {
            side = "chat".into();
            let text = match get(&body, "text") {
                None | Some(Value::Null) => String::new(),
                x => js::string(x),
            };
            con.tool_answer(&sget("id"), &text)
        }
        "/api/lab/console/tojob" => Ok(con.set_to_job(get(&body, "on") != Some(&json!(false)))),
        "/api/lab/console/load" => con.must().and_then(|_| {
            side = "server".into();
            con.load_form(&body)
        }),
        "/api/lab/console/rental/plan" => con.rental_plan(get(&body, "form").filter(|v| truthy(Some(v))).unwrap_or(&json!({}))),
        "/api/lab/console/rental/end" => {
            side = "server".into();
            con.end_rental()
        }
        "/api/lab/console/rentals" => {
            side = "server".into();
            con.rentals_look()
        }
        "/api/lab/console/rental/takeover" => {
            side = "server".into();
            con.take_over(&sget("pod"), get(&body, "hours"), get(&body, "dollars"))
        }
        "/api/lab/console/rental/endpod" => {
            side = "server".into();
            con.end_pod(&sget("pod"))
        }
        "/api/lab/console/usebob" => {
            side = "server".into();
            con.use_bob(get(&body, "on") != Some(&json!(false)))
        }
        "/api/lab/console/decide" => {
            let send = get(&body, "send") == Some(&json!(true));
            let nb = get(&body, "body").and_then(Value::as_str).map(|s| s.chars().take(2_000_000).collect());
            con.decide(get(&body, "id"), send, nb)
        }
        "/api/lab/console/hold" => con.set_hold(get(&body, "on") == Some(&json!(true))),
        "/api/lab/console/clear" => Ok(con.clear()),
        "/api/lab/console/button" => {
            let int = |k: &str| get(&body, k).filter(|v| js::is_integer(Some(v))).map(|v| js::number(Some(v)) as i64);
            if truthy(get(&body, "add")) {
                con.add_button(&body["add"])
            } else if let Some(i) = int("remove") {
                con.remove_button(i)
            } else if let Some(i) = int("press") {
                con.press_button(i)
            } else {
                let seq = con.st().seq as f64;
                Ok(con.view(seq, false, -1.0))
            }
        }
        _ => return Reply::err(404, "no"),
    };
    match r {
        Ok(v) => Reply::ok(v),
        Err(f) => fail_reply(&con, &side, f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_read_as_words_never_a_shell() {
        assert_eq!(parse_line(r#"node "a b.mjs" 'c d' e\f "" x"#).unwrap(), vec!["node", "a b.mjs", "c d", r"e\f", "", "x"]);
        assert_eq!(parse_line("a \"b").unwrap_err(), Fail::Words("A quote is left open.".into()));
        assert_eq!(parse_line("a\nb").unwrap_err(), Fail::Words("One line at a time.".into()));
        assert!(parse_line(&"x".repeat(1001)).is_err());
    }

    #[test]
    fn commands_are_checked_as_node_checks_them() {
        let dir = if cfg!(windows) { r"C:\lab" } else { "/lab" };
        let yes = |_: &Path| true;
        let src = |_: &Path| String::new();
        let w = |s: &str| parse_line(s).unwrap();
        let c = check_command(&w("node tools/pick.mjs --url {url}"), dir, "http://127.0.0.1:5", "linux", "node", &yes, &src).unwrap();
        assert_eq!(c.args[1..], ["--url".to_string(), "http://127.0.0.1:5".to_string()]);
        assert_eq!(c.label, "node tools/pick.mjs --url {url}");
        assert!(c.args[0].ends_with("pick.mjs"));
        assert_eq!(check_command(&w("node ../x.mjs"), dir, "", "linux", "node", &yes, &src).unwrap_err(), Fail::Words("Only scripts in the model-lab folder run here.".into()));
        assert_eq!(check_command(&w("node forge/forge.mjs"), dir, "", "linux", "node", &yes, &src).unwrap_err(), Fail::Words("Run the Forge as \"forge --status\", \"forge --places\" or \"forge --kill <podId>\". It never rents from here: a rental starts only from its purchase card.".into()));
        let rents = |_: &Path| "fetch('https://rest.runpod.io/v1')".to_string();
        assert_eq!(check_command(&w("node r.mjs"), dir, "", "linux", "node", &yes, &rents).unwrap_err(), Fail::Words("r.mjs can rent a card, so it doesn't run from the command line. Rentals start only from a purchase card.".into()));
        assert_eq!(check_command(&w("python a.py"), dir, "", "win32", "node", &yes, &src).unwrap().exe, "python");
        assert_eq!(check_command(&w("forge --kill"), dir, "", "linux", "node", &yes, &src).unwrap_err(), Fail::Words("Name the pod: \"forge --kill <podId>\". A bare --kill would delete every Forge card.".into()));
        assert_eq!(check_command(&w("forge --places eu-1;rm"), dir, "", "linux", "node", &yes, &src).unwrap().args[2], "eu-1rm");
        assert_eq!(check_command(&w("node x.mjs {url}"), dir, "", "linux", "node", &yes, &src).unwrap_err(), Fail::Words("{url} is the server loaded here, and none is. Load one on the server side first (\"load <brain>\").".into()));
        assert_eq!(check_command(&w("rm -rf"), dir, "", "linux", "node", &yes, &src).unwrap_err(), Fail::Words("\"rm\" isn't a command here. Use node, python or forge, or \"help\".".into()));
    }

    #[test]
    fn setup_is_cleaned_as_node_cleans_it() {
        let s = clean_setup(&json!({ "temperature": "1.234", "top_k": 500, "seed": null, "think": "yes", "tools": "practice", "system": 5 }), &json!({ "seed": 7, "think": true }));
        assert_eq!(s, json!({ "temperature": 1.23, "top_p": 0.95, "top_k": 200, "min_p": 0.05, "repeat_penalty": 1, "max_tokens": 2048, "seed": 7, "ctx": 8192, "think": true, "showThink": true, "stream": true, "toolReplies": true, "cpuOk": true, "tools": "practice", "system": "5" }));
        let b = chat_body(&s, &[json!({ "role": "user", "content": "hi" })], &json!([]));
        assert_eq!(b["messages"], json!([{ "role": "system", "content": "5" }, { "role": "user", "content": "hi" }]));
        assert_eq!(b["seed"], 7);
        assert_eq!(b["chat_template_kwargs"], json!({ "enable_thinking": true }));
    }

    #[test]
    fn paths_and_keys_hide_as_node_hides_them() {
        assert_eq!(hide_paths(r"saved C:\Program Files\Bob\out.log now"), "saved …/out.log now");
        assert_eq!(hide_paths("saved /srv/lab/x.txt"), "saved …/x.txt");
        // Node's quirk: a drive path runs on past spaces up to the last slash, so a second path after it goes with it.
        assert_eq!(hide_paths(r"saved C:\Program Files\Bob\out.log and /srv/lab/x.txt"), "saved …/x.txt");
        assert_eq!(hide_headers(&[("authorization".into(), "Bearer x".into()), ("content-type".into(), "a".into())]), json!({ "authorization": "[hidden]", "content-type": "a" }));
        let mut e = BTreeMap::new();
        e.insert("PATH".to_string(), "/bin".to_string());
        e.insert("HF_TOKEN".to_string(), "made-up".to_string());
        e.insert("MY_API_KEY".to_string(), "made-up".to_string());
        assert_eq!(clean_env(&e, &BTreeMap::from([("RUNPOD_API_KEY".to_string(), "k".to_string())])).keys().cloned().collect::<Vec<_>>(), vec!["PATH", "RUNPOD_API_KEY"]);
        assert_eq!(channel_of("  pod abc rented", "forge"), "server");
        assert_eq!(channel_of("  loss 0.3", "forge"), "model");
        assert_eq!(channel_of("step 3/10 loss", "tool"), "model");
        assert_eq!(channel_of("hello", "tool"), "tool");
    }

    #[test]
    fn forge_status_lines_read_as_node_reads_them() {
        let s = parse_forge_status("12:00:01 abc123xyz bob-forge-r1 RUNNING NVIDIA H200 $3.59/h\r\nnoise\n12:00:02 short bob-forge x y $1/h\n");
        assert_eq!(s, vec![json!({ "pod": "abc123xyz", "name": "bob-forge-r1", "status": "RUNNING", "gpu": "NVIDIA H200", "perHour": 3.59, "forge": true })]);
        assert!(forge_log_name("forge-2026-11-06T09-00-00.log") && !forge_log_name("forge-x.log"));
    }
}
