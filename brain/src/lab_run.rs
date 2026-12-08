// The Lab's job runner (lab.js start, stop, go, defaultSteps, save, tell; lab-test.js startServer and stopChild;
// lab-plan.js run): one Lab job at a time, its run in the run list, progress on the events stream, and the make job
// itself (count the experts, cut or fold, take out sight or hearing, measure, make the running files, the Lab test,
// the measurement records).
//
// Group "lab-jobs", cut-over: Node keeps its run list and its job in memory, so these switch when Node leaves. The run
// list here is read from runs.json the first time it is needed (a run left running then is marked failed, as Node marks
// it at start) and saved again, the newest 50, each time a job says something.
//
// Every program a job starts (llama-imatrix, llama-quantize, llama-server, Brain Engine) is stopped when the job ends,
// stopped or failed: a tool run is ended when Stop is pressed, and a server is stopped (asked first, then made to)
// when its job lets go of it, even on a panic.

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_on};
use crate::lab_cut::{self, Counts, Signal, STOPPED};
use crate::lab_gguf::{brain_facts, read_gguf};
use crate::lab_jobs::{body, not_local, write_json};
use crate::lab_quiz::{run_quiz, Asker, QuizOpts};
use crate::lab_view::{run_view, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

// ---------------------------------------------------------------- the run list and the job (lab.js)

/// The job running now: its run's id, its kind, and its Stop button.
#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub stop: Signal,
}

/// Peek inside's engine, held between questions (lab-peek-jobs.js peekSrv): the brain it has, its server and the
/// brain file's fingerprint once a tally needed it.
pub(crate) struct Peek {
    pub gguf: String,
    pub srv: Server,
    pub sha: String,
}

#[derive(Default)]
struct St {
    runs: Option<Vec<Value>>,
    job: Option<Job>,
    peek: Option<Peek>,
    /// Counts each question and each let-go, so an idle timer set before either knows it is out of date.
    peek_gen: u64,
    /// lab.js peekTraceOk: whether the last Peek inside question found the trace (None: no question yet).
    peek_trace_ok: Option<bool>,
    /// How long Peek inside's engine stays loaded after a question (None: lab-peek.js IDLE_MS, three minutes).
    peek_idle: Option<Duration>,
    /// The Forge scripts a free step ("step") and a protocol step ("protocol") started (lab_steps.rs): ended when let
    /// go of, so the Lab going ends them.
    kids: Vec<(&'static str, Arc<Mutex<crate::lab_steps::Kid>>)>,
    /// The job queue (lab_queue.rs), read from queue.json on first use.
    queue: Option<crate::lab_queue::Held>,
    /// Whether the queue's timer was started for this Lab.
    queue_timer: bool,
    /// The Diffusion page's question: what is writing, and the last one written (lab_diffusion.rs).
    diffusion: crate::lab_diffusion::Slot,
    /// Bring in a full-size brain: the download now, and the last one (lab_full.rs).
    full: crate::lab_full::Slot,
}

#[derive(Default)]
struct Inner {
    st: Mutex<St>,
    ears: Mutex<Vec<Sender<Value>>>,
    /// One queue look at a time (the timer's and the one after an add).
    queue_tick: Mutex<()>,
}

/// The Lab's memory: the run list and the job. Cheap to clone; every clone is the same Lab.
#[derive(Clone, Default)]
pub struct Lab {
    inner: Arc<Inner>,
}

/// A Lab held weakly (a thread that must not keep it alive).
pub(crate) struct WeakLab(std::sync::Weak<Inner>);

impl WeakLab {
    pub(crate) fn upgrade(&self) -> Option<Lab> {
        self.0.upgrade().map(|inner| Lab { inner })
    }
}

impl Lab {
    fn lock(&self) -> std::sync::MutexGuard<'_, St> {
        self.inner.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn loaded<'a>(st: &'a mut St, cfg: &Value) -> &'a mut Vec<Value> {
        st.runs.get_or_insert_with(|| crate::lab_view::lab_runs_file(cfg))
    }

    /// The run list as held now.
    pub fn runs(&self, cfg: &Value) -> Vec<Value> {
        Self::loaded(&mut self.lock(), cfg).clone()
    }

    /// Changes the run list in place (Use in Bob marks a run used).
    pub fn edit<R>(&self, cfg: &Value, f: impl FnOnce(&mut Vec<Value>) -> R) -> R {
        f(Self::loaded(&mut self.lock(), cfg))
    }

    /// The job queue as held, changed or read in place (loaded from queue.json on first use).
    pub(crate) fn with_queue<R>(&self, cfg: &Value, f: impl FnOnce(&mut crate::lab_queue::Held) -> R) -> R {
        let mut st = self.lock();
        let q = st.queue.get_or_insert_with(|| crate::lab_queue::Held::load(cfg));
        f(q)
    }

    /// Held while the queue looks, so two looks never overlap.
    pub(crate) fn queue_ticking(&self) -> std::sync::MutexGuard<'_, ()> {
        self.inner.queue_tick.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Marks the queue's timer started; false when it already was.
    pub(crate) fn arm_queue_timer(&self) -> bool {
        let mut st = self.lock();
        !std::mem::replace(&mut st.queue_timer, true)
    }

    /// The Diffusion page's question, looked at or changed under the Lab's lock.
    pub(crate) fn diffusion<R>(&self, f: impl FnOnce(&mut crate::lab_diffusion::Slot) -> R) -> R {
        f(&mut self.lock().diffusion)
    }

    /// The full-size download, looked at or changed under the Lab's lock.
    pub(crate) fn full<R>(&self, f: impl FnOnce(&mut crate::lab_full::Slot) -> R) -> R {
        f(&mut self.lock().full)
    }

    /// Whether a Lab job runs now (Node's `Boolean(this.job)`).
    pub fn busy(&self) -> bool {
        self.lock().job.is_some()
    }

    /// The job running now, if any.
    pub fn job(&self) -> Option<Job> {
        self.lock().job.clone()
    }

    /// lab.js save: runs.json, the newest 50.
    pub fn save(&self, cfg: &Value) {
        let list = self.runs(cfg);
        let kept = Value::Array(list[list.len().saturating_sub(50)..].to_vec());
        let _ = write_json(&lab_dir(cfg).join("runs.json"), &kept);
    }

    /// Every event the Lab sends, for a listener of its own (tests; the window gets them on /api/events).
    pub fn listen(&self) -> Receiver<Value> {
        let (tx, rx) = channel();
        self.inner.ears.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        rx
    }

    /// brain.broadcast: to every window, and every listener.
    pub fn broadcast(&self, b: &Brain, ev: Value) {
        if let Some(d) = b.agent.get() {
            d.broadcast(ev.clone());
        }
        self.inner.ears.lock().unwrap_or_else(|e| e.into_inner()).retain(|tx| tx.send(ev.clone()).is_ok());
    }

    /// One run, changed.
    pub fn update(&self, cfg: &Value, id: &str, f: impl FnOnce(&mut Value)) -> Value {
        let mut st = self.lock();
        let runs = Self::loaded(&mut st, cfg);
        match runs.iter_mut().find(|r| get(r, "id") == Some(&json!(id))) {
            Some(r) => {
                f(r);
                r.clone()
            }
            None => Value::Null,
        }
    }

    /// lab.js tell: saved, and its view on the events stream.
    pub fn tell(&self, b: &Brain, cfg: &Value, id: &str, f: impl FnOnce(&mut Value)) -> Value {
        let r = self.update(cfg, id, f);
        self.save(cfg);
        self.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
        r
    }

    /// Starts a job when none runs: the run goes on the list and is saved. False when one already runs.
    pub(crate) fn begin(&self, cfg: &Value, run: Value, job: Job) -> bool {
        let mut st = self.lock();
        if st.job.is_some() {
            return false;
        }
        Self::loaded(&mut st, cfg).push(run);
        st.job = Some(job);
        drop(st);
        self.save(cfg);
        true
    }

    pub(crate) fn end(&self, id: &str) {
        let mut st = self.lock();
        if st.job.as_ref().is_some_and(|j| j.id == id) {
            st.job = None;
        }
    }

    /// lab.js stop: Stop pressed on the job running now.
    pub fn stop(&self) -> bool {
        match self.job() {
            Some(j) => {
                j.stop.abort();
                true
            }
            None => false,
        }
    }
}

/// Lets go of a job when its thread ends, however it ends (Node's finally { this.job = null }). A run still marked
/// running then (the thread panicked) is marked failed, so the page never shows a job nothing runs.
pub(crate) struct JobEnd {
    b: Brain,
    id: String,
}

impl JobEnd {
    pub(crate) fn new(b: Brain, id: String) -> JobEnd {
        JobEnd { b, id }
    }
}

impl Drop for JobEnd {
    fn drop(&mut self) {
        let cfg = self.b.cfg();
        let lab = self.b.lab.clone();
        let mut left = false;
        lab.update(&cfg, &self.id, |r| {
            if r.get("state") == Some(&json!("running")) {
                r["state"] = json!("failed");
                r["error"] = json!("The job stopped unexpectedly.");
                left = true;
            }
        });
        if left {
            lab.save(&cfg);
        }
        lab.end(&self.id);
    }
}

/// `lab-${Date.now().toString(36)}`.
pub fn new_run_id(now: f64) -> String {
    format!("lab-{}", crate::helpers::base36(now as u64))
}

/// The checks every Lab job makes before it starts (lab.js start and preflight). Err is what Node throws.
pub fn preflight(b: &Brain, cfg: &Value) -> Result<(), String> {
    if !lab_on(cfg) {
        return Err("The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.".into());
    }
    let room = crate::lab_view::room(&b.machine);
    if room["ok"] != json!(true) {
        return Err(js::string(room.get("why")));
    }
    if b.lab.busy() {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    if cfg.get("session") == Some(&json!("light")) {
        return Err("Gaming is on, so the Lab waits. Switch the session to Normal to run it.".into());
    }
    Ok(())
}

/// Bob's brain on the card: when a job needs the card and `unload` wasn't given, the names to ask about
/// ({ needUnload, names }); with `unload`, it is let go first. Only the brain Rust's own engine holds counts here.
pub fn card_check(b: &Brain, unload: bool) -> Option<Value> {
    let link = b.agent.get()?.link();
    let (name, _) = link.current()?;
    if !unload {
        return Some(json!({ "needUnload": true, "names": [name] }));
    }
    link.unload_all();
    None
}

// ---------------------------------------------------------------- programs (lab-plan.js run, lab-test.js startServer)

/// The environment a Lab program gets: Bob's own, with the keys Windows needs to start a program at all.
pub fn child_env(b: &Brain) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = b.machine.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for (k, v) in crate::engine::server::system_keys(&|k| std::env::var(k).ok()) {
        if !env.iter().any(|(x, _)| *x == k) {
            env.push((k, v));
        }
    }
    env
}

pub(crate) fn command(exe: &Path, args: &[String], env: &[(String, String)]) -> Command {
    let mut c = Command::new(exe);
    c.args(args).env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    crate::no_data_out::apply(&mut c);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as Node's windowsHide
    }
    c
}

/// A job's log line writer (`${new Date().toISOString()} ${t}\n` added to a lab.log).
pub type Log<'a> = &'a dyn Fn(&str);

/// A log in `dir`/lab.log (lab.js go's log, pageLog): lines that can't be written are dropped.
pub fn dir_log(dir: PathBuf) -> impl Fn(&str) {
    move |t: &str| {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("lab.log")) {
            let _ = writeln!(f, "{} {t}", js::iso_time(js::now_ms()));
        }
    }
}

/// path.basename.
/// A program's plain name for a message: no folder, and no ".exe" on Windows (the same words on every system).
pub(crate) fn program_name(p: &Path) -> String {
    let b = base(p);
    match b.len().checked_sub(4) {
        Some(i) if b.is_char_boundary(i) && b[i..].eq_ignore_ascii_case(".exe") => b[..i].to_string(),
        _ => b,
    }
}

pub(crate) fn base(p: &Path) -> String {
    crate::lab_plans::basename(&js::ps(p))
}

fn keep_tail(into: &Arc<Mutex<String>>, more: &[u8], n: usize) {
    let mut g = into.lock().unwrap_or_else(|e| e.into_inner());
    g.push_str(&String::from_utf8_lossy(more));
    if g.len() > n * 4 {
        *g = crate::runner::tail(&g, n);
    }
}

pub(crate) fn pipe_into(r: Option<impl Read + Send + 'static>, into: Arc<Mutex<String>>, n: usize) -> Option<std::thread::JoinHandle<()>> {
    pipe_marked(r, into, n, None)
}

/// The engine lines a Lab job looks for after load, kept whole however long the log gets: the hot-expert cache's
/// brain fingerprint (Lamplight 0016) and the `!!!` lines that say a feature is on or was refused.
pub const MARKS: [&str; 2] = ["MoE cache brain fingerprint", "!!!"];

/// pipe_into, also keeping every line that holds one of MARKS (up to 200) in `marks`.
fn pipe_marked(r: Option<impl Read + Send + 'static>, into: Arc<Mutex<String>>, n: usize, marks: Option<Arc<Mutex<Vec<String>>>>) -> Option<std::thread::JoinHandle<()>> {
    let mut r = r?;
    Some(std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut part = String::new();
        while let Ok(k) = r.read(&mut buf) {
            if k == 0 {
                break;
            }
            keep_tail(&into, &buf[..k], n);
            if let Some(m) = &marks {
                part.push_str(&String::from_utf8_lossy(&buf[..k]));
                while let Some(i) = part.find('\n') {
                    let line: String = part.drain(..=i).collect();
                    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
                    if g.len() < 200 && MARKS.iter().any(|w| line.contains(w)) {
                        g.push(line.trim().to_string());
                    }
                }
                if part.len() > 64 * 1024 {
                    part.clear();
                }
            }
        }
    }))
}

/// lab-plan.js run: a program to its end, its last 3000 characters of output kept. Stop ends it.
pub fn run_tool(exe: &Path, args: &[String], env: &[(String, String)], stop: &Signal, log: Log) -> Result<String, String> {
    log(&format!("{} {}", base(exe), args.join(" ")));
    let mut c = command(exe, args, env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start {}: {}", base(exe), crate::runner::spawn_words(&js::ps(exe), &e)))?;
    let tail = Arc::new(Mutex::new(String::new()));
    let a = pipe_into(c.stdout.take(), tail.clone(), 3000);
    let e = pipe_into(c.stderr.take(), tail.clone(), 3000);
    let code = loop {
        if stop.aborted() {
            let _ = c.kill();
            let _ = c.wait();
            break None;
        }
        match c.try_wait() {
            Ok(Some(st)) => break Some(st.code()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break Some(None),
        }
    };
    for h in [a, e].into_iter().flatten() {
        let _ = h.join();
    }
    let t = crate::runner::tail(&tail.lock().unwrap_or_else(|e| e.into_inner()), 3000);
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    match code {
        Some(Some(0)) => Ok(t),
        Some(code) => {
            let lines: Vec<&str> = t.split('\n').filter(|l| !l.is_empty()).collect();
            let last = lines[lines.len().saturating_sub(2)..].join(" | ");
            Err(format!("{} stopped (code {}): {last}", program_name(exe), code.map(|c| c.to_string()).unwrap_or_else(|| "null".into())))
        }
        None => Err(STOPPED.into()),
    }
}

/// lab-test.js freePort: a port nothing listens on now.
pub fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn term(pid: u32) {
    // SIGTERM, as Node's child.kill() sends.
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
}
#[cfg(not(unix))]
fn term(_pid: u32) {}

/// stopChild: asked first, made to after `grace`, and waited for.
pub fn stop_child(c: &mut Child, grace: Duration) {
    if matches!(c.try_wait(), Ok(Some(_))) {
        return;
    }
    term(c.id());
    let until = Instant::now() + grace;
    while Instant::now() < until {
        if matches!(c.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// A llama-server the Lab started for one brain. Stopped when let go of.
pub struct Server {
    pub port: u16,
    /// 'card' or 'processor': where the brain went.
    pub place: &'static str,
    child: Child,
    err: Arc<Mutex<String>>,
    marks: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// The engine's marked lines so far (MARKS), from the start of its log.
    pub fn marks(&self) -> Vec<String> {
        self.marks.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    /// The last of what the engine wrote.
    pub fn said(&self) -> String {
        self.err.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn stop(&mut self) {
        stop_child(&mut self.child, Duration::from_secs(5));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What a server is started with besides the brain.
#[derive(Default)]
pub struct Serve<'a> {
    pub mmproj: Option<&'a str>,
    pub ctx: Option<u64>,
    /// More llama-server flags.
    pub args: Vec<String>,
    /// false: no second try on the processor only.
    pub card_only: bool,
}

/// GET /health answered 200.
fn healthy(port: u16) -> bool {
    crate::engine::server::health(port, Duration::from_secs(2)) == Some(200)
}

/// lab-test.js startServer: the brain on the card first (--fit on), then on the processor (-ngl 0). Waits for /health
/// (asked every second, up to ten minutes for each try) while the engine runs.
pub fn start_server(exe: &Path, gguf: &str, o: Serve, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Server, String> {
    let ctx = o.ctx.unwrap_or(8192);
    let tries: Vec<[&str; 2]> = if o.card_only { vec![["--fit", "on"]] } else { vec![["--fit", "on"], ["-ngl", "0"]] };
    let mut last = String::new();
    for extra in tries {
        let port = free_port()?;
        let mut args: Vec<String> = vec!["-m".into(), gguf.into()];
        if let Some(mm) = o.mmproj.filter(|m| !m.is_empty()) {
            args.extend(["--mmproj".into(), mm.into()]);
        }
        args.extend(["--host", "127.0.0.1", "--port"].iter().map(|s| s.to_string()));
        args.push(port.to_string());
        args.extend(["-c".to_string(), ctx.to_string(), "--jinja".into(), "--no-webui".into()]);
        args.extend(o.args.iter().cloned());
        args.extend(extra.iter().map(|s| s.to_string()));
        log(&format!("llama-server {}", args.join(" ")));
        let mut child = command(exe, &args, env).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| crate::runner::spawn_words(&js::ps(exe), &e))?;
        let err = Arc::new(Mutex::new(String::new()));
        let marks = Arc::new(Mutex::new(vec![]));
        let _reader = pipe_marked(child.stderr.take(), err.clone(), 4000, Some(marks.clone()));
        let began = Instant::now();
        let mut up = false;
        while began.elapsed() < Duration::from_secs(600) {
            if stop.aborted() {
                stop_child(&mut child, Duration::from_secs(5));
                return Err(STOPPED.into());
            }
            if !matches!(child.try_wait(), Ok(None)) {
                break;
            }
            if healthy(port) {
                up = true;
                break;
            }
            // A second between looks, Stop seen within a tenth of one.
            for _ in 0..10 {
                if stop.aborted() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if up {
            return Ok(Server { port, place: if extra[0] == "-ngl" { "processor" } else { "card" }, child, err, marks });
        }
        stop_child(&mut child, Duration::from_secs(5));
        let t = crate::runner::tail(&err.lock().unwrap_or_else(|e| e.into_inner()), 4000);
        let lines: Vec<&str> = t.split('\n').filter(|l| !l.is_empty()).collect();
        last = lines[lines.len().saturating_sub(3)..].join(" | ");
    }
    Err(js::trim(&format!("The brain didn't start in the Lab test. {}", if last.is_empty() { String::new() } else { format!("llama-server said: {last}") })).to_string())
}

/// A small request to a Lab server that isn't a brain's answer (Brain Engine's /expert-mask): a connect timeout and a
/// read limit. Some(status, body) when it answered.
pub fn plain_request(port: u16, method: &str, path: &str, body: Option<&Value>, read_limit: Duration) -> Option<(u16, String)> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5)).ok()?;
    let _ = s.set_read_timeout(Some(read_limit));
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let head = if body.is_some() {
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", text.len())
    } else {
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")
    };
    s.write_all(head.as_bytes()).ok()?;
    s.write_all(text.as_bytes()).ok()?;
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    let all = String::from_utf8_lossy(&got).into_owned();
    let (h, rest) = all.split_once("\r\n\r\n")?;
    let status = h.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = h.to_ascii_lowercase().contains("transfer-encoding: chunked");
    Some((status, if chunked { dechunk(rest) } else { rest.to_string() }))
}

fn dechunk(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// lab-measure.js sha256File: read in pieces, Stop seen between them.
pub fn sha256_file(file: &Path, stop: &Signal) -> Result<String, String> {
    let mut f = std::fs::File::open(file).map_err(|e| crate::lab_gguf::node_error(&e, "open", Some(file)))?;
    let mut h = crate::hash::Sha256::default();
    let mut buf = vec![0u8; 16 << 20];
    loop {
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(h.hex());
        }
        h.update(&buf[..n]);
    }
}

// ---------------------------------------------------------------- the measurement record (lab-measure.js measureRecord)

/// measureRecord: the same shape the Forge and the PC benchmarks write, so Compare can put any of them side by side.
pub struct Measure<'a> {
    pub name: &'a str,
    pub sha256: &'a str,
    pub facts: &'a Map<String, Value>,
    pub size_gb: f64,
    pub template: Option<&'a Value>,
    pub parent: Option<&'a str>,
    pub test: Option<&'a Value>,
    pub engine: &'a str,
    pub when: f64,
}

pub fn measure_record(cfg: &Value, m: Measure) -> Value {
    let mut brain = Map::new();
    brain.insert("name".into(), json!(m.name));
    if !m.sha256.is_empty() {
        brain.insert("sha256".into(), json!(m.sha256));
    }
    if truthy(m.facts.get("fileType")) {
        brain.insert("quant".into(), m.facts["fileType"].clone());
    }
    if truthy(m.facts.get("experts")) {
        brain.insert("expertsKept".into(), m.facts["experts"].clone());
    }
    if m.size_gb != 0.0 && !m.size_gb.is_nan() {
        brain.insert("sizeGB".into(), js::num(m.size_gb));
    }
    if let Some(t) = m.template.filter(|t| truthy(Some(t))) {
        brain.insert("template".into(), t.clone());
    }
    if let Some(p) = m.parent.filter(|p| !p.is_empty()) {
        brain.insert("parent".into(), json!(p));
    }
    let mut place = Map::new();
    place.insert("place".into(), json!("home"));
    let test = m.test.filter(|t| !t.is_null());
    let card = js::number(cfg.get("gpuVramGB"));
    let at = test.and_then(|t| t.get("where")).and_then(Value::as_str);
    if at == Some("card") && card != 0.0 && !card.is_nan() {
        place.insert("card".into(), json!(format!("{} GB card", js::num_text(card))));
    } else if at == Some("processor") {
        place.insert("card".into(), json!("processor only"));
    }
    let test_engine = test.and_then(|t| t.get("engine")).filter(|e| truthy(Some(e)));
    if !m.engine.is_empty() || test_engine.is_some() {
        place.insert("engine".into(), test_engine.cloned().unwrap_or(json!(m.engine)));
    }
    place.insert("settings".into(), json!("-c 8192 --jinja --fit on, thinking off, temperature 0"));
    let mut rec = Map::new();
    rec.insert("brain".into(), Value::Object(brain));
    rec.insert("where".into(), Value::Object(place));
    rec.insert("when".into(), json!(js::iso_time(m.when)[..10].to_string()));
    if let Some(Value::Object(parts)) = test.and_then(|t| t.get("parts")) {
        let names = &crate::lab_quiz::tables()["parts"];
        let mut scores = Map::new();
        for (k, v) in parts {
            let label = names.get(k).map(|n| js::string(Some(n))).unwrap_or_else(|| k.clone());
            scores.insert(label, v.get("score").cloned().unwrap_or(Value::Null));
        }
        scores.insert("Lab test (all)".into(), test.and_then(|t| t.get("score")).cloned().unwrap_or(Value::Null));
        rec.insert("scores".into(), Value::Object(scores));
    }
    let tps = test.map(|t| js::number(t.get("tps"))).filter(|x| *x != 0.0 && !x.is_nan());
    let pre = test.map(|t| js::number(t.get("prefillTps"))).filter(|x| *x != 0.0 && !x.is_nan());
    if tps.is_some() || pre.is_some() {
        let mut sp = Map::new();
        if let Some(x) = tps {
            sp.insert("tps".into(), js::num(x));
        }
        if let Some(x) = pre {
            sp.insert("prefillTps".into(), js::num(x));
        }
        rec.insert("speed".into(), Value::Object(sp));
    }
    Value::Object(rec)
}

/// engines.js engineNameOf for the Lab's server.
pub fn engine_name(cfg: &Value, m: &crate::Machine) -> &'static str {
    let server = tool(cfg, m, "llama-server");
    crate::lab_view::engine_name_of(cfg, server.path.parent().unwrap_or(Path::new("")))
}

fn size_of(f: &str) -> f64 {
    std::fs::metadata(f).map(|m| m.len() as f64).unwrap_or(0.0)
}

// ---------------------------------------------------------------- POST /api/lab/start (lab.js start)

/// POST /api/lab/start: a recipe from the Lab page becomes a job. Answers { started: <run> }, or { needUnload, names }
/// when Bob's brain is on the card and `unload` wasn't given.
pub fn start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match start_make(b, get(&bd, "recipe"), get(&bd, "unload") == Some(&json!(true))) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

fn start_make(b: &Brain, recipe: Option<&Value>, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = crate::lab_plans::lab_plan(b, recipe)?;
    if let Some(first) = p.problems.first() {
        return Err(first.clone());
    }
    b.lab.free_peek();
    if p.steps.iter().any(|s| s["card"] == json!(true)) {
        if let Some(ask) = card_check(b, unload) {
            return Ok(ask);
        }
    }
    let brain = crate::lab_plans::brain_by_id(&cfg, &b.machine, p.recipe.get("from")).ok_or("Pick a brain to start from.")?;
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let from_gb = crate::lab_view::inspect(&brain).ok().flatten().and_then(|f| f.get("sizeGB").cloned()).filter(|v| truthy(Some(v))).unwrap_or(json!(0));
    let run = json!({
        "id": id, "name": p.recipe["name"], "slug": p.slug, "from": brain["id"], "fromName": brain["name"], "fromGB": from_gb,
        "recipe": p.recipe, "state": "running", "at": js::num(now),
        "steps": p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"], "state": "waiting" })).collect::<Vec<_>>(),
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(&cfg, run.clone(), Job { id: id.clone(), kind: "make".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let rid = id.clone();
    std::thread::Builder::new()
        .name("lab-job".into())
        .spawn(move || {
            let _end = JobEnd { b: twin.twin(), id: rid.clone() };
            go_make(&twin, &rid, p, brain, &stop);
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// POST /api/lab/stop: Stop on the Lab's job.
pub fn stop(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    Reply::ok(json!({ "stopped": b.lab.stop() }))
}

/// What a step hands back to the job.
struct Made {
    keep: Value,
    keep_done: bool,
    coverage: Option<Value>,
    tried: Option<(Value, Value)>,
    last_counts: Option<Counts>,
    folded: Option<Value>,
    /// What REAP scoring read and kept.
    reap: Option<Value>,
    tests: Map<String, Value>,
    skill_counts: Vec<(String, Counts)>,
}

/// lab.js go: the make job's steps in order, then the report and the measurement records.
fn go_make(b: &Brain, id: &str, p: crate::lab_plans::RecipePlan, brain: Value, stop: &Signal) {
    let cfg = b.cfg();
    let lab = b.lab.clone();
    let dir = p.dir.clone().unwrap_or_default();
    let log_fn = dir_log(dir.clone());
    let log: Log = &log_fn;
    let name = js::string(p.recipe.get("name"));
    let mut made = Made { keep: Value::Null, keep_done: false, coverage: None, tried: None, last_counts: None, folded: None, reap: None, tests: Map::new(), skill_counts: vec![] };
    let res = (|| -> Result<Option<Value>, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (i, s) in p.steps.iter().enumerate() {
            let sid = js::string(s.get("id"));
            lab.tell(b, &cfg, id, |r| {
                r["step"] = s["id"].clone();
                r["stepLabel"] = s["label"].clone();
                r["steps"][i]["state"] = json!("running");
                r["progress"] = json!(0);
            });
            let t0 = Instant::now();
            let progress = |x: f64| {
                let r = lab.update(&cfg, id, |r| r["progress"] = js::num(js::round(100.0 * x)));
                lab.broadcast(b, json!({ "type": "lab", "run": run_view(&r) }));
            };
            make_step(b, &cfg, id, &p, &brain, s, &sid, &mut made, &progress, stop, log)?;
            let ms = t0.elapsed().as_millis() as u64;
            lab.tell(b, &cfg, id, |r| {
                r["steps"][i]["state"] = json!("done");
                r["steps"][i]["ms"] = json!(ms);
                r["progress"] = json!(100);
            });
        }
        let first = p.finals.first().cloned().unwrap_or_default();
        let gguf = js::string(brain.get("gguf"));
        let size_gb = crate::lab_gguf::round1(size_of(&first) / GB);
        if let (Some((full, _)), false) = (&made.tried, made.tests.contains_key("compare")) {
            let mut c = full.clone();
            c["engine"] = json!("Brain Engine");
            made.tests.insert("compare".into(), c);
        }
        let from_gb = crate::lab_gguf::round1(size_of(&gguf) / GB);
        let mut report = Map::new();
        if let Some((full, masked)) = &made.tried {
            report.insert("tried".into(), json!({ "full": full["score"], "masked": masked["score"] }));
        }
        report.insert("made".into(), made.tests.get("test").cloned().unwrap_or(Value::Null));
        report.insert("from".into(), made.tests.get("compare").cloned().unwrap_or(Value::Null));
        report.insert("sizeGB".into(), js::num(size_gb));
        report.insert("fromGB".into(), js::num(from_gb));
        report.insert("at".into(), js::num(js::now_ms().floor()));
        if let Some(c) = &made.coverage {
            report.insert("coverage".into(), c.clone());
        }
        if let Some(f) = &made.folded {
            report.insert("folded".into(), f.clone());
        }
        if let Some(r) = &made.reap {
            report.insert("reap".into(), r.clone());
        }
        if let Some(d) = made.tests.get("drift") {
            report.insert("drift".into(), d.clone());
        }
        let report = Value::Object(report);
        lab.update(&cfg, id, |r| {
            r["files"] = json!({ "gguf": first, "mmproj": p.reader });
            r["sizeGB"] = js::num(size_gb);
            r["report"] = report.clone();
        });
        let mut rep = json!({ "name": name, "from": brain["name"], "recipe": p.recipe });
        for (k, v) in report.as_object().cloned().unwrap_or_default() {
            rep[k] = v;
        }
        write_json(&dir.join("lab-report.json"), &rep).map_err(|e| e.to_string())?;
        lab.tell(b, &cfg, id, |r| r["stepLabel"] = json!("Write the measurement record"));
        let facts = read_gguf(Path::new(&first)).map(|g| brain_facts(&g)).unwrap_or_default();
        let parent_facts = read_gguf(Path::new(&gguf)).map(|g| brain_facts(&g)).unwrap_or_default();
        let engine = engine_name(&cfg, &b.machine);
        let sha = sha256_file(Path::new(&first), stop)?;
        let bname = js::string(brain.get("name"));
        let rec = measure_record(&cfg, Measure { name: &name, sha256: &sha, facts: &facts, size_gb, template: p.recipe.get("template"), parent: Some(&bname), test: made.tests.get("test"), engine, when: js::now_ms() });
        write_json(&dir.join("measure.json"), &rec).map_err(|e| e.to_string())?;
        if let Some(cmp) = made.tests.get("compare") {
            let sha = sha256_file(Path::new(&gguf), stop)?;
            let rec = measure_record(&cfg, Measure { name: &bname, sha256: &sha, facts: &parent_facts, size_gb: from_gb, template: None, parent: None, test: Some(cmp), engine, when: js::now_ms() });
            write_json(&dir.join("measure-parent.json"), &rec).map_err(|e| e.to_string())?;
        }
        Ok(made.tests.get("test").and_then(|t| t.get("score")).cloned())
    })();
    match res {
        Ok(score) => {
            lab.tell(b, &cfg, id, |r| {
                r["state"] = json!("done");
                r["step"] = json!("");
                r["stepLabel"] = json!("");
            });
            let mut ev = json!({ "type": "lab-done", "name": name, "ok": true });
            if let Some(s) = score {
                ev["score"] = s;
            }
            // Node lets go of the job in the same tick as this event, so nothing sees it busy after.
            lab.end(id);
            lab.broadcast(b, ev);
        }
        Err(e) => fail(b, (id, &name), &e, stop, "You stopped it.", log),
    }
}

/// The catch every job shares: stopped or failed, the running step marked failed, the log told, the page told.
/// `job` is the run's id and name.
pub fn fail(b: &Brain, job: (&str, &str), e: &str, stop: &Signal, stopped_words: &str, log: Log) {
    let (id, name) = job;
    let cfg = &b.cfg();
    let lab = b.lab.clone();
    let error = if stop.aborted() { stopped_words.to_string() } else { e.to_string() };
    log(&format!("failed: {e}"));
    lab.tell(b, cfg, id, |r| {
        r["state"] = json!(if stop.aborted() { "stopped" } else { "failed" });
        r["error"] = json!(error);
        if let Some(steps) = r.get_mut("steps").and_then(Value::as_array_mut) {
            if let Some(s) = steps.iter_mut().find(|x| x.get("state") == Some(&json!("running"))) {
                s["state"] = json!("failed");
            }
        }
    });
    lab.end(id);
    lab.broadcast(b, json!({ "type": "lab-done", "name": name, "ok": false, "error": error }));
}

fn run_field(s: &Value, k: &str) -> String {
    js::string_or_empty(js::at(s, &["run", k]))
}

/// The keep list, worked out once (by Try it first, or by the cut): the busiest count's, an expert list's, or the
/// coverage rule's over every skill's count.
fn keep_now(src: &str, p: &crate::lab_plans::RecipePlan, made: &mut Made, log: Log) -> Result<Value, String> {
    made.keep_done = true;
    let c = &p.recipe["smaller"]["cut"];
    let how = js::string(c.get("how"));
    if how == "file" {
        let f = js::string_or_empty(c.get("file"));
        return Ok(js::read_json_strict(Path::new(&f)).and_then(|v| v.get("layers").cloned()).unwrap_or(Value::Null));
    }
    if how != "cover" {
        return Ok(made.keep.clone());
    }
    let f = brain_facts(&read_gguf(Path::new(src))?);
    let experts = js::number(f.get("experts"));
    let skills: Vec<(Value, Counts)> = made.skill_counts.iter().map(|(n, c)| (json!(n), c.clone())).collect();
    let strong: Vec<String> = c["strong"].as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect();
    let cover = js::number(c.get("cover"));
    let cov = crate::lab_usage::coverage_keep(&skills, cover, &strong, 0.99, js::number(c.get("keep")), 0.0, js::number(f.get("used")));
    if cov.k >= experts {
        return Err(format!("Covering every skill at {}% needs all {} experts in some layer, so there's nothing to cut. Pick 90%, or set how many experts to keep.", js::num_text(js::round(cover * 100.0)), js::num_text(experts)));
    }
    let r1 = |x: f64| js::num(js::round(1000.0 * x) / 10.0);
    let sizes = &cov.sizes;
    let min = sizes.iter().copied().min().map(|x| x as f64).unwrap_or(f64::INFINITY);
    let max = sizes.iter().copied().max().map(|x| x as f64).unwrap_or(f64::NEG_INFINITY);
    let avg = sizes.iter().sum::<usize>() as f64 / sizes.len() as f64;
    let skills_view: Vec<Value> = cov.shares.iter().map(|x| json!({ "name": x.name, "average": r1(x.average), "worst": r1(x.worst), "worstLayer": x.worst_layer })).collect();
    let coverage = json!({ "experts": js::num(cov.k), "of": js::num(experts), "sizes": { "min": js::num(min), "max": js::num(max), "average": js::num(avg) }, "skills": skills_view });
    let keep = lab_cut::rows_json(&cov.keep);
    let slug = p.slug.clone().unwrap_or_default();
    let dir = p.dir.clone().unwrap_or_default();
    write_json(
        &dir.join(format!("{slug}-keep.json")),
        &json!({ "name": p.recipe["name"], "experts": js::num(cov.k), "cover": c["cover"], "strong": c["strong"], "strong_cover": 0.99, "skills": made.skill_counts.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), "layers": keep }),
    )
    .map_err(|e| e.to_string())?;
    write_json(&dir.join("coverage.json"), &coverage).map_err(|e| e.to_string())?;
    let line: Vec<String> = coverage["skills"].as_array().into_iter().flatten().map(|x| format!("{} {}% (worst {}%)", js::string(x.get("name")), js::string(x.get("average")), js::string(x.get("worst")))).collect();
    log(&format!("coverage cut: keeping {} of {}; {}", js::num_text(cov.k), js::num_text(experts), line.join(", ")));
    made.coverage = Some(coverage);
    Ok(keep)
}

/// llama-imatrix on the card, and on the processor when that fails (not when stopped).
pub(crate) fn imatrix(b: &Brain, model: &str, corpus: &str, out: &str, chunks: &str, stop: &Signal, log: Log) -> Result<String, String> {
    let exe = tool(&b.cfg(), &b.machine, "llama-imatrix").path;
    let env = child_env(b);
    let base: Vec<String> = ["-m", model, "-f", corpus, "-o", out, "-c", "4096", "--chunks", chunks].iter().map(|s| s.to_string()).collect();
    let card: Vec<String> = base.iter().cloned().chain(["--fit".into(), "on".into()]).collect();
    match run_tool(&exe, &card, &env, stop, log) {
        Ok(t) => Ok(t),
        Err(e) if stop.aborted() => Err(e),
        Err(_) => run_tool(&exe, &base.into_iter().chain(["-ngl".into(), "0".into()]).collect::<Vec<_>>(), &env, stop, log),
    }
}

/// POST /expert-mask on Brain Engine: { keep } switched on (null: every expert).
pub(crate) fn post_mask(port: u16, keep: &Value) -> Result<(), String> {
    match plain_request(port, "POST", "/expert-mask", Some(&json!({ "keep": keep })), Duration::from_secs(30)) {
        Some((200..=299, _)) => Ok(()),
        Some((_, t)) => Err(format!("Brain Engine wouldn't switch the experts: {}", js::slice(&t, 200))),
        None => Err("fetch failed".into()),
    }
}

/// lab.js defaultSteps try: the brain on Brain Engine, the Lab test with every expert, then with only `mask`'s
/// experts switched on. The server is stopped when this returns, however it returns.
pub(crate) fn try_masked(b: &Brain, gguf: &str, mask: &Value, stop: &Signal, log: Log, progress: &dyn Fn(f64)) -> Result<(Value, Value), String> {
    let be = crate::lab_view::brain_engine(&b.cfg(), &b.machine).path;
    let srv = start_server(&be, gguf, Serve::default(), &child_env(b), stop, log)?;
    let a = Asker { port: srv.port, stop, gen: None, repeat: 0 };
    post_mask(srv.port, &Value::Null)?;
    let mut full = run_quiz(&a, QuizOpts { on_step: &mut |d, t| progress(d as f64 / t as f64 / 2.0), log: None })?;
    full["where"] = json!(srv.place);
    full["engine"] = json!("Brain Engine");
    post_mask(srv.port, mask)?;
    let mut masked = run_quiz(&a, QuizOpts { on_step: &mut |d, t| progress(0.5 + d as f64 / t as f64 / 2.0), log: None })?;
    masked["where"] = json!(srv.place);
    masked["engine"] = json!("Brain Engine");
    Ok((full, masked))
}

#[allow(clippy::too_many_arguments)]
fn make_step(b: &Brain, cfg: &Value, id: &str, p: &crate::lab_plans::RecipePlan, brain: &Value, s: &Value, sid: &str, made: &mut Made, progress: &dyn Fn(f64), stop: &Signal, log: Log) -> Result<(), String> {
    let lab = b.lab.clone();
    let chunks = js::num_text(js::number(p.recipe["lessons"].get("chunks")));
    let gguf = js::string(brain.get("gguf"));
    match sid {
        "lessons" => {
            let data = PathBuf::from(js::string_or_empty(cfg.get("dataDir")));
            let by = lab_cut::lesson_skills(&data, &p.recipe["lessons"])?;
            let text = by.iter().flat_map(|x| x.1.iter().cloned()).collect::<Vec<_>>().join("\n");
            if js::len16(&text) < 20000 {
                return Err("There isn't enough lesson text to count the experts on (it needs at least a few pages). Pick a bigger lesson set.".into());
            }
            std::fs::write(run_field(s, "corpus"), &text).map_err(|e| e.to_string())?;
            let mut small = vec![];
            for c in js::at(s, &["run", "corpora"]).and_then(Value::as_array).into_iter().flatten() {
                let skill = js::string(c.get("skill"));
                let file = js::string(c.get("file"));
                let t = by.iter().find(|x| x.0 == skill).map(|x| x.1.join("\n")).unwrap_or_default();
                if js::len16(&t) < 4000 {
                    log(&format!("skill {skill}: only {} characters, counted with the rest", js::len16(&t)));
                    small.push(skill);
                    std::fs::write(&file, &text).map_err(|e| e.to_string())?;
                } else {
                    std::fs::write(&file, &t).map_err(|e| e.to_string())?;
                }
            }
            if !small.is_empty() {
                lab.update(cfg, id, |r| {
                    let mut notes = r.get("notes").and_then(Value::as_array).cloned().unwrap_or_default();
                    notes.push(json!(format!("Too few lessons for {} to count on their own, so they were counted with the rest.", small.join(", "))));
                    r["notes"] = Value::Array(notes);
                });
            }
        }
        "count" => {
            let counts_file = run_field(s, "counts");
            let src = Some(run_field(s, "src")).filter(|x| !x.is_empty()).unwrap_or_else(|| gguf.clone());
            imatrix(b, &src, &run_field(s, "corpus"), &counts_file, &chunks, stop, log)?;
            let counts = lab_cut::read_counts(Path::new(&counts_file))?;
            if !counts.iter().any(Option::is_some) {
                return Err("llama-imatrix gave no per-expert counts. Bob's engine may be too old for that; update it in Settings, Engines.".into());
            }
            match js::at(s, &["run", "skill"]).filter(|v| truthy(Some(v))) {
                Some(sk) => made.skill_counts.push((js::string(Some(sk)), counts)),
                None => {
                    let n = js::number(js::at(s, &["run", "keep"]).filter(|v| v.is_number()).or(p.recipe["smaller"]["cut"].get("keep")));
                    made.keep = lab_cut::rows_json(&lab_cut::busiest(&counts, if n.is_finite() && n > 0.0 { n as usize } else { 0 }));
                    made.last_counts = Some(counts);
                    let slug = p.slug.clone().unwrap_or_default();
                    write_json(&p.dir.clone().unwrap_or_default().join(format!("{slug}-keep.json")), &json!({ "name": p.recipe["name"], "experts": p.recipe["smaller"]["cut"]["keep"], "layers": made.keep })).map_err(|e| e.to_string())?;
                }
            }
        }
        "reap" => {
            let src = run_field(s, "src");
            let n = js::number(js::at(s, &["run", "keep"]));
            let n = if n.is_finite() && n > 0.0 { n as usize } else { 0 };
            let text = std::fs::read_to_string(run_field(s, "corpus")).map_err(|e| e.to_string())?;
            let most = js::number(js::at(s, &["run", "chunks"]));
            let most = if most.is_finite() && most >= 1.0 { most as usize } else { 200 };
            // About 2,000 characters a piece: half an imatrix chunk of 4,096 tokens, read whole each time.
            let pieces = crate::lab_reap::pieces(&text, 2000, most);
            let be = crate::lab_view::brain_engine(cfg, &b.machine).path;
            let srv = start_server(&be, &src, Serve::default(), &child_env(b), stop, log)?;
            log(&format!("reap: {} pieces of the lessons through Lamplight on the {}", pieces.len(), srv.place));
            let scores = crate::lab_reap::score(srv.port, &pieces, stop, progress)?;
            drop(srv);
            let reap = scores.reap();
            made.keep = lab_cut::rows_json(&crate::lab_reap::keep_top(&reap, &scores.picks, n));
            made.last_counts = Some(scores.picks.clone());
            write_json(Path::new(&run_field(s, "scores")), &scores.file_json(&src)).map_err(|e| e.to_string())?;
            let slug = p.slug.clone().unwrap_or_default();
            write_json(&p.dir.clone().unwrap_or_default().join(format!("{slug}-keep.json")), &json!({ "name": p.recipe["name"], "experts": n, "by": "reap", "layers": made.keep })).map_err(|e| e.to_string())?;
            made.reap = Some(json!({ "pieces": scores.pieces, "experts": n, "of": scores.experts }));
            log(&format!("reap: scored {} experts per layer on {} pieces; keeping the {n} highest", scores.experts, scores.pieces));
        }
        "try" => {
            made.keep = keep_now(&gguf, p, made, log)?;
            let facts = brain_facts(&read_gguf(Path::new(&gguf))?);
            let mask = lab_cut::mask_for(&made.keep, &facts);
            let (full, masked) = try_masked(b, &run_field(s, "gguf"), &mask, stop, log, progress)?;
            let (fs, ms) = (full["score"].clone(), masked["score"].clone());
            lab.update(cfg, id, |r| {
                let mut rep = r.get("report").and_then(Value::as_object).cloned().unwrap_or_default();
                rep.insert("tried".into(), json!({ "full": fs, "masked": ms }));
                r["report"] = Value::Object(rep);
            });
            log(&format!("try it first: every expert {}, kept experts only {}", js::string(Some(&fs)), js::string(Some(&ms))));
            made.tried = Some((full, masked));
            if p.recipe["smaller"]["tryStop"] == json!(true) && js::number(Some(&ms)) < js::number(Some(&fs)) - 10.0 {
                return Err(format!(
                    "Tried first: with only the kept experts switched on it scored {}, against {} with all of them, so I stopped before cutting. Keep more experts, or protect more skills.",
                    js::string(Some(&ms)),
                    js::string(Some(&fs))
                ));
            }
        }
        "cut" => {
            let src = run_field(s, "src");
            if !made.keep_done {
                made.keep = keep_now(&src, p, made, log)?;
            }
            let why = lab_cut::check_keep(&read_gguf(Path::new(&src))?, &made.keep);
            if !why.is_empty() {
                return Err(why);
            }
            let fold = s["fold"] == json!(true);
            let out = run_field(s, "out");
            let mut on = |x: f64| progress(x);
            if fold {
                let use_counts = if !made.skill_counts.is_empty() { Some(lab_cut::fold_use(&made.skill_counts.iter().map(|x| x.1.clone()).collect::<Vec<_>>())) } else { made.last_counts.clone() };
                if use_counts.is_none() {
                    lab.update(cfg, id, |r| {
                        let mut notes = r.get("notes").and_then(Value::as_array).cloned().unwrap_or_default();
                        notes.push(json!("There were no counts for this cut (it used an expert list), so each kept expert weighs half and the experts folded into it share the other half."));
                        r["notes"] = Value::Array(notes);
                    });
                }
                let (folded, kept) = lab_cut::fold_gguf(Path::new(&src), Path::new(&out), &made.keep, use_counts.as_ref(), &mut on, stop)?;
                made.folded = Some(json!({ "experts": folded, "kept": kept }));
                log(&format!("fold: {folded} experts folded into the {kept} kept per layer"));
            } else {
                lab_cut::write_gguf(Path::new(&src), Path::new(&out), lab_cut::Cut { keep: Some(&made.keep), drop: &|_| false, set: vec![] }, &mut on, stop)?;
            }
            // Cutting in steps: the rung before this one was the job's own file and has done its work.
            if s["run"]["dropSrc"] == json!(true) && src != gguf {
                let _ = std::fs::remove_file(&src);
                log(&format!("removed the step file {}", base(Path::new(&src))));
            }
        }
        "reader" => {
            let drop = run_field(s, "drop");
            if drop == "none" {
                std::fs::copy(run_field(s, "src"), run_field(s, "out")).map_err(|e| e.to_string())?;
            } else if drop != "all" {
                let sight = drop == "sight";
                let dropper = move |n: &str| if sight { n.starts_with("v.") || (n.starts_with("mm.") && !n.starts_with("mm.a.")) } else { n.starts_with("a.") || n.starts_with("mm.a.") };
                let key = if sight { "clip.has_vision_encoder" } else { "clip.has_audio_encoder" };
                lab_cut::write_gguf(Path::new(&run_field(s, "src")), Path::new(&run_field(s, "out")), lab_cut::Cut { keep: None, drop: &dropper, set: vec![(key.into(), json!(false))] }, &mut |_| {}, stop)?;
            }
        }
        "imatrix" => {
            imatrix(b, &run_field(s, "src"), &run_field(s, "corpus"), &run_field(s, "out"), &chunks, stop, log)?;
        }
        "quantize" => {
            let exe = tool(cfg, &b.machine, "llama-quantize").path;
            let env = child_env(b);
            let mut args = vec![];
            let im = run_field(s, "imatrix");
            if !im.is_empty() {
                args.extend(["--imatrix".to_string(), im]);
            }
            let src = run_field(s, "src");
            let odd = run_field(s, "oddQ2");
            if !odd.is_empty() {
                if !crate::lab_squeeze::quantize_knows(&exe, &env, "Q2_0") {
                    return Err("This llama-quantize doesn't know Q2_0. Update the Lab's engine in Settings, Engines (Lamplight 48 or newer), or untick Q2_0 for odd shapes.".into());
                }
                let list = crate::lab_squeeze::odd_parts(&read_gguf(Path::new(&src))?);
                if list.is_empty() {
                    log("q2_0: no odd-shaped parts in this model, so the file is made as it is");
                } else {
                    std::fs::write(&odd, crate::lab_squeeze::type_file(&list, "q2_0")).map_err(|e| e.to_string())?;
                    log(&format!("q2_0: {} odd-shaped parts ({})", list.len(), list.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
                    args.extend(["--tensor-type-file".to_string(), odd]);
                }
            }
            let fit = js::number(js::at(s, &["run", "fit"]));
            if fit.is_finite() && fit > 0.0 {
                if !crate::lab_squeeze::quantize_knows(&exe, &env, "--target-size") {
                    return Err("This llama-quantize can't fit a size (bits by part). Update the Lab's engine in Settings, Engines (Lamplight 48 or newer).".into());
                }
                args.extend(["--target-size".to_string(), format!("{}", fit as u64), "--state-file".to_string(), run_field(s, "state")]);
                args.extend([src, run_field(s, "out")]);
            } else {
                args.extend([src, run_field(s, "out"), run_field(s, "type")]);
            }
            run_tool(&exe, &args, &env, stop, log)?;
        }
        "drift" => {
            let exe = tool(cfg, &b.machine, "llama-perplexity").path;
            let text = PathBuf::from(run_field(s, "text"));
            std::fs::write(&text, js::string(crate::lab_quiz::tables()["ladder"]["texts"].get("score"))).map_err(|e| e.to_string())?;
            let odds = PathBuf::from(run_field(s, "odds"));
            let _gone = crate::lab_ladder::Gone(odds.clone());
            let env = child_env(b);
            let base = crate::lab_quality::save_reference(&exe, Path::new(&run_field(s, "ref")), &text, &odds, &env, stop, log)?;
            progress(0.5);
            let d = if odds.is_file() {
                crate::lab_quality::drift(&exe, Path::new(&run_field(s, "gguf")), &text, &odds, &env, stop, log)?
            } else {
                crate::lab_quality::Drift { ppl: crate::lab_quality::surprise(&exe, Path::new(&run_field(s, "gguf")), &text, &env, stop, log)?, ..Default::default() }
            };
            made.tests.insert("drift".into(), crate::lab_quality::drift_json(&d, &crate::lab_quality::reference_label(&run_field(s, "refType")), base));
        }
        "test" | "compare" => {
            let exe = tool(cfg, &b.machine, "llama-server").path;
            let mm = run_field(s, "mmproj");
            let srv = start_server(&exe, &run_field(s, "gguf"), Serve { mmproj: Some(&mm), ..Default::default() }, &child_env(b), stop, log)?;
            let engine = match plain_request(srv.port, "GET", "/expert-mask", None, Duration::from_secs(3)) {
                Some((200..=299, _)) => "Brain Engine",
                _ => "llama.cpp",
            };
            let a = Asker { port: srv.port, stop, gen: None, repeat: 0 };
            let mut q = run_quiz(&a, QuizOpts { on_step: &mut |d, t| progress(d as f64 / t as f64), log: None })?;
            q["where"] = json!(srv.place);
            q["engine"] = json!(engine);
            made.tests.insert(sid.into(), q);
        }
        _ => {}
    }
    Ok(())
}

impl Lab {
    /// lab.js freePeek: Peek inside's engine goes (any other Lab job, Stop on Peek inside, three idle minutes, or a
    /// trace-less engine). Its server is stopped after the lock is let go.
    pub fn free_peek(&self) {
        // The engine stops before Peek inside says it holds none, so nothing sees "let go" while it still runs (on
        // Windows a stopped process takes a moment). Stopping it doesn't need the Lab, so it can't wait on itself.
        let mut st = self.lock();
        st.peek_gen += 1;
        st.peek = None;
    }

    /// Whether Peek inside's engine is held now, and for which brain file.
    pub fn peek_held(&self) -> Option<String> {
        self.lock().peek.as_ref().map(|p| p.gguf.clone())
    }

    /// Sets how long Peek inside's engine stays loaded after a question (tests use a short while).
    pub fn set_peek_idle(&self, d: Duration) {
        self.lock().peek_idle = Some(d);
    }

    pub(crate) fn peek_trace_ok(&self) -> Option<bool> {
        self.lock().peek_trace_ok
    }

    pub(crate) fn set_peek_trace_ok(&self, ok: bool) {
        self.lock().peek_trace_ok = Some(ok);
    }

    /// Hands a freshly started engine to the Lab to hold. Answers its port and place.
    pub(crate) fn hold_peek(&self, p: Peek) -> (u16, &'static str) {
        let at = (p.srv.port, p.srv.place);
        let old = {
            let mut st = self.lock();
            st.peek_gen += 1;
            st.peek.replace(p)
        };
        drop(old);
        at
    }

    /// The held engine's port, place and fingerprint when it has `gguf`; its idle timer is cleared (Node's
    /// clearTimeout).
    pub(crate) fn peek_for(&self, gguf: &str) -> Option<(u16, &'static str, String)> {
        let mut st = self.lock();
        st.peek_gen += 1;
        st.peek.as_ref().filter(|p| p.gguf == gguf).map(|p| (p.srv.port, p.srv.place, p.sha.clone()))
    }

    /// Keeps the brain file's fingerprint with the held engine, when it still has that file.
    pub(crate) fn set_peek_sha(&self, gguf: &str, sha: &str) {
        if let Some(p) = self.lock().peek.as_mut().filter(|p| p.gguf == gguf) {
            p.sha = sha.to_string();
        }
    }

    /// Starts a job that is no run on the run list (Peek inside's question). False when one already runs.
    pub(crate) fn begin_quiet(&self, job: Job) -> bool {
        let mut st = self.lock();
        if st.job.is_some() {
            return false;
        }
        st.job = Some(job);
        true
    }

    pub(crate) fn downgrade(&self) -> WeakLab {
        WeakLab(Arc::downgrade(&self.inner))
    }

    /// Holds a script a step started, in place of any before it of that kind.
    pub(crate) fn hold_kid(&self, which: &'static str, kid: Arc<Mutex<crate::lab_steps::Kid>>) {
        let old = {
            let mut st = self.lock();
            let old = st.kids.iter().position(|(w, _)| *w == which).map(|i| st.kids.remove(i));
            st.kids.push((which, kid));
            old
        };
        drop(old);
    }

    /// The script of that kind, while the Lab holds it.
    pub(crate) fn kid(&self, which: &str) -> Option<Arc<Mutex<crate::lab_steps::Kid>>> {
        self.lock().kids.iter().find(|(w, _)| *w == which).map(|(_, k)| k.clone())
    }

    /// Lets go of a script that has ended, when it is still the one held.
    pub(crate) fn forget_kid(&self, which: &str, kid: &std::sync::Weak<Mutex<crate::lab_steps::Kid>>) {
        let old = {
            let mut st = self.lock();
            st.kids.iter().position(|(w, k)| *w == which && std::ptr::eq(Arc::as_ptr(k), kid.as_ptr())).map(|i| st.kids.remove(i))
        };
        drop(old);
    }

    /// The idle timer (Node's setTimeout(freePeek, IDLE_MS) after each question): a thread that lets the engine go
    /// when nothing has asked it anything for the while. It holds the Lab weakly, so a Lab that is gone (the brain
    /// stopped) has already stopped the engine, and the thread ends.
    pub(crate) fn arm_peek_idle(&self) {
        let (gen, idle) = {
            let mut st = self.lock();
            if st.peek.is_none() {
                return;
            }
            st.peek_gen += 1;
            (st.peek_gen, st.peek_idle.unwrap_or(Duration::from_secs(180)))
        };
        let me = Arc::downgrade(&self.inner);
        let _ = std::thread::Builder::new().name("lab-peek-idle".into()).spawn(move || {
            let until = Instant::now() + idle;
            loop {
                let left = until.saturating_duration_since(Instant::now());
                std::thread::sleep(left.min(Duration::from_millis(500)));
                let Some(inner) = me.upgrade() else { return };
                let lab = Lab { inner };
                if lab.lock().peek_gen != gen {
                    return;
                }
                if Instant::now() >= until {
                    lab.free_peek();
                    return;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_ids_are_base36_times() {
        assert_eq!(new_run_id(1_764_740_621_000.0), "lab-mipl01xk");
    }

    #[test]
    fn a_measurement_record_has_nodes_shape() {
        let mut facts = Map::new();
        facts.insert("fileType".into(), json!("Q4_K_M"));
        facts.insert("experts".into(), json!(64));
        let test = json!({ "parts": { "general": { "score": 50 }, "odd": { "score": 1 } }, "score": 40, "tps": 12.5, "prefillTps": 0, "where": "card", "engine": "llama.cpp" });
        let rec = measure_record(&json!({ "gpuVramGB": 16 }), Measure { name: "A", sha256: "ab", facts: &facts, size_gb: 3.2, template: None, parent: Some("B"), test: Some(&test), engine: "Brain Engine", when: 1_764_740_621_000.0 });
        assert_eq!(
            rec,
            json!({
                "brain": { "name": "A", "sha256": "ab", "quant": "Q4_K_M", "expertsKept": 64, "sizeGB": 3.2, "parent": "B" },
                "where": { "place": "home", "card": "16 GB card", "engine": "llama.cpp", "settings": "-c 8192 --jinja --fit on, thinking off, temperature 0" },
                "when": "2025-12-03",
                "scores": { "General knowledge": 50, "odd": 1, "Lab test (all)": 40 },
                "speed": { "tps": 12.5 },
            })
        );
    }
}
