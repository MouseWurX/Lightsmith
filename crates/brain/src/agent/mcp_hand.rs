// The "Connected apps (MCP)" Hand (mcp.js): the brain talks to apps that have an MCP server (an Unreal Engine or
// Blender add-on, an editor's plugin) and uses the tools they offer. MCP (Model Context Protocol) is a common way for
// an app to offer tools to an assistant: each tool has a name, a short description and the inputs it takes.
//
// The model sees two small tools, mcp_tools (an app's tools and their inputs) and mcp_use (one tool, with its inputs),
// not every app's tools: an app can offer 50 of them, and their descriptions would fill a small model's prompt.
//
// Two ways to reach an app (both from the MCP spec, protocol 2025-06-18):
// - a program started here (stdio: one JSON-RPC message per line on its standard input and output), e.g. "uvx ...";
//   it starts with the Run Hand's rules (hands_run.rs safe_env, launch_plan) and the quiet environment of
//   no_data_out.rs, so nothing it runs sends usage data;
// - an address (Streamable HTTP: a POST per message, answered with JSON or a short event stream, with the
//   Mcp-Session-Id kept), e.g. http://127.0.0.1:8000/mcp. Only this computer's own addresses while "Don't send
//   anything out" is on (hands.rs address_problem).
//
// A started app is kept in a process-wide map and stopped after 5 minutes unused, when the Hand goes off, or by
// stop_all_servers. An app that fails 3 times in a row is paused for 3 minutes (the circuit breaker); its own "no" to
// a call is an answer, not a failure. Every mcp_use shows a card with the app, the tool and its exact inputs (unless
// "Work without asking" is on), and the hard limits apply to the inputs (inputs_problem).
//
// The connection is behind `Way` and `Conn`, so unit tests talk to a fake app; `Real` starts the program or reaches
// the address.
//
// Not ported: the Settings routes that add, check, import and remove apps (mcp.js addServer, checkServer,
// importSetup), the list of running things that Node's Stop everything walks (`track`), and sealing new plain env
// values on save (a save here writes the values as they were on disk).

use super::{unsupported, Built, Env};
use crate::hands::{self, Cx};
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const TOOLS: &[&str] = &["mcp_tools", "mcp_use"];
/// IDLE_MS: a started app stops after 5 minutes unused.
pub const IDLE: Duration = Duration::from_secs(5 * 60);
/// START_MS: the first start can be slow (uvx fetches the server once).
const START: Duration = Duration::from_secs(90);
const MAX_RESULT: usize = 8000;
pub const PROTOCOL: &str = "2025-06-18";
/// The circuit breaker: PAUSE_AFTER failures in a row pause the app for PAUSE_MS.
pub const PAUSE_AFTER: u32 = 3;
pub const PAUSE_MS: i64 = 3 * 60_000;
/// The most a message from an app may hold.
const MAX_MESSAGE: usize = 20_000_000;

// ---------------------------------------------------------------- the connection

/// Why a request failed. `app_said`: the app's own "no" (an answer, not a failure of the app); `forgot`: the app
/// answered 404 for our session (it restarted), so the call can be tried once more on a fresh connection.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub msg: String,
    pub app_said: bool,
    pub forgot: bool,
}

impl Fail {
    pub fn new(msg: impl Into<String>) -> Fail {
        Fail { msg: msg.into(), app_said: false, forgot: false }
    }
    fn said(msg: impl Into<String>) -> Fail {
        Fail { msg: msg.into(), app_said: true, forgot: false }
    }
    /// mcp.js lost: the app restarted (it forgot the connection, or the connection closed).
    fn lost(&self) -> bool {
        self.forgot || super::jsre::test("connection is closed|forgot this connection|ECONNRESET|socket hang up", "i", &self.msg)
    }
}

/// One connection to an app: requests with an answer, notifications without one.
pub trait Conn: Send + Sync {
    fn request(&self, method: &str, params: Option<Value>, timeout: Duration, stop: &AtomicBool) -> Result<Value, Fail>;
    fn notify(&self, method: &str, params: Option<Value>);
    /// The protocol version the app agreed to (sent on every later HTTP request).
    fn agreed(&self, _protocol: &str) {}
    fn closed(&self) -> bool;
    fn close(&self);
}

/// How an app is reached: `Real` starts its program or reaches its address; tests pass a fake app.
pub trait Way: Send + Sync {
    fn open(&self, sv: &Value, cx: &Cx) -> Result<Arc<dyn Conn>, Fail>;
}

/// The real apps.
pub struct Real;

impl Way for Real {
    fn open(&self, sv: &Value, cx: &Cx) -> Result<Arc<dyn Conn>, Fail> {
        let url = js::string_or_empty(sv.get("url"));
        if !url.is_empty() {
            return Ok(Arc::new(Http::new(&url)));
        }
        Stdio::start(&launch(sv, cx))
    }
}

/// A program to start: the file, its arguments, the folder and the whole environment.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub cmd: String,
    pub file: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, String)>,
}

/// mcp.js extraDirs: GUI apps on Mac and Linux often start with a short PATH.
fn extra_dirs(m: &crate::Machine) -> Vec<String> {
    let h = &m.home_dir;
    let ps = |p: PathBuf| js::ps(&p);
    if m.os() == "win" {
        let appdata = m.env("APPDATA").filter(|a| !a.is_empty()).map(PathBuf::from).unwrap_or_else(|| h.join("AppData").join("Roaming"));
        vec![ps(h.join(".local").join("bin")), ps(h.join(".cargo").join("bin")), ps(appdata.join("npm"))]
    } else {
        vec![ps(h.join(".local").join("bin")), ps(h.join(".cargo").join("bin")), "/opt/homebrew/bin".into(), "/usr/local/bin".into(), "/usr/bin".into(), "/bin".into()]
    }
}

/// mcp.js childPath: the environment's PATH (whatever its case) with the usual program folders added.
pub fn child_path(env: &BTreeMap<String, String>, extra: &[String], windows: bool) -> (String, String) {
    let key = env.keys().find(|k| k.to_uppercase() == "PATH").cloned().unwrap_or_else(|| "PATH".into());
    let delim = if windows { ';' } else { ':' };
    let mut parts: Vec<String> = env.get(&key).map(String::as_str).unwrap_or("").split(delim).filter(|d| !d.is_empty()).map(String::from).collect();
    for d in extra {
        if !parts.contains(d) {
            parts.push(d.clone());
        }
    }
    (key, parts.join(&delim.to_string()))
}

/// mcp.js findProgram: a bare program name found on PATH (and the usual folders), else the app's own uv for uv and
/// uvx, else the name as it is.
fn find_program(cmd: &str, path: &str, cx: &Cx) -> String {
    let m = cx.m;
    let windows = m.os() == "win";
    if cmd.is_empty() || js::is_abs(cmd) || cmd.contains(['/', '\\']) {
        return cmd.to_string();
    }
    let has_ext = Path::new(cmd).extension().is_some();
    let exts: Vec<String> = if windows && !has_ext { m.env("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD").split(';').filter(|e| !e.is_empty()).map(str::to_lowercase).collect() } else { vec![String::new()] };
    for dir in path.split(if windows { ';' } else { ':' }) {
        for e in &exts {
            let f = Path::new(dir).join(format!("{cmd}{e}"));
            if f.is_file() {
                return js::ps(&f);
            }
        }
    }
    if super::jsre::test("^uvx?$", "i", cmd) {
        let agent = js::string_or_empty(cx.cfg.get("agentDir"));
        if !agent.is_empty() {
            let own = Path::new(&agent).join("audio-workshop").join(m.exe_name(&cmd.to_lowercase()));
            if own.is_file() {
                return js::ps(&own);
            }
        }
    }
    cmd.to_string()
}

/// How a stdio app starts (mcp.js spawnIt): the computer's environment without keys and tokens, the app's own env
/// values (opened from the locked box when sealed), PATH with the usual folders, then the no-data-out switches last.
pub fn launch(sv: &Value, cx: &Cx) -> Launch {
    let m = cx.m;
    let windows = m.os() == "win";
    let mut env: BTreeMap<String, String> = super::hands_run::safe_env(&m.env, windows, &[]).into_iter().collect();
    let mut own = sv.get("env").cloned().unwrap_or(json!({}));
    if own.as_object().is_some_and(|o| o.values().any(|v| v.as_str().is_some_and(crate::secret_box::is_locked))) {
        let data = PathBuf::from(js::string_or_empty(cx.cfg.get("dataDir")));
        let b = crate::secret_box::open_box(&data, m, &crate::outside::Real);
        own = crate::secret_box::open_copy(&own, &b, true);
    }
    for (k, v) in own.as_object().into_iter().flatten() {
        if let Some(t) = v.as_str() {
            env.insert(k.clone(), t.to_string());
        }
    }
    let (key, path) = child_path(&env, &extra_dirs(m), windows);
    env.retain(|k, _| k.to_uppercase() != "PATH" || k == &key);
    env.insert(key, path.clone());
    crate::no_data_out::add(&mut env);
    let cmd = js::string_or_empty(sv.get("cmd"));
    let args: Vec<String> = sv.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let (file, args) = super::hands_run::launch_plan(&find_program(&cmd, &path, cx), &args, windows);
    let cwd = Some(js::string_or_empty(sv.get("cwd"))).filter(|c| !c.is_empty()).unwrap_or_else(|| js::ps(&m.home_dir));
    Launch { cmd, file, args, cwd, env: env.into_iter().collect() }
}

/// What one line from an app asks of us, and the answers it carries (mcp.js onMessage).
#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// The app asks something: only ping is answered; this is the answer to write back.
    Asks(Value),
    /// The answer to our request `id`.
    Answer(i64, Result<Value, Fail>),
}

/// mcp.js onMessage: one line (a message or a batch). Lines that aren't JSON are logs some servers print on stdout;
/// notifications (logs, progress, list changed) are not needed.
pub fn incoming(line: &str) -> Vec<Incoming> {
    let Ok(m) = serde_json::from_str::<Value>(line) else { return vec![] };
    let mut out = Vec::new();
    for one in js::concat_list(Some(&m)) {
        let Some(o) = one.as_object() else { continue };
        if o.contains_key("method") && o.contains_key("id") {
            let answer = if o["method"] == "ping" { json!({ "jsonrpc": "2.0", "id": o["id"], "result": {} }) } else { json!({ "jsonrpc": "2.0", "id": o["id"], "error": { "code": -32601, "message": "This client does not offer that." } }) };
            out.push(Incoming::Asks(answer));
            continue;
        }
        let Some(id) = o.get("id").and_then(Value::as_i64) else { continue };
        out.push(Incoming::Answer(id, answer_of(&one)));
    }
    out
}

fn answer_of(one: &Value) -> Result<Value, Fail> {
    match one.get("error").filter(|e| js::truthy(Some(e))) {
        Some(e) => Err(Fail::said(js::slice(&{
            let m = e.get("message").filter(|m| js::truthy(Some(m)));
            m.map(|m| js::string(Some(m))).unwrap_or_else(|| "The app said no.".into())
        }, 500))),
        None => Ok(one.get("result").cloned().unwrap_or(Value::Null)),
    }
}

/// readHttpReply's pick: the answer to `id` in a message or batch, if it is there.
pub fn pick(m: &Value, id: i64) -> Option<Result<Value, Fail>> {
    js::concat_list(Some(m)).iter().find(|one| one.get("id").and_then(Value::as_i64) == Some(id)).map(answer_of)
}

/// readHttpReply for an event stream: the first event whose data answers `id`.
pub fn read_events(r: &mut dyn BufRead, id: i64) -> Result<Value, Fail> {
    let mut data: Vec<String> = Vec::new();
    let mut total = 0usize;
    loop {
        let mut line = String::new();
        let n = r.read_line(&mut line).map_err(|_| Fail::new("The app closed the reply without an answer."))?;
        total += n;
        if total > MAX_MESSAGE {
            return Err(Fail::new("The app sent a message too big to read."));
        }
        let end = n == 0;
        let l = line.trim_end_matches(['\r', '\n']);
        if end || l.is_empty() {
            if !data.is_empty() {
                let text = data.join("\n");
                data.clear();
                if let Ok(m) = serde_json::from_str::<Value>(&text) {
                    if let Some(got) = pick(&m, id) {
                        return got;
                    }
                }
            }
            if end {
                return Err(Fail::new("The app closed the reply without an answer."));
            }
            continue;
        }
        if let Some(d) = l.strip_prefix("data:") {
            data.push(d.strip_prefix(' ').unwrap_or(d).to_string());
        }
    }
}

/// readHttpReply for plain JSON.
pub fn read_json_reply(text: &str, id: i64) -> Result<Value, Fail> {
    if js::trim(text).is_empty() {
        return Err(Fail::new("The app sent an empty reply."));
    }
    let m: Value = serde_json::from_str(text).map_err(|_| Fail::new("The app sent a reply that isn't JSON."))?;
    pick(&m, id).unwrap_or_else(|| Err(Fail::new("The app's reply didn't match the question.")))
}

/// Waits for an answer on `rx`, giving up at the time limit or on Stop.
fn wait_answer(rx: &mpsc::Receiver<Result<Value, Fail>>, timeout: Duration, stop: &AtomicBool, gone: &dyn Fn() -> String) -> Result<Value, Fail> {
    let until = Instant::now() + timeout;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(r) => return r,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Fail::new(gone())),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if stop.load(Ordering::SeqCst) {
                    return Err(Fail::new("Stopped."));
                }
                if Instant::now() >= until {
                    return Err(Fail::new(format!("The app didn't answer within {} seconds.", (timeout.as_secs_f64()).round() as u64)));
                }
            }
        }
    }
}

type Waiter = mpsc::Sender<Result<Value, Fail>>;

/// A program started here, talking one JSON message per line.
struct Stdio {
    stdin: Mutex<Option<std::process::ChildStdin>>,
    child: Mutex<std::process::Child>,
    pending: Mutex<HashMap<i64, Waiter>>,
    next: AtomicI64,
    why: Mutex<Option<String>>,
    err: Mutex<String>,
}

impl Stdio {
    fn start(l: &Launch) -> Result<Arc<dyn Conn>, Fail> {
        use std::process::{Command, Stdio as Pipe};
        let mut c = Command::new(&l.file);
        c.args(&l.args).current_dir(&l.cwd).env_clear().envs(l.env.iter().map(|(k, v)| (k, v)));
        crate::no_data_out::apply(&mut c);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            c.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let mut child = c.stdin(Pipe::piped()).stdout(Pipe::piped()).stderr(Pipe::piped()).spawn().map_err(|e| {
            Fail::new(if e.kind() == std::io::ErrorKind::NotFound { format!("Couldn't find the program {}. Is it installed?", l.cmd) } else { e.to_string() })
        })?;
        let (out, err) = (child.stdout.take(), child.stderr.take());
        let me = Arc::new(Stdio { stdin: Mutex::new(child.stdin.take()), child: Mutex::new(child), pending: Mutex::new(HashMap::new()), next: AtomicI64::new(1), why: Mutex::new(None), err: Mutex::new(String::new()) });
        if let Some(err) = err {
            let me = me.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(err);
                let mut buf = [0u8; 4096];
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut e = me.err.lock().unwrap();
                    e.push_str(&String::from_utf8_lossy(&buf[..n]));
                    let len = js::len16(&e);
                    if len > 2000 {
                        *e = js::slice_from(&e, len - 2000);
                    }
                }
            });
        }
        if let Some(out) = out {
            let me = me.clone();
            std::thread::spawn(move || me.read_out(out));
        }
        Ok(me)
    }

    fn read_out(&self, out: std::process::ChildStdout) {
        let mut r = BufReader::new(out);
        loop {
            let mut buf = Vec::new();
            match (&mut r).take(MAX_MESSAGE as u64 + 1).read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) if buf.len() > MAX_MESSAGE => {
                    self.fail("The app sent a message too big to read.".into());
                    return;
                }
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&buf);
            let line = js::trim(&line);
            if line.is_empty() {
                continue;
            }
            for one in incoming(line) {
                match one {
                    Incoming::Asks(a) => self.write(&a),
                    Incoming::Answer(id, r) => {
                        if let Some(w) = self.pending.lock().unwrap().remove(&id) {
                            let _ = w.send(r);
                        }
                    }
                }
            }
        }
        // Its output ended: it stopped (or is stopping).
        let mut code = None;
        for _ in 0..100 {
            match self.child.lock().unwrap().try_wait() {
                Ok(Some(s)) => {
                    code = s.code();
                    break;
                }
                Ok(None) => {}
                Err(_) => break,
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let err = self.err.lock().unwrap().clone();
        let err = js::trim(&err);
        let tail = if err.is_empty() {
            String::new()
        } else {
            let lines: Vec<&str> = err.split('\n').map(|l| l.trim_end_matches('\r')).collect();
            format!(": {}", lines[lines.len().saturating_sub(3)..].join(" "))
        };
        self.fail(format!("The app's MCP server stopped (exit code {}){tail}.", code.map_or("null".to_string(), |c| c.to_string())));
    }

    fn write(&self, msg: &Value) {
        if self.why.lock().unwrap().is_some() {
            return;
        }
        if let Some(si) = self.stdin.lock().unwrap().as_mut() {
            let _ = si.write_all(format!("{msg}\n").as_bytes()).and_then(|_| si.flush());
        }
    }

    fn fail(&self, why: String) {
        {
            let mut w = self.why.lock().unwrap();
            if w.is_some() {
                return;
            }
            *w = Some(why.clone());
        }
        for (_, p) in self.pending.lock().unwrap().drain() {
            let _ = p.send(Err(Fail::new(why.clone())));
        }
    }
}

impl Conn for Stdio {
    fn request(&self, method: &str, params: Option<Value>, timeout: Duration, stop: &AtomicBool) -> Result<Value, Fail> {
        if let Some(w) = self.why.lock().unwrap().clone() {
            return Err(Fail::new(w));
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut msg = json!({ "jsonrpc": "2.0", "id": id, "method": method });
        if let Some(p) = params {
            msg["params"] = p;
        }
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.write(&msg);
        let r = wait_answer(&rx, timeout, stop, &|| self.why.lock().unwrap().clone().unwrap_or_else(|| "The connection is closed.".into()));
        self.pending.lock().unwrap().remove(&id);
        r
    }

    fn notify(&self, method: &str, params: Option<Value>) {
        let mut msg = json!({ "jsonrpc": "2.0", "method": method });
        if let Some(p) = params {
            msg["params"] = p;
        }
        self.write(&msg);
    }

    fn closed(&self) -> bool {
        self.why.lock().unwrap().is_some()
    }

    fn close(&self) {
        drop(self.stdin.lock().unwrap().take());
        super::run_code::kill_tree(&mut self.child.lock().unwrap());
        let _ = self.child.lock().unwrap().try_wait();
        self.fail("Closed.".into());
    }
}

/// An app at an address (Streamable HTTP), reached through curl (outside.rs Curl: the address, headers and body go on
/// its standard input, never its command line).
struct Http {
    url: String,
    session: Arc<Mutex<String>>,
    protocol: Mutex<String>,
    next: AtomicI64,
    why: Mutex<Option<String>>,
}

impl Http {
    fn new(url: &str) -> Http {
        Http { url: url.to_string(), session: Arc::new(Mutex::new(String::new())), protocol: Mutex::new(String::new()), next: AtomicI64::new(1), why: Mutex::new(None) }
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut h = vec![("content-type".to_string(), "application/json".to_string()), ("accept".to_string(), "application/json, text/event-stream".to_string())];
        let s = self.session.lock().unwrap().clone();
        if !s.is_empty() {
            h.push(("mcp-session-id".into(), s));
        }
        let p = self.protocol.lock().unwrap().clone();
        if !p.is_empty() {
            h.push(("mcp-protocol-version".into(), p));
        }
        h
    }

    /// One POST and its answer (for a request, the reply to `id`), with the time limit and Stop.
    fn post(&self, msg: &Value, id: Option<i64>, timeout: Duration, stop: &AtomicBool) -> Result<Value, Fail> {
        let cut = crate::outside::Cut::new();
        let (tx, rx) = mpsc::channel();
        let (url, headers, body, session, cut2) = (self.url.clone(), self.headers(), msg.to_string(), self.session.clone(), cut.clone());
        let initialize = msg["method"] == "initialize";
        std::thread::spawn(move || {
            let r = (|| -> Result<Value, Fail> {
                use crate::outside::Fetch;
                let had = !session.lock().unwrap().is_empty();
                let o = crate::outside::Curl.send_web("POST", &url, &headers, body.as_bytes(), &cut2).map_err(|_| Fail::new(format!("Nothing is answering at {url}. Is the app open with its MCP plugin running?")))?;
                if let Some(sid) = o.header("mcp-session-id").filter(|s| !s.is_empty()) {
                    *session.lock().unwrap() = sid.to_string();
                }
                if o.status == 404 && had && !initialize {
                    return Err(Fail { msg: "The app forgot this connection (it restarted?). Try again.".into(), app_said: false, forgot: true });
                }
                if !(200..300).contains(&o.status) && o.status != 202 {
                    let hint = if o.status == 404 || o.status == 405 { " (is that the right address? This client speaks the newer \"Streamable HTTP\" kind)" } else { "" };
                    return Err(Fail::new(format!("The app answered {}{hint}.", o.status)));
                }
                let Some(id) = id else { return Ok(Value::Null) };
                let events = o.header("content-type").unwrap_or("").contains("text/event-stream");
                let mut r = BufReader::new(o.body);
                if events {
                    return read_events(&mut r, id);
                }
                let mut bytes = Vec::new();
                (&mut r).take(MAX_MESSAGE as u64 + 1).read_to_end(&mut bytes).map_err(|_| Fail::new("The app sent an empty reply."))?;
                if bytes.len() > MAX_MESSAGE {
                    return Err(Fail::new("The app sent a message too big to read."));
                }
                read_json_reply(&String::from_utf8_lossy(&bytes), id)
            })();
            let _ = tx.send(r);
        });
        let r = wait_answer(&rx, timeout, stop, &|| "The connection is closed.".into());
        if r.is_err() {
            cut.cut();
        }
        r
    }
}

impl Conn for Http {
    fn request(&self, method: &str, params: Option<Value>, timeout: Duration, stop: &AtomicBool) -> Result<Value, Fail> {
        if let Some(w) = self.why.lock().unwrap().clone() {
            return Err(Fail::new(w));
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut msg = json!({ "jsonrpc": "2.0", "id": id, "method": method });
        if let Some(p) = params {
            msg["params"] = p;
        }
        self.post(&msg, Some(id), timeout, stop)
    }

    fn notify(&self, method: &str, params: Option<Value>) {
        let mut msg = json!({ "jsonrpc": "2.0", "method": method });
        if let Some(p) = params {
            msg["params"] = p;
        }
        let _ = self.post(&msg, None, Duration::from_secs(10), &AtomicBool::new(false));
    }

    fn agreed(&self, protocol: &str) {
        *self.protocol.lock().unwrap() = protocol.to_string();
    }

    fn closed(&self) -> bool {
        self.why.lock().unwrap().is_some()
    }

    fn close(&self) {
        let mut w = self.why.lock().unwrap();
        if w.is_some() {
            return;
        }
        *w = Some("Closed.".into());
        // The app is told the session is over, in the background (at most 3 seconds).
        if !self.session.lock().unwrap().is_empty() {
            let (url, headers) = (self.url.clone(), self.headers());
            std::thread::spawn(move || {
                use crate::outside::Fetch;
                let cut = crate::outside::Cut::new();
                let c2 = cut.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    c2.cut();
                });
                if let Ok(mut o) = crate::outside::Curl.send_web("DELETE", &url, &headers, &[], &cut) {
                    let _ = std::io::copy(&mut o.body, &mut std::io::sink());
                }
            });
        }
    }
}

// ---------------------------------------------------------------- running apps: started when needed, stopped when idle

struct Running {
    conn: Arc<dyn Conn>,
    key: String,
    used: Instant,
    /// The app's full tool list, from the app itself (asked once while it runs).
    tools: Option<Vec<Value>>,
}

fn live() -> &'static Mutex<HashMap<String, Running>> {
    static L: OnceLock<Mutex<HashMap<String, Running>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// mcp.js liveServers: the apps started now, by id.
pub fn live_servers() -> Vec<String> {
    live().lock().unwrap().keys().cloned().collect()
}

/// mcp.js stopServer.
pub fn stop_server(id: &str) -> bool {
    let x = live().lock().unwrap().remove(id);
    match x {
        Some(x) => {
            x.conn.close();
            true
        }
        None => false,
    }
}

/// mcp.js stopAllServers: when the Hand goes off, and for a Stop everything.
pub fn stop_all_servers() -> usize {
    live_servers().iter().filter(|id| stop_server(id)).count()
}

fn touch(id: &str) {
    if let Some(x) = live().lock().unwrap().get_mut(id) {
        x.used = Instant::now();
    }
}

/// Stops apps unused for IDLE (and forgets any that stopped by themselves), every few seconds.
fn ensure_reaper() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(5));
            let old: Vec<String> = live().lock().unwrap().iter().filter(|(_, x)| x.used.elapsed() >= IDLE || x.conn.closed()).map(|(id, _)| id.clone()).collect();
            for id in old {
                stop_server(&id);
            }
        });
    });
}

fn key_of(sv: &Value) -> String {
    json!([sv["url"], sv["cmd"], sv["args"], sv["cwd"], sv["env"]]).to_string()
}

fn s(v: &Value, k: &str) -> String {
    js::string_or_empty(v.get(k))
}

/// What a connected-app job needs: the settings and computer, the way to the apps, Stop, and the clock.
pub struct Mx<'a> {
    pub cx: Cx<'a>,
    pub os: &'static str,
    pub way: &'a dyn Way,
    pub stop: &'a AtomicBool,
}

impl<'a> Mx<'a> {
    pub fn new(env: &'a Env, way: &'a dyn Way, stop: &'a AtomicBool) -> Built<Mx<'a>> {
        let Some(m) = env.machine.as_ref() else { return unsupported("the Connected apps Hand without the computer's details") };
        let os = match env.os {
            super::Os::Win => "win",
            super::Os::Mac => "mac",
            super::Os::Linux => "linux",
        };
        Ok(Mx { cx: Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() }, os, way, stop })
    }
    fn cfg(&self) -> &Value {
        self.cx.cfg
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    fn log(&self, text: &str) {
        crate::logbook::log(self.cfg(), "hands", text);
    }
}

/// mcp.js connect: the running app, or a fresh start (initialize, then notifications/initialized).
fn connect(mx: &Mx, sv: &Value) -> Result<Arc<dyn Conn>, Fail> {
    let id = s(sv, "id");
    let key = key_of(sv);
    {
        let mut l = live().lock().unwrap();
        if let Some(x) = l.get_mut(&id) {
            if !x.conn.closed() && x.key == key {
                x.used = Instant::now();
                return Ok(x.conn.clone());
            }
        }
    }
    stop_server(&id);
    let why = hands::server_problem(&mx.cx, sv);
    let name = s(sv, "name");
    if !why.is_empty() {
        return Err(Fail::new(format!("Lightsmith won't start {name}: {why}")));
    }
    let url = s(sv, "url");
    let how = if url.is_empty() {
        let mut all = vec![s(sv, "cmd")];
        all.extend(sv["args"].as_array().into_iter().flatten().map(|a| js::string(Some(a))));
        format!("started ({})", all.join(" "))
    } else {
        format!("at {url}")
    };
    mx.log(&format!("connected app: {name} {how}"));
    let conn = mx.way.open(sv, &mx.cx)?;
    let init = json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": { "name": "Lightsmith", "version": env!("CARGO_PKG_VERSION") } });
    let info = match conn.request("initialize", Some(init), START, mx.stop) {
        Ok(i) => i,
        Err(e) => {
            conn.close();
            return Err(e);
        }
    };
    let agreed = info.get("protocolVersion").and_then(Value::as_str).filter(|p| !p.is_empty()).unwrap_or(PROTOCOL).to_string();
    conn.agreed(&agreed);
    conn.notify("notifications/initialized", None);
    let old = live().lock().unwrap().insert(id, Running { conn: conn.clone(), key, used: Instant::now(), tools: None });
    if let Some(o) = old {
        o.conn.close();
    }
    ensure_reaper();
    Ok(conn)
}

/// mcp.js listTools: every tool the app offers (all pages, at most 10).
fn list_tools(conn: &dyn Conn, stop: &AtomicBool) -> Result<Vec<Value>, Fail> {
    let mut out = Vec::new();
    let mut cursor: Option<Value> = None;
    for _ in 0..10 {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let r = conn.request("tools/list", Some(params), Duration::from_secs(30), stop)?;
        out.extend(r.get("tools").and_then(Value::as_array).cloned().unwrap_or_default());
        cursor = r.get("nextCursor").filter(|c| js::truthy(Some(c))).cloned();
        if cursor.is_none() {
            break;
        }
    }
    Ok(out.into_iter().filter(|t| t.get("name").is_some_and(Value::is_string)).collect())
}

/// mcp.js remember: what the app said about itself, kept in its entry (mcp-servers.json).
fn remember(cfg: &Value, id: &str, patch: Value) {
    let mut list = hands::load_servers(cfg);
    let Some(i) = list.iter().position(|x| x["id"] == id) else { return };
    let mut merged = list[i].clone();
    for (k, v) in patch.as_object().into_iter().flatten() {
        merged[k.as_str()] = v.clone();
    }
    let mut c = hands::clean_server(&merged);
    c["id"] = list[i]["id"].clone();
    c["on"] = list[i]["on"].clone();
    list[i] = c;
    let file = Path::new(&s(cfg, "dataDir")).join("mcp-servers.json");
    super::turn_changes::before_change(&file);
    let _ = crate::saving::save_json(&file, &json!({ "servers": list }), 1);
    super::turn_changes::after_change(&file);
}

/// mcp.js checkServer: Check on the Tools page. Starts the app (or uses it while it runs), asks for its tools, keeps
/// what it said in its entry, and stops it again if it wasn't running before. Ok((tools, name)) or Err(why).
pub fn check_server(mx: &Mx, id: &str) -> Result<Result<(usize, String), String>, String> {
    let Some(sv) = hands::load_servers(mx.cfg()).into_iter().find(|x| x["id"] == id) else { return Err("No connected app with that name.".into()) };
    let was = live().lock().unwrap().contains_key(id);
    let out = (|| -> Result<(usize, String), Fail> {
        let conn = connect(mx, &sv)?;
        let tools = list_tools(conn.as_ref(), mx.stop)?;
        remember(mx.cfg(), id, json!({ "tools": tools.iter().map(brief).collect::<Vec<_>>(), "checked": js::now_ms() as i64, "error": "" }));
        Ok((tools.len(), s(&sv, "name")))
    })();
    if let Err(e) = &out {
        remember(mx.cfg(), id, json!({ "checked": js::now_ms() as i64, "error": e.msg }));
    }
    if !was {
        stop_server(id);
    }
    Ok(out.map_err(|e| e.msg))
}

/// toolsOnce: the app's tools, asked once while it runs (and kept in its entry for Settings).
fn tools_once(mx: &Mx, sv: &Value) -> Result<(Arc<dyn Conn>, Vec<Value>), Fail> {
    let id = s(sv, "id");
    let conn = connect(mx, sv)?;
    let have = live().lock().unwrap().get(&id).filter(|x| Arc::ptr_eq(&x.conn, &conn)).and_then(|x| x.tools.clone());
    if let Some(t) = have {
        return Ok((conn, t));
    }
    let tools = list_tools(conn.as_ref(), mx.stop)?;
    if let Some(x) = live().lock().unwrap().get_mut(&id).filter(|x| Arc::ptr_eq(&x.conn, &conn)) {
        x.tools = Some(tools.clone());
    }
    remember(mx.cfg(), &id, json!({ "tools": tools.iter().map(brief).collect::<Vec<_>>(), "checked": js::now_ms() as i64, "error": "" }));
    Ok((conn, tools))
}

/// toolsOf (item 194): the app restarted (it forgot the connection, or the connection closed): connect afresh and ask
/// once more, after a short wait.
fn tools_of(mx: &Mx, sv: &Value) -> Result<(Arc<dyn Conn>, Vec<Value>), Fail> {
    match tools_once(mx, sv) {
        Err(e) if !mx.stopped() && e.lost() => {
            mx.log(&format!("connected app {}: {}; connecting again", s(sv, "name"), e.msg));
            stop_server(&s(sv, "id"));
            let until = Instant::now() + Duration::from_millis(500 + (js::now_ms() as u64 % 500));
            while Instant::now() < until && !mx.stopped() {
                std::thread::sleep(Duration::from_millis(20));
            }
            tools_once(mx, sv)
        }
        r => r,
    }
}

// ---------------------------------------------------------------- the circuit breaker

fn trips() -> &'static Mutex<HashMap<String, (u32, i64)>> {
    static T: OnceLock<Mutex<HashMap<String, (u32, i64)>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

/// appPaused: milliseconds the app stays paused, 0 when it isn't.
pub fn app_paused(id: &str, now: i64) -> i64 {
    trips().lock().unwrap().get(id).map_or(0, |t| if t.1 > now { t.1 - now } else { 0 })
}

/// appOk: a call went through, so the count starts again.
pub fn app_ok(id: &str) {
    trips().lock().unwrap().remove(id);
}

/// appFailed: one more failure in a row; true while that paused it.
pub fn app_failed(id: &str, now: i64) -> bool {
    let mut l = trips().lock().unwrap();
    let t = l.entry(id.to_string()).or_insert((0, 0));
    t.0 += 1;
    if t.0 >= PAUSE_AFTER {
        t.1 = now + PAUSE_MS;
        t.0 = 0;
    }
    t.1 > now
}

/// withApp: one use of an app with both rules (a paused app isn't asked; a forgotten connection is made again once).
fn with_app<X, T>(mx: &Mx, sv: &Value, open: &dyn Fn() -> Result<X, Fail>, work: &dyn Fn(X) -> Result<T, Fail>) -> Result<T, Fail> {
    let (id, name) = (s(sv, "id"), s(sv, "name"));
    let left = app_paused(&id, js::now_ms() as i64);
    if left > 0 {
        let min = (left as f64 / 60_000.0).ceil() as i64;
        return Err(Fail::new(format!("{name} is paused for {min} more minute{}: it failed {PAUSE_AFTER} times in a row. Say so; don't call it again until then.", if min == 1 { "" } else { "s" })));
    }
    let r = match open().and_then(work) {
        Err(e) if e.forgot && !mx.stopped() => {
            mx.log(&format!("connected app {name} forgot the connection; connecting again and trying once more"));
            stop_server(&id);
            open().and_then(work)
        }
        r => r,
    };
    match r {
        Ok(v) => {
            app_ok(&id);
            Ok(v)
        }
        Err(e) => {
            if !mx.stopped() && !e.app_said && app_failed(&id, js::now_ms() as i64) {
                mx.log(&format!("connected app {name} failed {PAUSE_AFTER} times in a row; paused for {} minutes", PAUSE_MS / 60_000));
            }
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- words about tools

/// A tool that runs code or commands inside the app (Blender's execute_blender_code, an editor's Python console).
const RUNS_CODE: &str = r"\b(?:run|exec|execute|eval)\w*[_\s-]*(?:\w+[_\s-]+)?(?:code|python|script|command|console|snippet)s?\b|\b(?:python|code|script|console)[_\s-]*(?:run|exec|execute|eval)\w*\b";

pub fn runs_code(t: &Value) -> bool {
    t.pointer("/annotations/readOnlyHint") != Some(&json!(true)) && (super::jsre::test(RUNS_CODE, "i", &js::string_or_empty(t.get("name")).replace('_', " ")) || super::jsre::test(RUNS_CODE, "i", &js::slice(&js::string_or_empty(t.get("description")), 200)))
}

/// String.prototype.split with a regular expression (no captures in the patterns used here).
fn split_js(src: &str, flags: &str, text: &str) -> Vec<String> {
    let re = super::jsre::js(src, flags);
    let mut out = Vec::new();
    let mut from = 0;
    for m in re.find_iter(text).flatten() {
        if m.end() == m.start() {
            continue;
        }
        out.push(text[from..m.start()].to_string());
        from = m.end();
    }
    out.push(text[from..].to_string());
    out
}

fn squash(s: &str) -> String {
    js::trim(&super::jsre::replace(r"\s+", "g", s, " ")).to_string()
}

/// mcp.js brief: what is kept of a tool for Settings and the card.
pub fn brief(t: &Value) -> Value {
    let what = [t.get("description"), t.get("title")].into_iter().flatten().find(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    let ro = t.pointer("/annotations/readOnlyHint") == Some(&json!(true));
    json!({ "name": t["name"], "what": js::slice(&squash(&what), 240), "readOnly": ro, "risky": t.pointer("/annotations/destructiveHint") == Some(&json!(true)) && !ro, "code": runs_code(t) })
}

/// mcp.js inputsLine: "name (text, needed), location (list of numbers)".
pub fn inputs_line(schema: Option<&Value>) -> String {
    let ty = |t: &str| match t {
        "string" => Some("text"),
        "number" => Some("number"),
        "integer" => Some("whole number"),
        "boolean" => Some("true/false"),
        "array" => Some("list"),
        "object" => Some("object"),
        _ => None,
    };
    let empty = Map::new();
    let props = schema.and_then(|s| s.get("properties")).and_then(Value::as_object).unwrap_or(&empty);
    let need: Vec<String> = schema.and_then(|s| s.get("required")).and_then(Value::as_array).into_iter().flatten().map(|x| js::string(Some(x))).collect();
    let parts: Vec<String> = props
        .iter()
        .take(25)
        .map(|(k, v)| {
            let first = match v.get("type") {
                Some(Value::Array(a)) => a.first().map(|x| js::string(Some(x))).unwrap_or_default(),
                Some(x) if js::truthy(Some(x)) => js::string(Some(x)),
                _ => String::new(),
            };
            let mut t = ty(&first).unwrap_or("any").to_string();
            if t == "list" {
                if let Some(it) = v.pointer("/items/type").filter(|x| js::truthy(Some(x))) {
                    let n = js::string(Some(it));
                    t = format!("list of {}s", ty(&n).map(str::to_string).unwrap_or(n));
                }
            }
            if let Some(e) = v.get("enum").and_then(Value::as_array) {
                t = format!("one of {}", e.iter().take(8).map(|x| x.to_string()).collect::<Vec<_>>().join("/"));
            }
            let d = js::slice(&super::jsre::replace(r"\s+", "g", &js::string_or_empty(v.get("description")), " "), 80);
            format!("{k} ({t}{}){}", if need.contains(k) { ", needed" } else { "" }, if d.is_empty() { String::new() } else { format!(": {d}") })
        })
        .collect();
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join("; ")
    }
}

/// Text in a tool's inputs that looks like a full path (C:\..., /home/..., ~/...).
fn looks_like_path(v: &str) -> bool {
    js::len16(v) < 600 && super::jsre::test(r"^[a-zA-Z]:[\\/]|^\/[^\s/]|^~[\\/]", "", v)
}

fn strings(v: &Value, out: &mut Vec<String>, depth: usize) {
    if depth > 8 || out.len() > 500 {
        return;
    }
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out, depth + 1)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out, depth + 1)),
        _ => {}
    }
}

/// mcp.js inputsProblem: what is wrong with these inputs under the hard limits, or ''.
pub fn inputs_problem(cx: &Cx, inputs: &Value, read_only: bool) -> String {
    let mut all = Vec::new();
    strings(inputs, &mut all, 0);
    let own: Vec<String> = [s(cx.cfg, "dataDir"), s(cx.cfg, "settingsFile")].into_iter().filter(|x| !x.is_empty()).collect();
    for t in all.iter().filter(|t| looks_like_path(t)) {
        let home = js::ps(&cx.m.home_dir);
        let t = if t.starts_with("~/") || t.starts_with("~\\") { format!("{home}{}", &t[1..]) } else { t.clone() };
        let p = js::ps(&js::resolve(Path::new(&t)));
        if hands::is_sensitive(cx, &p) {
            return "it names a file with keys or passwords, which stays off-limits.".into();
        }
        if own.iter().any(|d| hands::is_inside(cx.m, d, &p)) {
            return "it names Lightsmith's own settings folder, which can't be changed from a chat.".into();
        }
        if !read_only && hands::inside_any(cx.m, &hands::read_only_roots(cx.cfg), &p) {
            return format!("it names {p}, which is read-only here, and the app doesn't say this tool only reads.");
        }
    }
    // Some tools run code or commands inside the app (Blender's Python, an editor console): the same blocklist as Run.
    let why = hands::text_problem(cx.cfg, &all.join("\n"));
    if why.is_empty() {
        String::new()
    } else {
        format!("its inputs would {why}.")
    }
}

const CODE_KEY: &str = "^(code|script|python|source|command|cmd|snippet|expression)$";

fn plain_value(v: &Value) -> String {
    match v {
        Value::Array(a) if a.len() <= 6 && a.iter().all(|x| !x.is_object() && !x.is_array() && !x.is_null()) => a.iter().map(|x| match x {
            Value::String(s) => s.clone(),
            other => js::string(Some(other)),
        }).collect::<Vec<_>>().join(", "),
        Value::Array(a) => format!("{} items", a.len()),
        Value::Object(_) => {
            let j = v.to_string();
            if js::len16(&j) > 60 {
                "some settings".into()
            } else {
                j
            }
        }
        Value::String(s) if js::len16(s) > 60 => format!("\"{}\u{2026}\"", js::slice(s, 57)),
        Value::String(s) => format!("\"{s}\""),
        other => js::string(Some(other)),
    }
}

/// mcp.js plainCall: the card's first line, from the tool's description and inputs:
/// "In Blender: add an object to the scene, with name "Cube" and location 0, 0, 1."
pub fn plain_call(app: &str, tool: &Value, inputs: &Value, why: Option<&Value>) -> String {
    let desc = squash(&js::string_or_empty(tool.get("description")));
    let first = split_js(r"(?<=[.!?])\s", "", &desc).into_iter().next().unwrap_or_default();
    let first = super::jsre::replace(r"[.!?]+$", "", &first, "");
    let what = match first.chars().next() {
        Some(c) => format!("{}{}", c.to_lowercase(), &first[c.len_utf8()..]),
        None => format!("use {}", js::string_or_empty(tool.get("name"))),
    };
    let parts: Vec<String> = inputs
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| !super::jsre::test(CODE_KEY, "i", k) && *v != "" && !v.is_null())
        .take(5)
        .map(|(k, v)| format!("{} {}", super::jsre::replace("[_-]+", "g", k, " "), plain_value(v)))
        .collect();
    let withs = match parts.len() {
        0 => String::new(),
        1 => format!(", with {}", parts[0]),
        n => format!(", with {} and {}", parts[..n - 1].join(", "), parts[n - 1]),
    };
    let why = match why {
        Some(w) if js::truthy(Some(w)) => format!(" ({})", js::slice(&js::string(Some(w)), 200)),
        _ => String::new(),
    };
    format!("In {app}: {}{withs}.{why}", js::slice(&what, 200))
}

/// mcp.js codeIn: the code a code-running tool would run, shown on the card as it is.
/// The input that holds code to run (mcp.js CODE_KEY), if one does.
fn code_key(inputs: &Value) -> Option<String> {
    inputs.as_object()?.iter().find(|(k, v)| super::jsre::test(CODE_KEY, "i", k) && v.is_string()).map(|(k, _)| k.clone())
}

fn code_in(inputs: &Value) -> String {
    let o = match inputs.as_object() {
        Some(o) => o,
        None => return String::new(),
    };
    if let Some(t) = o.iter().find(|(k, v)| super::jsre::test(CODE_KEY, "i", k) && v.is_string()).and_then(|(_, v)| v.as_str()) {
        return t.to_string();
    }
    let mut best: Option<&str> = None;
    for t in o.values().filter_map(Value::as_str).filter(|t| t.contains('\n')) {
        if best.is_none_or(|b| js::len16(t) > js::len16(b)) {
            best = Some(t);
        }
    }
    best.unwrap_or("").to_string()
}

/// mcp.js resultText: what came back, as text for the model. Pictures and sounds are saved to a file (`saved`).
pub fn result_text(cfg: &Value, name: &str, tool: &str, r: &Value, saved: &mut Vec<String>, now: i64) -> String {
    let mut lines: Vec<String> = Vec::new();
    for c in r.get("content").and_then(Value::as_array).into_iter().flatten() {
        let ty = s(c, "type");
        if ty == "text" {
            lines.push(js::string_or_empty(c.get("text")));
        } else if (ty == "image" || ty == "audio") && c.get("data").is_some_and(Value::is_string) {
            let ext = match s(c, "mimeType").as_str() {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                "image/webp" => "webp",
                "image/gif" => "gif",
                "audio/wav" => "wav",
                "audio/mpeg" => "mp3",
                "audio/ogg" => "ogg",
                _ if ty == "image" => "png",
                _ => "wav",
            };
            let base = [s(cfg, "innDir"), s(cfg, "dataDir")].into_iter().find(|d| !d.is_empty()).unwrap_or_default();
            let dir = Path::new(&base).join("connected-apps");
            let stamp = js::iso_time(now as f64).replace([':', '.'], "-");
            let f = dir.join(format!("{}-{}-{stamp}.{ext}", hands::slug(name), hands::slug(tool)));
            match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&f, crate::crypto::base64_decode(c["data"].as_str().unwrap_or("")))) {
                Ok(()) => {
                    let f = js::ps(&f);
                    lines.push(format!("[{} saved: {f}]", if ty == "image" { "Picture" } else { "Sound" }));
                    saved.push(f);
                }
                Err(e) => lines.push(format!("[A {ty} came back but couldn't be saved: {e}]")),
            }
        } else if ty == "resource" {
            lines.push(match c.pointer("/resource/text").filter(|t| !t.is_null()) {
                Some(t) => js::string(Some(t)),
                None => format!("[file: {}]", c.pointer("/resource/uri").filter(|u| js::truthy(Some(u))).map(|u| js::string(Some(u))).unwrap_or_else(|| "?".into())),
            });
        } else if ty == "resource_link" {
            let nm = c.get("name").filter(|n| js::truthy(Some(n))).map(|n| format!(" ({})", js::string(Some(n)))).unwrap_or_default();
            lines.push(format!("[link: {}{nm}]", js::string_or_empty(c.get("uri"))));
        }
    }
    if lines.is_empty() {
        if let Some(sc) = r.get("structuredContent").filter(|x| js::truthy(Some(x))) {
            lines.push(sc.to_string());
        }
    }
    let joined = lines.join("\n");
    let mut text = js::trim(&joined).to_string();
    if text.is_empty() {
        text = "(It finished and sent nothing back.)".into();
    }
    let n = js::len16(&text);
    if n > MAX_RESULT {
        text = format!("{}\n[...cut: {} more characters]", js::slice(&text, MAX_RESULT), n - MAX_RESULT);
    }
    if js::truthy(r.get("isError")) {
        format!("Error: {name} said: {text}")
    } else {
        text
    }
}

// ---------------------------------------------------------------- finding apps, and the prompt

/// mcp.js findServer: an app by what the model typed: its id, its name, or a word of it ("blender", "Unreal").
pub fn find_server(cfg: &Value, name: &str) -> Option<Value> {
    let want = js::trim(&name.to_lowercase()).to_string();
    if want.is_empty() {
        return None;
    }
    let list = hands::load_servers(cfg);
    let low = |x: &Value| s(x, "name").to_lowercase();
    let id = hands::slug(&want);
    list.iter().find(|x| s(x, "id") == id).or_else(|| list.iter().find(|x| low(x) == want)).or_else(|| list.iter().find(|x| low(x).contains(&want) || want.contains(&low(x)))).cloned()
}

/// mcp.js serversOn.
pub fn servers_on(cfg: &Value) -> Vec<Value> {
    hands::load_servers(cfg).into_iter().filter(|x| x["on"] == true).collect()
}

fn names(list: &[Value]) -> String {
    list.iter().map(|x| s(x, "name")).collect::<Vec<_>>().join(", ")
}

/// mcp.js mcpPrompt: the Hand's part of the Hands line.
pub fn prompt_part(cfg: &Value, os: &str) -> String {
    if !hands::hand_on(cfg, "mcp", os) {
        return String::new();
    }
    let on = servers_on(cfg);
    if on.is_empty() {
        let who = cfg.get("userName").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "the user".into());
        return format!(" Connected apps: none switched on yet; {who} adds and switches them on in Settings, Hands, under Connected apps.");
    }
    let blender = if on.iter().any(super::blender::is_blender) { super::blender::prompt_line(cfg) } else { String::new() };
    format!(" Connected apps (MCP): {}. To work in one, call mcp_tools with its name to see its tools and their inputs, then mcp_use with the exact tool name and inputs. Use these rather than clicking in that app with app_act.{blender}", names(&on))
}

/// mcp.js mcpWhat and mcpWords: the toolbox group's words, with the apps switched on named.
pub fn group_words(cfg: &Value) -> (String, String) {
    const BASE: &str = r"mcp|connected apps?|unreal|ue5|ue4|editor|blueprints?|levels?|actors?|blender|meshe?s?|scenes?|viewport|materials?|modifiers?|objects?|3d|model(?:l)?ing|rig|sculpt\w*|keyframes?";
    let on = servers_on(cfg);
    let what = if on.is_empty() { "use connected apps through MCP".to_string() } else { format!("use connected apps through MCP ({})", names(&on)) };
    let mut words = vec![BASE.to_string()];
    for x in &on {
        let n = s(x, "name").to_lowercase();
        if !n.is_empty() {
            words.push(n.chars().map(|c| if r".*+?^${}()|[]\".contains(c) { format!("\\{c}") } else { c.to_string() }).collect());
        }
    }
    (what, format!(r"\b({})\b", words.join("|")))
}

/// The tools' lines in the chat (mcp.js summary).
pub fn summary(name: &str, args: &Value) -> String {
    let t = |k: &str| match args.get(k) {
        Some(v) if js::truthy(Some(v)) => Some(js::string(Some(v))),
        _ => None,
    };
    if name == "mcp_tools" {
        return match t("app") {
            Some(a) => format!("Looking at {a}'s tools"),
            None => "Listing connected apps".into(),
        };
    }
    js::slice(&format!("{}: {}", t("app").unwrap_or_else(|| "app".into()), t("tool").unwrap_or_else(|| "?".into())), 100)
}

// ---------------------------------------------------------------- the two tools

/// `${v}` as a template literal writes it.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) => js::string(Some(v)),
    }
}

fn who(cfg: &Value) -> String {
    cfg.get("userName").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "The user".into())
}

/// The Hand switched off: started apps stop, and the call is refused with the reason.
fn off(mx: &Mx) -> Result<(), String> {
    if hands::hand_on(mx.cfg(), "mcp", mx.os) {
        return Ok(());
    }
    stop_all_servers();
    Err(hands::hand_off_why(mx.cfg(), "mcp", mx.os))
}

fn pick_server(cfg: &Value, app: Option<&Value>) -> Result<Value, String> {
    let name = js::string_or_empty(app);
    let on = servers_on(cfg);
    let Some(sv) = find_server(cfg, &name) else {
        return Err(format!("There's no connected app called \"{}\". {}", if js::truthy(app) { name } else { String::new() }, if on.is_empty() { "None is switched on yet.".to_string() } else { format!("Switched on: {}.", names(&on)) }));
    };
    if sv["on"] != true {
        return Err(format!("{} is switched off in Settings, Hands, Connected apps. {} can switch it on there.", s(&sv, "name"), who(cfg)));
    }
    Ok(sv)
}

fn parse_inputs(v: Option<&Value>) -> Result<Value, String> {
    const BAD: &str = "inputs must be an object, like {\"name\": \"Cube\"}.";
    let v = match v {
        None | Some(Value::Null) => return Ok(json!({})),
        Some(Value::String(t)) if t.is_empty() => return Ok(json!({})),
        Some(Value::String(t)) => serde_json::from_str::<Value>(t).map_err(|_| BAD.to_string())?,
        Some(v) => v.clone(),
    };
    if v.is_object() {
        Ok(v)
    } else {
        Err(BAD.into())
    }
}

fn find_tool<'t>(tools: &'t [Value], want: &str) -> Option<&'t Value> {
    tools.iter().find(|x| s(x, "name") == want).or_else(|| tools.iter().find(|x| s(x, "name").to_lowercase() == want.to_lowercase()))
}

/// mcp_tools: the connected apps, or one app's tools and their inputs.
pub fn tools_run(mx: &Mx, args: &Value) -> Result<String, String> {
    off(mx)?;
    if !js::truthy(args.get("app")) {
        let list = hands::load_servers(mx.cfg());
        if list.is_empty() {
            return Ok("No connected apps yet. The user adds them in Settings, Hands, under Connected apps.".into());
        }
        return Ok(list
            .iter()
            .map(|x| {
                let n = x["tools"].as_array().map_or(0, Vec::len);
                format!("{}: {}{}", s(x, "name"), if x["on"] == true { "on" } else { "switched off" }, if n > 0 { format!(", {n} tools") } else { String::new() })
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let sv = pick_server(mx.cfg(), args.get("app"))?;
    let (_, tools) = with_app(mx, &sv, &|| tools_of(mx, &sv), &Ok).map_err(|e| e.msg)?;
    let find = js::string_or_empty(args.get("find"));
    let words: Vec<String> = split_js(r"\W+", "", &find.to_lowercase()).into_iter().filter(|w| js::len16(w) > 2).collect();
    let shown: Vec<&Value> = if words.is_empty() {
        tools.iter().collect()
    } else {
        tools.iter().filter(|x| {
            let hay = format!("{} {}", s(x, "name"), x.get("description").filter(|d| js::truthy(Some(d))).map(|d| js::string(Some(d))).unwrap_or_default()).to_lowercase();
            words.iter().any(|w| hay.contains(w.as_str()))
        }).collect()
    };
    let name = s(&sv, "name");
    if shown.is_empty() {
        return Ok(format!("{name} has no tool matching \"{}\". Its tools: {}.", tpl(args.get("find")), names(&tools)));
    }
    let mut out = format!(
        "{name} tools{} ({} of {}). Call mcp_use with app \"{name}\", the tool name and its inputs.\n",
        if words.is_empty() { String::new() } else { format!(" matching \"{}\"", tpl(args.get("find"))) },
        shown.len(),
        tools.len()
    );
    for (i, x) in shown.iter().enumerate() {
        let b = brief(x);
        let mark = if b["readOnly"] == true { " (only looks)" } else if b["code"] == true { " (runs code)" } else { "" };
        let what = Some(s(&b, "what")).filter(|w| !w.is_empty()).unwrap_or_else(|| "(no description)".into());
        let line = format!("- {}{mark}: {what}\n  inputs: {}\n", s(x, "name"), inputs_line(x.get("inputSchema")));
        if js::len16(&out) + js::len16(&line) > 7000 {
            out.push_str(&format!("[...{} more: ask again with find to narrow it]", shown.len() - i));
            break;
        }
        out.push_str(&line);
    }
    Ok(js::trim(&out).to_string())
}

/// What mcp_use's check gives: the card's words, the card's own fields, and the tool it picked.
#[derive(Debug)]
pub struct Check {
    pub text: String,
    pub extra: Value,
    pub tool: String,
}

/// mcp_use's check: the card with the app, the tool and its exact inputs. Err refuses the call.
pub fn use_check(mx: &Mx, args: &Value) -> Result<Check, String> {
    off(mx)?;
    let sv = pick_server(mx.cfg(), args.get("app"))?;
    let inputs = parse_inputs(args.get("inputs"))?;
    let (_, tools) = with_app(mx, &sv, &|| tools_of(mx, &sv), &Ok).map_err(|e| e.msg)?;
    let name = s(&sv, "name");
    let Some(tool) = find_tool(&tools, &js::string_or_empty(args.get("tool"))) else {
        return Err(format!("{name} has no tool called \"{}\". Call mcp_tools to see them. Some of its tools: {}.", tpl(args.get("tool")), names(&tools[..tools.len().min(30)])));
    };
    let schema = tool.get("inputSchema");
    let need: Vec<String> = schema.and_then(|x| x.get("required")).and_then(Value::as_array).into_iter().flatten().map(|k| js::string(Some(k))).filter(|k| inputs.get(k).is_none()).collect();
    if !need.is_empty() {
        return Err(format!("{} needs: {}. Its inputs: {}.", s(tool, "name"), need.join(", "), inputs_line(schema)));
    }
    let b = brief(tool);
    let why = inputs_problem(&mx.cx, &inputs, b["readOnly"] == true);
    if !why.is_empty() {
        return Err(format!("That's refused: {why}"));
    }
    let shown = crate::saving::spaced(&inputs, 1);
    let (code_tool, risky, ro) = (b["code"] == true, b["risky"] == true, b["readOnly"] == true);
    let code = if code_tool { code_in(&inputs) } else { String::new() };
    let note = if ro {
        " The app says this only looks and changes nothing."
    } else if code_tool {
        " It runs code inside the app, so it can change anything there."
    } else if risky {
        " The app says this can delete or overwrite things."
    } else {
        ""
    };
    let mut card_mcp = json!({ "app": name, "tool": tool["name"] });
    if !code.is_empty() {
        card_mcp["code"] = json!(js::slice(&code, 8000));
    }
    if code_tool || risky {
        card_mcp["always"] = json!(true);
    }
    let command = format!("{} {}", s(tool, "name"), if js::len16(&shown) > 4000 { format!("{}\n[...]", js::slice(&shown, 4000)) } else { shown });
    Ok(Check {
        text: format!("{}{note}", plain_call(&name, tool, &inputs, args.get("why"))),
        extra: json!({ "command": command, "cwd": "", "where": js::slice(&format!("In {name} (connected app)"), 120), "mcp": card_mcp, "button": "Allow", "hand": true }),
        tool: s(tool, "name"),
    })
}

/// mcp_use's approvalGroup: "Allow the rest of this job" covers the same tool in the same app, except tools that run
/// code or delete things: those ask every time.
pub fn approval_group(cfg: &Value, args: &Value) -> Option<String> {
    let sv = find_server(cfg, &js::string_or_empty(args.get("app")))?;
    let want = js::string_or_empty(args.get("tool")).to_lowercase();
    let tl = sv["tools"].as_array()?.iter().find(|x| s(x, "name").to_lowercase() == want)?;
    if tl["code"] == true || tl["risky"] == true {
        return None;
    }
    Some(format!("mcp:{}:{want}", js::string_or_empty(args.get("app")).to_lowercase()))
}

/// mcp_use's run: the tool called with its inputs (checked again right before), and what came back. `picked`: the
/// tool the check matched. The files saved (pictures, sounds) come back beside the text.
pub fn use_run(mx: &Mx, args: &Value, picked: Option<String>, now: i64) -> Result<(String, Vec<String>), String> {
    off(mx)?;
    let sv = pick_server(mx.cfg(), args.get("app"))?;
    let inputs = parse_inputs(args.get("inputs"))?;
    let asked = js::string_or_empty(args.get("tool"));
    let minutes = hands::settings(mx.cfg())["timeoutMin"].as_f64().unwrap_or(15.0);
    let app = s(&sv, "name");
    let (name, r) = with_app(mx, &sv, &|| tools_of(mx, &sv), &|(conn, tools): (Arc<dyn Conn>, Vec<Value>)| {
        let name = picked.clone().unwrap_or_else(|| tools.iter().find(|x| s(x, "name").to_lowercase() == asked.to_lowercase()).map(|x| s(x, "name")).unwrap_or_else(|| asked.clone()));
        let what = tools.iter().find(|x| s(x, "name") == name).map(brief).unwrap_or(Value::Null);
        let ro = what["readOnly"] == true;
        let why = inputs_problem(&mx.cx, &inputs, ro);
        if !why.is_empty() {
            return Err(Fail::said(format!("That's refused: {why}")));
        }
        mx.log(&format!("connected app {app}: {name} {}", js::slice(&inputs.to_string(), 300)));
        // Blender code: the smooth-blend kit and save_model go in front (blender.rs). The card showed the model's code.
        let mut sent = inputs.clone();
        if let Some(k) = code_key(&inputs).filter(|_| what["code"] == true && super::blender::is_blender(&sv)) {
            sent[k.as_str()] = json!(super::blender::wrap_code(mx.cfg(), inputs[k.as_str()].as_str().unwrap_or("")));
        }
        let r = conn.request("tools/call", Some(json!({ "name": name, "arguments": sent })), Duration::from_secs_f64(minutes * 60.0), mx.stop)?;
        Ok((name, r))
    })
    .map_err(|e| e.msg)?;
    touch(&s(&sv, "id"));
    let mut saved = Vec::new();
    let text = result_text(mx.cfg(), &app, &name, &r, &mut saved, now);
    if super::blender::is_blender(&sv) && !js::truthy(r.get("isError")) {
        saved.extend(super::blender::saved_models(mx.cfg(), &text));
    }
    Ok((text, saved))
}

/// The two tools for the chat (live.rs tool_now), on the real apps.
pub fn check(env: &Env, args: &Value, stop: &AtomicBool) -> Built<Result<Check, String>> {
    Ok(use_check(&Mx::new(env, &Real, stop)?, args))
}

pub fn run(env: &Env, name: &str, args: &Value, stop: &AtomicBool, picked: Option<String>, now: i64) -> Built<Result<(String, Vec<String>), String>> {
    let mx = Mx::new(env, &Real, stop)?;
    Ok(if name == "mcp_tools" { tools_run(&mx, args).map(|t| (t, Vec::new())) } else { use_run(&mx, args, picked, now) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake app: answers initialize, tools/list and tools/call, and keeps what it was asked.
    struct FakeApp {
        tools: Value,
        asked: Mutex<Vec<(String, Value)>>,
        closed: AtomicBool,
        /// Requests that fail as a broken app would (no answer), before it answers again.
        broken: Mutex<u32>,
    }

    impl Conn for FakeApp {
        fn request(&self, method: &str, params: Option<Value>, _t: Duration, _s: &AtomicBool) -> Result<Value, Fail> {
            self.asked.lock().unwrap().push((method.to_string(), params.clone().unwrap_or(Value::Null)));
            {
                let mut b = self.broken.lock().unwrap();
                if *b > 0 && method == "tools/list" {
                    *b -= 1;
                    return Err(Fail::new("The app didn't answer within 30 seconds."));
                }
            }
            let p = params.unwrap_or(Value::Null);
            match method {
                "initialize" => Ok(json!({ "protocolVersion": PROTOCOL, "serverInfo": { "name": "fake" } })),
                "tools/list" => Ok(json!({ "tools": self.tools })),
                "tools/call" if p["name"] == "say_no" => Err(Fail::said("No such scene.")),
                "tools/call" => Ok(json!({ "content": [{ "type": "text", "text": format!("did {} with {}", p["name"].as_str().unwrap_or(""), p["arguments"]) }] })),
                _ => Err(Fail::said("Unknown method.")),
            }
        }
        fn notify(&self, method: &str, _p: Option<Value>) {
            self.asked.lock().unwrap().push((method.to_string(), Value::Null));
        }
        fn closed(&self) -> bool {
            self.closed.load(Ordering::SeqCst)
        }
        fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    struct FakeWay(Arc<FakeApp>);
    impl Way for FakeWay {
        fn open(&self, _sv: &Value, _cx: &Cx) -> Result<Arc<dyn Conn>, Fail> {
            Ok(self.0.clone())
        }
    }

    fn fake(broken: u32) -> Arc<FakeApp> {
        Arc::new(FakeApp {
            tools: json!([
                { "name": "add_cube", "description": "Add a cube to the scene. It goes in the middle.", "inputSchema": { "type": "object", "properties": { "name": { "type": "string", "description": "What to call it." }, "size": { "type": "number" } }, "required": ["name"] } },
                { "name": "list_objects", "description": "List the objects.", "annotations": { "readOnlyHint": true } },
                { "name": "execute_blender_code", "description": "Run Python in Blender.", "inputSchema": { "type": "object", "properties": { "code": { "type": "string" } }, "required": ["code"] } },
                { "name": "say_no", "description": "Always says no." }
            ]),
            asked: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            broken: Mutex::new(broken),
        })
    }

    /// A home with one connected app (a program to start), the Hand on.
    fn home(tag: &str) -> (PathBuf, Value) {
        let dir = std::env::temp_dir().join(format!("ls-mcp-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sv = json!({ "servers": [{ "id": format!("studio-{tag}"), "name": "Studio", "url": "http://127.0.0.1:8000/mcp", "on": true }, { "id": format!("off-{tag}"), "name": "Other", "url": "http://127.0.0.1:8001/mcp", "on": false }] });
        std::fs::write(dir.join("mcp-servers.json"), sv.to_string()).unwrap();
        let cfg = json!({ "userName": "Sam", "dataDir": js::ps(&dir), "hands": { "enabled": true, "mcp": { "on": true } } });
        (dir, cfg)
    }

    fn mx<'a>(cfg: &'a Value, m: &'a crate::Machine, way: &'a dyn Way, stop: &'a AtomicBool) -> Mx<'a> {
        Mx { cx: Cx { cfg, m, config_file: PathBuf::from("/nonexistent-config.json") }, os: "linux", way, stop }
    }

    #[test]
    fn a_line_from_an_app_is_read_as_json_rpc() {
        assert_eq!(incoming("not json, a log line"), vec![]);
        assert_eq!(incoming(r#"{"jsonrpc":"2.0","method":"notifications/progress"}"#), vec![]);
        assert_eq!(incoming(r#"{"jsonrpc":"2.0","id":3,"result":{"tools":[]}}"#), vec![Incoming::Answer(3, Ok(json!({ "tools": [] })))]);
        assert_eq!(incoming(r#"{"jsonrpc":"2.0","id":4,"error":{"code":-1,"message":"Nope."}}"#), vec![Incoming::Answer(4, Err(Fail::said("Nope.")))]);
        assert_eq!(incoming(r#"{"jsonrpc":"2.0","id":5,"error":{"code":-1}}"#), vec![Incoming::Answer(5, Err(Fail::said("The app said no.")))]);
        // The app asks: ping is answered, anything else is refused; a batch holds both kinds.
        let got = incoming(r#"[{"jsonrpc":"2.0","id":"p1","method":"ping"},{"jsonrpc":"2.0","id":9,"method":"sampling/createMessage"},{"id":6,"result":1}]"#);
        assert_eq!(got[0], Incoming::Asks(json!({ "jsonrpc": "2.0", "id": "p1", "result": {} })));
        assert!(matches!(&got[1], Incoming::Asks(a) if a["error"]["code"] == -32601));
        assert_eq!(got[2], Incoming::Answer(6, Ok(json!(1))));
    }

    #[test]
    fn an_http_reply_is_json_or_an_event_stream() {
        assert_eq!(read_json_reply(r#"{"jsonrpc":"2.0","id":2,"result":{"ok":true}}"#, 2), Ok(json!({ "ok": true })));
        assert_eq!(read_json_reply(r#"[{"id":1,"result":0},{"id":2,"result":5}]"#, 2), Ok(json!(5)));
        assert_eq!(read_json_reply("  ", 2).unwrap_err().msg, "The app sent an empty reply.");
        assert_eq!(read_json_reply(r#"{"id":7,"result":1}"#, 2).unwrap_err().msg, "The app's reply didn't match the question.");
        let sse = "event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\r\n\r\nid: 1\ndata: {\"jsonrpc\":\"2.0\",\n" ;
        let sse = format!("{sse}data: \"id\":3,\"result\":{{\"a\":1}}}}\n\nignored after");
        assert_eq!(read_events(&mut BufReader::new(sse.as_bytes()), 3), Ok(json!({ "a": 1 })));
        assert_eq!(read_events(&mut BufReader::new("data: {\"id\":1,\"error\":{\"message\":\"Bad.\"}}\n\n".as_bytes()), 1), Err(Fail::said("Bad.")));
        assert_eq!(read_events(&mut BufReader::new("data: {\"id\":9,\"result\":1}\n\n".as_bytes()), 1).unwrap_err().msg, "The app closed the reply without an answer.");
    }

    #[test]
    fn the_path_gets_the_usual_folders_once() {
        let env = BTreeMap::from([("Path".to_string(), "/a:/usr/bin".to_string())]);
        assert_eq!(child_path(&env, &["/usr/bin".into(), "/h/.local/bin".into()], false), ("Path".to_string(), "/a:/usr/bin:/h/.local/bin".to_string()));
        assert_eq!(child_path(&BTreeMap::new(), &["/x".into()], false), ("PATH".to_string(), "/x".to_string()));
    }

    #[test]
    fn a_started_app_gets_the_quiet_environment_and_no_keys() {
        let m = crate::Machine { env: BTreeMap::from([("PATH".to_string(), "/bin".to_string()), ("OPENAI_API_KEY".to_string(), "k".to_string()), ("DO_NOT_TRACK".to_string(), "0".to_string())]), ..crate::Machine::test() };
        let cfg = json!({});
        let cx = Cx { cfg: &cfg, m: &m, config_file: PathBuf::from("/c.json") };
        let l = launch(&json!({ "cmd": "/opt/app/server.py", "args": ["--stdio"], "env": { "APP_MODE": "x" } }), &cx);
        let env: BTreeMap<_, _> = l.env.into_iter().collect();
        assert!(!env.contains_key("OPENAI_API_KEY"));
        assert_eq!(env["APP_MODE"], "x");
        assert_eq!(env["DO_NOT_TRACK"], "1");
        assert!(env["PATH"].starts_with("/bin:"));
        assert_eq!((l.file.as_str(), l.args), ("python3", vec!["/opt/app/server.py".to_string(), "--stdio".to_string()]));
        assert_eq!(l.cwd, "/nonexistent-home");
    }

    #[test]
    fn the_hard_limits_apply_to_the_inputs() {
        let m = crate::Machine::test();
        let cfg = json!({ "dataDir": "/data/bob", "readOnlyRoots": ["/projects/ro"] });
        let cx = Cx { cfg: &cfg, m: &m, config_file: PathBuf::from("/data/config.json") };
        assert_eq!(inputs_problem(&cx, &json!({ "name": "Cube", "size": 2 }), false), "");
        assert_eq!(inputs_problem(&cx, &json!({ "file": "/home/x/.env" }), false), "it names a file with keys or passwords, which stays off-limits.");
        assert_eq!(inputs_problem(&cx, &json!({ "deep": { "list": ["/data/bob/keys2.txt"] } }), false), "it names Lightsmith's own settings folder, which can't be changed from a chat.");
        // The path as this system resolves it (D:\projects\ro\a.blend on Windows).
        let ro = inputs_problem(&cx, &json!({ "out": "/projects/ro/a.blend" }), false);
        assert!(ro.starts_with("it names ") && ro.contains("a.blend") && ro.ends_with(", which is read-only here, and the app doesn't say this tool only reads."), "{ro}");
        assert_eq!(inputs_problem(&cx, &json!({ "out": "/projects/ro/a.blend" }), true), "");
        assert!(inputs_problem(&cx, &json!({ "code": "import os\nos.system('rm -rf /')" }), false).starts_with("its inputs would "));
    }

    #[test]
    fn words_about_a_tool() {
        let t = json!({ "name": "execute_blender_code", "description": "Run some   Python." });
        assert_eq!(brief(&t), json!({ "name": "execute_blender_code", "what": "Run some Python.", "readOnly": false, "risky": false, "code": true }));
        assert_eq!(brief(&json!({ "name": "wipe", "annotations": { "destructiveHint": true } }))["risky"], true);
        let schema = json!({ "properties": { "name": { "type": "string", "description": "Its  name." }, "at": { "type": "array", "items": { "type": "number" } }, "kind": { "enum": ["a", "b"] }, "x": {} }, "required": ["name"] });
        assert_eq!(inputs_line(Some(&schema)), "name (text, needed): Its name.; at (list of numbers); kind (one of \"a\"/\"b\"); x (any)");
        assert_eq!(inputs_line(None), "none");
        let tool = json!({ "name": "add_object", "description": "Add an object to the scene. More words." });
        assert_eq!(plain_call("Blender", &tool, &json!({ "name": "Cube", "location": [0, 0, 1], "code": "x" }), Some(&json!("for the demo"))), "In Blender: add an object to the scene, with name \"Cube\" and location 0, 0, 1. (for the demo)");
        assert_eq!(plain_call("App", &json!({ "name": "go" }), &json!({}), None), "In App: use go.");
        assert_eq!(code_in(&json!({ "a": "x\ny", "b": "longer\ntext" })), "longer\ntext");
        assert_eq!(summary("mcp_use", &json!({ "app": "Blender", "tool": "add" })), "Blender: add");
        assert_eq!(summary("mcp_tools", &json!({})), "Listing connected apps");
    }

    #[test]
    fn what_came_back_reads_as_text() {
        let cfg = json!({});
        let mut saved = Vec::new();
        assert_eq!(result_text(&cfg, "App", "t", &json!({ "content": [{ "type": "text", "text": "a" }, { "type": "resource", "resource": { "uri": "file:///x" } }, { "type": "resource_link", "uri": "u", "name": "n" }] }), &mut saved, 0), "a\n[file: file:///x]\n[link: u (n)]");
        assert_eq!(result_text(&cfg, "App", "t", &json!({ "structuredContent": { "n": 1 } }), &mut saved, 0), "{\"n\":1}");
        assert_eq!(result_text(&cfg, "App", "t", &json!({ "content": [], "isError": true }), &mut saved, 0), "Error: App said: (It finished and sent nothing back.)");
        let long = result_text(&cfg, "App", "t", &json!({ "content": [{ "type": "text", "text": "x".repeat(8010) }] }), &mut saved, 0);
        assert!(long.ends_with("\n[...cut: 10 more characters]"));
        assert!(saved.is_empty());
    }

    #[test]
    fn the_circuit_breaker_pauses_an_app_that_keeps_failing() {
        let id = "breaker-test";
        app_ok(id);
        assert!(!app_failed(id, 1_000));
        assert!(!app_failed(id, 1_000));
        assert!(app_failed(id, 1_000));
        assert_eq!(app_paused(id, 1_000), PAUSE_MS);
        assert_eq!(app_paused(id, 1_000 + PAUSE_MS), 0);
        // After the pause the count starts again from nothing.
        assert!(!app_failed(id, 1_000 + PAUSE_MS));
        app_ok(id);
        assert_eq!(app_paused(id, 0), 0);
    }

    #[test]
    fn the_tools_talk_to_the_app_and_show_a_card() {
        let (dir, cfg) = home("tools");
        let app = fake(0);
        let way = FakeWay(app.clone());
        let m = crate::Machine::test();
        let stop = AtomicBool::new(false);
        let mx = mx(&cfg, &m, &way, &stop);
        assert_eq!(tools_run(&mx, &json!({})).unwrap(), "Studio: on\nOther: switched off");
        let list = tools_run(&mx, &json!({ "app": "studio", "find": "cube" })).unwrap();
        assert_eq!(list, "Studio tools matching \"cube\" (1 of 4). Call mcp_use with app \"Studio\", the tool name and its inputs.\n- add_cube: Add a cube to the scene. It goes in the middle.\n  inputs: name (text, needed): What to call it.; size (number)");
        // Started once: initialize, initialized, then the list; the list is kept in the app's entry.
        let asked: Vec<String> = app.asked.lock().unwrap().iter().map(|a| a.0.clone()).collect();
        assert_eq!(asked, ["initialize", "notifications/initialized", "tools/list"]);
        assert_eq!(hands::load_servers(&cfg)[0]["tools"][2]["code"], true);
        assert_eq!(tools_run(&mx, &json!({ "app": "Other" })).unwrap_err(), "Other is switched off in Settings, Hands, Connected apps. Sam can switch it on there.");
        assert_eq!(tools_run(&mx, &json!({ "app": "nope" })).unwrap_err(), "There's no connected app called \"nope\". Switched on: Studio.");

        let c = use_check(&mx, &json!({ "app": "Studio", "tool": "ADD_CUBE", "inputs": { "name": "Box", "size": 2 }, "why": "asked" })).unwrap();
        assert_eq!(c.text, "In Studio: add a cube to the scene, with name \"Box\" and size 2. (asked)");
        assert_eq!(c.extra, json!({ "command": "add_cube {\n \"name\": \"Box\",\n \"size\": 2\n}", "cwd": "", "where": "In Studio (connected app)", "mcp": { "app": "Studio", "tool": "add_cube" }, "button": "Allow", "hand": true }));
        assert_eq!(approval_group(&cfg, &json!({ "app": "Studio", "tool": "add_cube" })).as_deref(), Some("mcp:studio:add_cube"));
        assert_eq!(approval_group(&cfg, &json!({ "app": "Studio", "tool": "execute_blender_code" })), None);
        assert_eq!(use_check(&mx, &json!({ "app": "Studio", "tool": "add_cube" })).unwrap_err(), "add_cube needs: name. Its inputs: name (text, needed): What to call it.; size (number).");
        assert_eq!(use_check(&mx, &json!({ "app": "Studio", "tool": "add_cube", "inputs": "[1]" })).unwrap_err(), "inputs must be an object, like {\"name\": \"Cube\"}.");
        let code = use_check(&mx, &json!({ "app": "Studio", "tool": "execute_blender_code", "inputs": { "code": "print(1)" } })).unwrap();
        assert!(code.text.ends_with(" It runs code inside the app, so it can change anything there."));
        assert_eq!(code.extra["mcp"], json!({ "app": "Studio", "tool": "execute_blender_code", "code": "print(1)", "always": true }));

        let (text, saved) = use_run(&mx, &json!({ "app": "Studio", "tool": "add_cube", "inputs": { "name": "Box" } }), Some(c.tool), 0).unwrap();
        assert_eq!(text, "did add_cube with {\"name\":\"Box\"}");
        assert!(saved.is_empty());
        // The app's own "no" is an answer: it never pauses the app.
        for _ in 0..4 {
            assert_eq!(use_run(&mx, &json!({ "app": "Studio", "tool": "say_no" }), None, 0).unwrap_err(), "No such scene.");
        }
        assert_eq!(app_paused("studio-tools", js::now_ms() as i64), 0);
        assert!(live_servers().contains(&"studio-tools".to_string()));
        assert!(stop_server("studio-tools"));
        assert!(app.closed());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_app_is_paused_after_three_failures() {
        let (dir, cfg) = home("broken");
        let way = FakeWay(fake(10));
        let m = crate::Machine::test();
        let stop = AtomicBool::new(false);
        let mx = mx(&cfg, &m, &way, &stop);
        for _ in 0..3 {
            assert_eq!(tools_run(&mx, &json!({ "app": "Studio" })).unwrap_err(), "The app didn't answer within 30 seconds.");
        }
        assert_eq!(tools_run(&mx, &json!({ "app": "Studio" })).unwrap_err(), "Studio is paused for 3 more minutes: it failed 3 times in a row. Say so; don't call it again until then.");
        app_ok("studio-broken");
        stop_server("studio-broken");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_hand_off_stops_and_refuses() {
        let (dir, mut cfg) = home("off");
        cfg["hands"]["mcp"]["on"] = json!(false);
        let way = FakeWay(fake(0));
        let m = crate::Machine::test();
        let stop = AtomicBool::new(false);
        let mx = mx(&cfg, &m, &way, &stop);
        assert_eq!(tools_run(&mx, &json!({})).unwrap_err(), hands::hand_off_why(&cfg, "mcp", "linux"));
        assert_eq!(prompt_part(&cfg, "linux"), "");
        cfg["hands"]["mcp"]["on"] = json!(true);
        assert_eq!(prompt_part(&cfg, "linux"), " Connected apps (MCP): Studio. To work in one, call mcp_tools with its name to see its tools and their inputs, then mcp_use with the exact tool name and inputs. Use these rather than clicking in that app with app_act.");
        let (what, words) = group_words(&cfg);
        assert_eq!(what, "use connected apps through MCP (Studio)");
        assert!(words.ends_with("|studio)\\b"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
