// Running llama-server (Lamplight or llama.cpp): start it with the command line args.rs builds, wait until /health says
// the brain is in, stop it cleanly, and start it again after a crash the way Bob's src/llamacpp.js does
// (startEngineNow, stopServer, crashed, isLoaded, idle let-go aside).
//
// The wait for a brain: /health is asked with a connect timeout only. While the engine answers that it is still
// loading (503), the load goes on, however long a big brain takes; only an engine that stops, or one that gives no
// answer at all for the load timeout (llamacpp.loadTimeoutSeconds, 300 s), fails the load. (Node also stops a load
// that runs past the load timeout while the engine says it is loading; the port does not, by design.)
//
// One engine runs one brain at a time. Every public call takes the lock only briefly; the slow parts (the wait, the
// stop) run without holding it.

use super::args::{self, Built, Facts, Memory, DEFAULT_CTX};
use super::extras::Env;
use super::js::{num, truthy};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// engine-care.js: three crashes in ten minutes and the engine is not started again for a while.
pub const CRASH_LIMIT: usize = 3;
pub const CRASH_WINDOW: Duration = Duration::from_secs(600);
const TAIL: usize = 4000;
const FULL: usize = 256 * 1024;

/// How the engine is set up: the computer's facts, the environment it starts from, and its waits.
#[derive(Debug, Clone)]
pub struct Setup {
    pub facts: Facts,
    /// The environment llama-server starts from (Bob's own); the keys Bob adds go on top.
    pub parent_env: Env,
    /// How often /health is asked while a brain loads.
    pub poll: Duration,
    /// How long after a crash it is started again (Node: 1.5 s).
    pub restart_delay: Duration,
    /// Connect timeout for /health.
    pub connect: Duration,
}

impl Setup {
    pub fn new(facts: Facts, parent_env: Env) -> Self {
        Setup { facts, parent_env, poll: Duration::from_millis(500), restart_delay: Duration::from_millis(1500), connect: Duration::from_secs(2) }
    }
}

/// One load asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Opts {
    pub ctx: Option<u64>,
    pub cpu: bool,
    /// Serve vectors (llama-server --embedding) instead of chat: the knowledge library's meaning search.
    pub embed: bool,
}

/// What the engine is doing, for status pages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// "stopped", "loading", "ready"
    pub state: String,
    pub model: Option<String>,
    pub ctx: Option<u64>,
    pub cpu: bool,
    pub port: u16,
    pub pid: Option<u32>,
    pub args: Vec<String>,
    /// Crashes of the current brain in the last ten minutes.
    pub crashes: usize,
    /// How far the weights have loaded (0-100), from the engine's own output.
    pub progress: Option<u8>,
}

/// One brain in memory, as Node's loaded() lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub name: String,
    pub size: u64,
    pub ctx: u64,
    pub uses_card: bool,
}

impl Loaded {
    /// Node's shape: { name, own, size, vram, split, usesCard, ctx }. The card's share per process (nvidia-smi) is not
    /// read here, so vram is 0 and split false, as in Node when nvidia-smi can't say.
    pub fn json(&self) -> Value {
        json!({ "name": self.name, "own": false, "size": self.size, "vram": 0, "split": false, "usesCard": self.uses_card, "ctx": self.ctx })
    }
}

struct Run {
    child: Child,
    gen: u64,
}

#[derive(Default)]
struct State {
    run: Option<Run>,
    gen: u64,
    current: Option<String>,
    opts: Opts,
    cfg: Value,
    loaded_ok: bool,
    starting: bool,
    port: u16,
    args: Vec<String>,
    mem: Memory,
    crashes: BTreeMap<String, Vec<Instant>>,
    notes: Vec<String>,
    load_times: BTreeMap<String, f64>,
    times_read: bool,
    progress: Option<u8>,
    /// Calls running on the engine now (a reply in flight); a crash then is left to the reply to load again.
    active: u32,
    /// The memory ladder (memory_ladder.rs): new replies wait while memory is out, background work pauses, and the
    /// chat's length the app last told it (for fitting the context).
    memory_paused: bool,
    background_paused: bool,
    chat_tokens: u64,
}

/// The engine: one llama-server and what it holds.
#[derive(Clone)]
pub struct Engine {
    st: Arc<Mutex<State>>,
    setup: Arc<Mutex<Setup>>,
    tail: Arc<Mutex<(String, String)>>,
    stop_load: Arc<AtomicBool>,
    /// "-beside" for the second server beside the main one (llamacpp.js role BESIDE), "" for the main one. It names
    /// the engine's own files and picks its port.
    tag: &'static str,
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Whether nothing listens on this port of this computer's own address (engine-care.js portFree).
pub fn port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// The port to start on: the usual one when it's free, else one of a few spare ones (every third, so the second
/// server's, the memory search's and hearing's ports beside it stay clear). None: none free.
pub fn pick_port(base: u16, avoid: &[u16], free: &dyn Fn(u16) -> bool) -> Option<u16> {
    if free(base) {
        return Some(base);
    }
    (1..=6u16).map(|k| base.saturating_add(7 + k * 3)).find(|p| !avoid.contains(p) && free(*p))
}

/// GET /health on the engine: Some(status) when it answered, None when nothing answered. Connect timeout only; the
/// read waits for an answer that has started, with a generous idle limit so a wedged socket can't hold a caller forever.
pub fn health(port: u16, connect: Duration) -> Option<u16> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, connect).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    s.write_all(format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut buf = [0u8; 64];
    let mut got = Vec::new();
    while !got.windows(2).any(|w| w == b"\r\n") {
        let n = s.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        got.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&got).split_whitespace().nth(1)?.parse().ok()
}

/// hang-guard.js loadDots: a reader for the engine's load progress ("load_progress: text_model N", or llama.cpp's dots).
#[derive(Default)]
pub struct Dots {
    n: u32,
    told: i32,
    started: bool,
    /// The end of the last piece when it stopped inside a progress line ("load_progress: text_mo", or the whole key
    /// with its number still to come). A program can write one line in several pieces (Rust's eprintln does, and on
    /// Windows a pipe hands each piece over on its own), so the next piece is read after it.
    carry: String,
}
impl Dots {
    pub fn feed(&mut self, d: &str) -> Option<u8> {
        if !self.started {
            self.started = true;
            self.told = -1;
        }
        let mut at: i64 = -1;
        let key = "load_progress: text_model ";
        let joined = std::mem::take(&mut self.carry) + d;
        // Keep a progress line that this piece cut off, to read with the next one.
        if let Some(i) = joined.rfind(key).filter(|i| joined[i + key.len()..].is_empty()) {
            self.carry = joined[i..].to_string();
        } else if let Some(k) = (1..key.len()).rev().find(|k| joined.ends_with(&key[..*k])) {
            self.carry = key[..k].to_string();
        }
        let mut rest = joined.as_str();
        while let Some(i) = rest.find(key) {
            let tail = &rest[i + key.len()..];
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            let after = tail[digits.len()..].chars().next();
            if (1..=3).contains(&digits.len()) && after.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_')) {
                at = digits.parse::<i64>().unwrap_or(0).min(100);
            }
            rest = &tail[digits.len().max(1).min(tail.len())..];
        }
        if at >= 0 {
            self.n = self.n.max(at as u32);
        } else {
            let mut got = 0u32;
            if !d.is_empty() && d.chars().all(|c| c == '.' || c == '\r' || c == '\n') {
                got = d.chars().filter(|c| *c == '.').count() as u32;
            } else {
                let c: Vec<char> = d.chars().collect();
                let mut i = 0;
                while i < c.len() {
                    if c[i] == '.' && (i == 0 || !(c[i - 1].is_alphanumeric() || c[i - 1] == '_' || c[i - 1] == '.')) {
                        let mut j = i;
                        while j < c.len() && c[j] == '.' {
                            j += 1;
                        }
                        let next_ok = j >= c.len() || !(c[j].is_alphanumeric() || c[j] == '_');
                        if j - i >= 5 && next_ok {
                            got += (j - i) as u32;
                        }
                        i = j;
                    } else {
                        i += 1;
                    }
                }
            }
            if got == 0 {
                return None;
            }
            self.n = (self.n + got).min(100);
        }
        if self.told < 0 || self.n as i32 - self.told >= 2 || (self.n == 100 && self.told < 100) {
            self.told = self.n as i32;
            return Some(self.n as u8);
        }
        None
    }
}

#[cfg(unix)]
fn term(pid: u32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SIGTERM, as Node's child.kill() sends: the engine shuts down cleanly.
    unsafe {
        kill(pid as i32, 15);
    }
}
#[cfg(not(unix))]
fn term(_pid: u32) {}

/// Stops a child: asked politely first (SIGTERM), then made to after `grace`.
fn stop_child(mut c: Child, grace: Duration) {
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

/// The keys a Windows program needs to start at all, whatever environment it is given: without SystemRoot, Winsock
/// can't load in the child (error 10106), so llama-server could never listen. Node always passes its whole
/// environment, so these are always there in Bob. Elsewhere none are needed.
pub const WINDOWS_KEYS: [&str; 8] = ["SystemRoot", "windir", "SystemDrive", "TEMP", "TMP", "USERPROFILE", "APPDATA", "LOCALAPPDATA"];

/// The WINDOWS_KEYS this computer has, on Windows only (empty elsewhere), read through `get`.
pub fn system_keys(get: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    if !cfg!(windows) {
        return Vec::new();
    }
    WINDOWS_KEYS.iter().filter_map(|k| get(k).map(|v| (k.to_string(), v))).collect()
}

/// A llama-server left over from a crash holds the port: its pid file names it, and it is stopped when that process
/// is really a llama-server (its command line says so).
// Only Linux can tell a llama-server from its pid here, so elsewhere the early return is the last line.
#[cfg_attr(not(target_os = "linux"), allow(clippy::needless_return))]
fn stop_leftover(pid_file: &Path) {
    let Ok(t) = std::fs::read_to_string(pid_file) else { return };
    let _ = std::fs::remove_file(pid_file);
    let Ok(pid) = t.trim().parse::<u32>() else { return };
    if pid == 0 || pid == std::process::id() {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if String::from_utf8_lossy(&cmd).to_lowercase().contains("llama-server") {
            term(pid);
            std::thread::sleep(Duration::from_millis(800));
        }
    }
}

impl Engine {
    pub fn new(setup: Setup) -> Self {
        Engine { st: Arc::new(Mutex::new(State::default())), setup: Arc::new(Mutex::new(setup)), tail: Arc::new(Mutex::new((String::new(), String::new()))), stop_load: Arc::new(AtomicBool::new(false)), tag: "" }
    }

    /// The second server beside the main one (llamacpp.js besideServer, 1.5.51): its own port (besidePort, else the
    /// main port plus one), its own pid, arguments and load-times files, and half the processor's cores. It never
    /// shares the main engine's files, so starting it leaves the main brain alone.
    pub fn beside(setup: Setup) -> Self {
        let mut e = Engine::new(setup);
        e.tag = "-beside";
        e
    }

    /// The embedding server for the knowledge library's meaning search: its own port (embedPort, else the main port
    /// plus two) and files, beside the main brain, so loading it never unloads the brain.
    pub fn embed(setup: Setup) -> Self {
        let mut e = Engine::new(setup);
        e.tag = "-embed";
        e
    }

    pub fn is_beside(&self) -> bool {
        !self.tag.is_empty()
    }

    pub fn set_setup(&self, s: Setup) {
        *self.setup.lock().unwrap() = s;
    }

    /// What the engine remembers between loads (Node's LlamaCpp fields the builder reads).
    pub fn memory(&self) -> Memory {
        self.st.lock().unwrap().mem.clone()
    }
    pub fn set_memory(&self, m: Memory) {
        self.st.lock().unwrap().mem = m;
    }

    /// One-line notes for the chat, taken once (crash holds and the like).
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut self.st.lock().unwrap().notes)
    }

    /// The engine's last words (the end of its output).
    pub fn last_words(&self) -> String {
        self.tail.lock().unwrap().0.clone()
    }

    /// A reply starts or ends on the engine (Node's active count).
    /// The memory ladder's bottom rung: new replies wait until memory frees up (the engine is never stopped for it).
    pub fn memory_paused(&self) -> bool {
        self.st.lock().unwrap().memory_paused
    }
    /// The memory ladder's first rung: Lightsmith's own background work (downloads, warm-ups) waits.
    pub fn background_paused(&self) -> bool {
        self.st.lock().unwrap().background_paused
    }
    /// The chat's length in tokens, so the memory ladder can fit the context to it.
    pub fn set_chat_tokens(&self, n: u64) {
        self.st.lock().unwrap().chat_tokens = n;
    }

    pub fn busy(&self, on: bool) {
        let mut s = self.st.lock().unwrap();
        if on {
            s.active += 1;
        } else {
            s.active = s.active.saturating_sub(1);
        }
    }

    /// Stop pressed while a brain loads: the load ends.
    pub fn stop_load(&self) -> bool {
        let loading = self.st.lock().unwrap().starting;
        if loading {
            self.stop_load.store(true, Ordering::SeqCst);
        }
        loading
    }

    pub fn report(&self) -> Report {
        let mut s = self.st.lock().unwrap();
        let alive = match s.run.as_mut() {
            Some(r) => matches!(r.child.try_wait(), Ok(None)),
            None => false,
        };
        let model = s.current.clone();
        let crashes = model.as_ref().map(|m| recent(&mut s.crashes, m)).unwrap_or(0);
        Report {
            state: if s.starting { "loading" } else if alive && s.loaded_ok { "ready" } else { "stopped" }.into(),
            model: if alive || s.starting { model } else { None },
            ctx: s.opts.ctx,
            cpu: s.opts.cpu,
            port: s.port,
            pid: s.run.as_ref().map(|r| r.child.id()),
            args: s.args.clone(),
            crashes,
            progress: s.progress,
        }
    }

    /// The brains in memory now (Node's loaded()).
    pub fn loaded(&self) -> Vec<Loaded> {
        let mut s = self.st.lock().unwrap();
        let alive = s.run.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
        let (Some(name), true) = (s.current.clone(), alive) else { return vec![] };
        let size = args::resolve(&s.cfg, &name).ok().and_then(|f| std::fs::metadata(f.gguf).ok()).map(|m| m.len()).unwrap_or(0);
        let ctx = s.opts.ctx.filter(|c| *c > 0).or_else(|| Some(num(s.cfg["llamacpp"].get("ctx"))).filter(|c| c.is_finite() && *c > 0.0).map(|c| c as u64)).unwrap_or(DEFAULT_CTX);
        vec![Loaded { name, size, ctx, uses_card: !s.opts.cpu }]
    }

    /// The brain the engine holds and the chat memory it was loaded with, when one was asked for (llamacpp.js current
    /// and currentCtx; a request sends that memory as max_tokens).
    pub fn current(&self) -> Option<(String, Option<u64>)> {
        let mut s = self.st.lock().unwrap();
        let alive = s.run.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
        let name = s.current.clone().filter(|_| alive)?;
        Some((name, s.opts.ctx.filter(|c| *c > 0)))
    }

    /// Whether this brain is loaded the way asked and its engine answers /health (isLoaded, 219).
    pub fn is_loaded(&self, model: &str, o: &Opts) -> bool {
        let port = {
            let mut s = self.st.lock().unwrap();
            let alive = s.run.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
            let same = s.current.as_deref() == Some(model) && (o.ctx.is_none() || s.opts.ctx == o.ctx) && s.opts.cpu == o.cpu && alive;
            if !same {
                return false;
            }
            s.port
        };
        health(port, self.setup.lock().unwrap().connect) == Some(200)
    }

    /// How long a brain usually takes to load, in seconds (estimateLoad): its last load, else a guess from its size.
    pub fn estimate_load(&self, cfg: &Value, model: &str) -> u64 {
        self.read_times(cfg);
        if let Some(t) = self.st.lock().unwrap().load_times.get(model).filter(|t| **t != 0.0) {
            return t.round() as u64;
        }
        match args::resolve(cfg, model).ok().and_then(|f| std::fs::metadata(f.gguf).ok()) {
            Some(m) => 5u64.max(((m.len() as f64 / 1e9) * 0.9).round() as u64),
            None => 15,
        }
    }

    fn times_file(&self, cfg: &Value) -> PathBuf {
        super::extras::data_dir(cfg).join(format!("load-times-llamacpp{}.json", self.tag))
    }
    fn read_times(&self, cfg: &Value) {
        let mut s = self.st.lock().unwrap();
        if s.times_read {
            return;
        }
        s.times_read = true;
        if let Some(Value::Object(m)) = crate::home::read_json(&self.times_file(cfg)) {
            s.load_times = m.into_iter().filter_map(|(k, v)| v.as_f64().map(|f| (k, f))).collect();
        }
    }

    /// Loads a brain: the engine is started with its command line and waited for until /health says it is in.
    /// Returns the seconds it took.
    pub fn start(&self, cfg: &Value, model: &str, o: &Opts) -> Result<f64, String> {
        let shared = super::js::is_true(&cfg["sharedGraphics"]) && !o.cpu && !self.is_beside();
        if shared {
            self.read_apu_fit(cfg);
        }
        // Built-in graphics (apuMaxCtx): a brain that ran out of memory on the processor alone loads with the smaller
        // chat memory it was stepped down to.
        let asked = o.ctx.filter(|c| *c > 0).unwrap_or_else(|| match num(cfg["llamacpp"].get("ctx")) {
            c if c.is_finite() && c > 0.0 => c as u64,
            _ => args::DEFAULT_CTX,
        });
        let most = if super::js::is_true(&cfg["sharedGraphics"]) { self.memory().apu_fit.get(model).map_or(0, |r| r.max_ctx) } else { 0 };
        let o = &Opts { ctx: if most > 0 && asked > most { Some(most) } else { o.ctx }, ..o.clone() };
        let mut got = self.start_once(cfg, model, o);
        // Nov 12 (apu-fit.js): on built-in graphics, a load that ran out of memory puts less on the graphics (half,
        // then the processor alone) at the chat memory asked for, remembered for this brain; twice at most.
        for _ in 0..2 {
            let Err(e) = &got else { break };
            if !shared || e == "Stopped." || !super::apu_fit::memory_failure(&format!("{}\n{e}", self.tail.lock().unwrap().1)) {
                break;
            }
            let why = if e.is_empty() { "out of memory while loading".to_string() } else { e.chars().take(120).collect() };
            if self.apu_step_down(cfg, model, o.ctx.unwrap_or(asked), &why, true).is_none() {
                break;
            }
            got = self.start_once(cfg, model, o);
        }
        got
    }

    /// The built-in graphics records (engine-care.json apuFit), read once.
    fn read_apu_fit(&self, cfg: &Value) {
        let mut m = self.memory();
        if m.apu_fit.is_empty() {
            m.apu_fit = super::apu_fit::load(&super::extras::data_dir(cfg));
            if !m.apu_fit.is_empty() {
                self.set_memory(m);
            }
        }
    }

    /// llamacpp.js apuStepDown: ran out of memory on built-in graphics, so the next load of this brain uses less (half
    /// the graphics room, then the processor alone, then half the chat memory), kept in engine-care.json and said in
    /// the chat once. share_only: only the graphics share may change (a load retried at the chat memory asked for).
    pub fn apu_step_down(&self, cfg: &Value, model: &str, ctx: u64, why: &str, share_only: bool) -> Option<super::apu_fit::Step> {
        use super::apu_fit::{self as apu, Rec, Step};
        if !super::js::is_true(&cfg["sharedGraphics"]) || model.is_empty() || self.is_beside() {
            return None;
        }
        self.read_apu_fit(cfg);
        let mut m = self.memory();
        let rec = m.apu_fit.get(model).copied().unwrap_or(Rec { share: 1.0, max_ctx: 0 });
        // On the processor already: asked for, placed by hand, or put there by the last placement (-ngl 0).
        let (cpu_now, last_cpu) = {
            let s = self.st.lock().unwrap();
            (s.opts.cpu, s.args.windows(2).any(|w| w[0] == "-ngl" && w[1] == "0"))
        };
        let placed_cpu = cpu_now || last_cpu || args::hand_placed(cfg, model);
        let c = if rec.max_ctx > 0 { ctx.min(rec.max_ctx) } else { ctx };
        let step = apu::next_step(if placed_cpu { 0.0 } else { rec.share }, c, placed_cpu)?;
        if share_only && !matches!(step, Step::Share(_)) {
            return None;
        }
        let next = match step {
            Step::Share(s) => Rec { share: s, ..rec },
            Step::Ctx(c) => Rec { share: 0.0, max_ctx: c },
        };
        m.apu_fit.insert(model.to_string(), next);
        let at: String = crate::js::iso_time(now_ms() as f64).chars().take(16).collect::<String>().replace('T', " ");
        apu::save(&super::extras::data_dir(cfg), model, next, &at, why);
        self.set_memory(m);
        let line = format!("{model} ran out of memory on built-in graphics, so it loads {} from now on.", apu::step_words(step));
        let mut s = self.st.lock().unwrap();
        if !s.notes.contains(&line) {
            s.notes.push(line);
        }
        Some(step)
    }

    fn start_once(&self, cfg: &Value, model: &str, o: &Opts) -> Result<f64, String> {
        let t0 = Instant::now();
        let setup = self.setup.lock().unwrap().clone();
        let exe = args::exe_path(cfg, &setup.facts.platform);
        let lc = &cfg["llamacpp"];
        let base = match num(lc.get("port")) {
            p if p.is_finite() && p > 0.0 && p < 65536.0 => p as u16,
            _ => 8091,
        };
        let mut mem = self.memory();
        if mem.fit_room.is_empty() {
            mem.fit_room = load_fit_room(&super::extras::data_dir(cfg));
            if !mem.fit_room.is_empty() {
                self.set_memory(mem.clone());
            }
        }
        if self.is_beside() {
            mem.beside_threads = Some(args::beside_threads(setup.facts.cpus, &setup.facts.cpu_model));
        }
        let mut built: Built = args::build_args(cfg, model, o.ctx, o.cpu, None, base, &exe, &setup.facts, &mem)?;
        if o.embed && !built.args.iter().any(|a| a == "--embedding") {
            built.args.push("--embedding".into());
        }
        self.read_times(cfg);
        self.stop();
        let data = super::extras::data_dir(cfg);
        let pid_file = data.join(format!("llama-server{}.pid", self.tag));
        stop_leftover(&pid_file);
        let port_of = |k: &str, d: u16| match num(lc.get(k)) {
            p if p.is_finite() && p > 0.0 && p < 65536.0 => p as u16,
            _ => d,
        };
        // The second server starts from besidePort (else the main port plus one) and avoids nothing (Node's role check).
        let base = match self.tag {
            "-embed" => port_of("embedPort", base.saturating_add(2)),
            "" => base,
            _ => port_of("besidePort", base.saturating_add(1)),
        };
        let avoid: Vec<u16> = if self.is_beside() { vec![] } else { vec![port_of("besidePort", base.saturating_add(1)), port_of("embedPort", base.saturating_add(2)), port_of("hearPort", base.saturating_add(3))] };
        let port = pick_port(base, &avoid, &port_free).ok_or_else(|| format!("Something else is using port {base} and the spare ones after it, so my engine can't start. Restarting the PC frees them."))?;
        if let Some(i) = built.args.iter().position(|a| a == "--port") {
            if i + 1 < built.args.len() {
                built.args[i + 1] = port.to_string();
            }
        }
        let env = args::start_env(cfg, model, o.ctx, &built, None, &setup.parent_env, &exe, &setup.facts);
        let line = std::iter::once(exe.to_string_lossy().into_owned()).chain(built.args.iter().cloned()).map(|a| if a.chars().any(char::is_whitespace) { format!("\"{a}\"") } else { a }).collect::<Vec<_>>().join(" ");
        let _ = std::fs::create_dir_all(&data);
        let _ = std::fs::write(data.join(format!("llama-server{}-args.txt", self.tag)), format!("{line}\n"));
        if let Some(i) = built.args.iter().position(|a| a == "--slot-save-path") {
            if let Some(d) = built.args.get(i + 1) {
                let _ = std::fs::create_dir_all(d);
            }
        }
        let mut cmd = Command::new(&exe);
        cmd.args(&built.args).env_clear().envs(system_keys(&|k| std::env::var(k).ok())).envs(&setup.parent_env).envs(&env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as Node's windowsHide
        }
        let mut child = cmd.spawn().map_err(|e| format!("Couldn't start llama-server ({e}). Check llamacpp.exe in config.json."))?;
        let _ = std::fs::write(&pid_file, child.id().to_string());
        *self.tail.lock().unwrap() = (String::new(), String::new());
        self.stop_load.store(false, Ordering::SeqCst);
        let gen = {
            let mut s = self.st.lock().unwrap();
            s.gen += 1;
            s.current = Some(model.to_string());
            s.opts = o.clone();
            s.cfg = cfg.clone();
            s.loaded_ok = false;
            s.starting = true;
            s.port = port;
            s.args = built.args.clone();
            s.progress = None;
            s.gen
        };
        let dots = Arc::new(Mutex::new(Dots::default()));
        for out in [child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>), child.stderr.take().map(|e| Box::new(e) as Box<dyn Read + Send>)].into_iter().flatten() {
            let (tail, st, dots) = (self.tail.clone(), self.st.clone(), dots.clone());
            std::thread::spawn(move || pump(out, tail, st, dots, gen));
        }
        self.st.lock().unwrap().run = Some(Run { child, gen });
        let wait = setup_wait(lc);
        let got = self.wait_ready(gen, port, wait, &setup);
        let mut s = self.st.lock().unwrap();
        s.starting = false;
        match got {
            Ok(()) => {
                s.loaded_ok = true;
                let secs = t0.elapsed().as_secs_f64();
                s.load_times.insert(model.to_string(), secs);
                let times: serde_json::Map<String, Value> = s.load_times.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                let _ = std::fs::write(self.times_file(cfg), serde_json::to_string_pretty(&Value::Object(times)).unwrap_or_default());
                drop(s);
                // Lightsmith (Dec 17): the engine says when the card spilled into shared memory as it loaded (slow
                // from then on). The fit is then told to leave that much more room, remembered for this brain, and
                // the brain loads once more. Bob's GUPPI calibrate does the same (fitTargetMiB + short + 256).
                let spilled = spill_mib(&self.tail.lock().unwrap().1);
                if spilled > 0 && super::extras::has(&built.args, "--fit") {
                    let mut m = self.memory();
                    let known = m.fit_room.get(model).copied();
                    let used_room = built.args.iter().position(|a| a == "--fit-target").and_then(|i| built.args.get(i + 1)).and_then(|v| v.parse::<u64>().ok());
                    if known == Some(0) {
                        // More room was tried before and didn't help: load as it is.
                    } else if known.is_some() && used_room == known {
                        // npc, Dec 17: engine 0324 keeps its first plan whatever room it is told to leave, so the same
                        // spill comes back. One try is enough: it is remembered as no help, and later loads skip it.
                        m.fit_room.insert(model.to_string(), 0);
                        save_fit_room(&data, &m.fit_room);
                        self.set_memory(m);
                        self.st.lock().unwrap().notes.push(format!("{model} spills {spilled} MiB past the graphics card's memory into shared memory, even with more room left free. Replies can be slower until a newer engine fits it."));
                    } else {
                        let room = used_room.unwrap_or(FIT_DEFAULT_MIB) + spilled + ROOM_EXTRA_MIB;
                        if room <= FIT_ROOM_MAX {
                            m.fit_room.insert(model.to_string(), room);
                            save_fit_room(&data, &m.fit_room);
                            self.set_memory(m);
                            self.st.lock().unwrap().notes.push(format!("{model} spilled {spilled} MiB past the graphics card's memory, so it was loaded again leaving {room} MiB free."));
                            return self.start(cfg, model, o).map(|more| secs + more);
                        }
                    }
                }
                self.watch(gen, data.clone());
                if super::extras::memory_ladder_on(cfg) {
                    let mask = env.get("LLAMA_KQ_MASK_BUILD").is_some_and(|v| v == "1") || setup.parent_env.get("LLAMA_KQ_MASK_BUILD").is_some_and(|v| v == "1");
                    self.memory_ladder(gen, port, &built.args, mask, data.join("conductor"));
                }
                Ok(secs)
            }
            Err(e) => {
                let run = s.run.take();
                s.current = None;
                drop(s);
                if let Some(r) = run {
                    stop_child(r.child, Duration::from_secs(5));
                }
                let full = self.tail.lock().unwrap().1.clone();
                let ts = now_ms();
                let _ = std::fs::write(data.join(format!("llama-server{}-load-failed.txt", self.tag)), format!("{ts} {model}: {e}\n{line}\n\n{full}"));
                Err(e)
            }
        }
    }

    fn wait_ready(&self, gen: u64, port: u16, no_answer: Duration, setup: &Setup) -> Result<(), String> {
        let model = self.st.lock().unwrap().current.clone().unwrap_or_default();
        let mut quiet_since = Instant::now();
        loop {
            if self.stop_load.swap(false, Ordering::SeqCst) {
                return Err("Stopped.".into());
            }
            {
                let mut s = self.st.lock().unwrap();
                if s.gen != gen {
                    return Err("Stopped.".into());
                }
                if let Some(r) = s.run.as_mut() {
                    if let Ok(Some(code)) = r.child.try_wait() {
                        drop(s);
                        std::thread::sleep(Duration::from_millis(50)); // let its last words arrive
                        let tail = self.last_words();
                        let tail: String = tail.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
                        return Err(format!("llama-server stopped while loading {model} (code {}). Last output: {tail}", code.code().map(|c| c.to_string()).unwrap_or_else(|| "null".into())));
                    }
                }
            }
            match health(port, setup.connect) {
                Some(200) => return Ok(()),
                Some(_) => quiet_since = Instant::now(), // it answers: still loading
                None if quiet_since.elapsed() >= no_answer => return Err(format!("{model} took too long to load.")),
                None => {}
            }
            std::thread::sleep(setup.poll);
        }
    }

    /// 218: the engine stopping by itself after the brain loaded. Watched from a thread; a crash is counted, and the
    /// brain is started again after a short wait unless three crashes in ten minutes have used up the budget or a reply
    /// was running (that reply loads it again itself).
    fn watch(&self, gen: u64, data: std::path::PathBuf) {
        let me = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100));
            let mut s = me.st.lock().unwrap();
            let Some(r) = s.run.as_mut().filter(|r| r.gen == gen) else { return };
            let Ok(Some(code)) = r.child.try_wait() else { continue };
            s.run = None;
            let model = s.current.clone().unwrap_or_default();
            // A crash after a good load leaves the engine's last output, like a failed load does.
            let full = me.tail.lock().unwrap().1.clone();
            let _ = std::fs::write(data.join(format!("llama-server{}-crashed.txt", me.tag)), format!("{} {model}: engine exited ({code})\n{}\n\n{full}", now_ms(), s.args.join(" ")));
            let n = {
                let list = s.crashes.entry(model.clone()).or_default();
                list.push(Instant::now());
                recent(&mut s.crashes, &model)
            };
            if n >= CRASH_LIMIT {
                let line = format!("My engine crashed {n} times in 10 minutes running the {model} brain, so I've stopped restarting it for now. I'll try it again in about {} min. A smaller brain or a shorter chat memory usually helps if it keeps happening.", me.crash_wait_mins(&mut s, &model));
                if !s.notes.contains(&line) {
                    s.notes.push(line);
                }
                if s.notes.len() > 5 {
                    s.notes.remove(0);
                }
                return;
            }
            if s.active > 0 {
                return;
            }
            let (cfg, opts) = (s.cfg.clone(), s.opts.clone());
            drop(s);
            // Nov 12: on built-in graphics, a crash that ran out of memory loads it with less from now on.
            if super::apu_fit::memory_failure(&full) {
                let ctx = opts.ctx.unwrap_or(args::DEFAULT_CTX);
                me.apu_step_down(&cfg, &model, ctx, "out of memory", false);
            }
            let delay = me.setup.lock().unwrap().restart_delay;
            std::thread::sleep(delay);
            {
                let mut s = me.st.lock().unwrap();
                let running = s.run.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
                if running || s.current.as_deref() != Some(model.as_str()) || s.starting || s.gen != gen {
                    return;
                }
            }
            let _ = me.start(&cfg, &model, &opts);
            return;
        });
    }

    /// The conductor's memory ladder for this run of the engine: once a second free RAM is read; when it runs low the
    /// engine gives memory back rung by rung (POST /context, brain kept), and takes it back once memory is free again.
    /// Every move goes to conductor/memory-ladder.jsonl with what it freed. The engine is never stopped here.
    fn memory_ladder(&self, gen: u64, port: u16, args: &[String], mask: bool, log_dir: PathBuf) {
        use super::memory_ladder as ml;
        let me = self.clone();
        let loaded = ml::Loaded::from_args(args, mask);
        std::thread::spawn(move || {
            let total = crate::config::total_ram_now().map(|b| b as f64 / 1048576.0).unwrap_or(0.0);
            if total <= 0.0 {
                return; // RAM can't be read here: no ladder
            }
            let mut ladder = ml::Ladder::new(ml::Limits::for_total(total), loaded);
            loop {
                std::thread::sleep(Duration::from_secs(1));
                {
                    let mut s = me.st.lock().unwrap();
                    if s.gen != gen || s.run.is_none() {
                        s.memory_paused = false; // nothing stays held back once this run of the engine is gone
                        s.background_paused = false;
                        return;
                    }
                    ladder.chat_tokens = s.chat_tokens;
                }
                let Some(free) = ml::free_mib() else { continue };
                let now = Instant::now();
                let Some(a) = ladder.tick(now, free) else { continue };
                let (ok, answer) = match &a {
                    ml::Action::Engine { body, .. } => ml::post_context(port, body),
                    ml::Action::PauseBackground(on) => {
                        me.st.lock().unwrap().background_paused = *on;
                        (true, Value::Null)
                    }
                    ml::Action::PauseReplies(on) => {
                        let mut s = me.st.lock().unwrap();
                        s.memory_paused = *on;
                        if *on {
                            s.notes.push(ml::pause_line(free));
                            if s.notes.len() > 5 {
                                s.notes.remove(0);
                            }
                        }
                        (true, Value::Null)
                    }
                };
                ladder.done(Instant::now(), &a, ok);
                let after = ml::free_mib().unwrap_or(-1.0);
                let line = ml::log_line(now_ms(), free, &a, ok, &answer, after);
                let _ = std::fs::create_dir_all(&log_dir);
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join("memory-ladder.jsonl")) {
                    use std::io::Write as _;
                    let _ = writeln!(f, "{line}");
                }
            }
        });
    }

    fn crash_wait_mins(&self, s: &mut State, model: &str) -> u64 {
        let first = s.crashes.get(model).and_then(|l| l.first().copied());
        let left = first.map(|f| CRASH_WINDOW.saturating_sub(f.elapsed())).unwrap_or_default();
        (left.as_secs().div_ceil(60)).max(1)
    }

    /// Stops the engine (stopServer): asked to stop, and made to after five seconds.
    pub fn stop(&self) {
        let run = {
            let mut s = self.st.lock().unwrap();
            s.current = None;
            s.loaded_ok = false;
            s.gen += 1;
            s.run.take()
        };
        if let Some(r) = run {
            stop_child(r.child, Duration::from_secs(5));
        }
    }
}

fn recent(c: &mut BTreeMap<String, Vec<Instant>>, model: &str) -> usize {
    let l = c.entry(model.to_string()).or_default();
    l.retain(|t| t.elapsed() < CRASH_WINDOW);
    l.len()
}

fn setup_wait(lc: &Value) -> Duration {
    let s = num(lc.get("loadTimeoutSeconds"));
    Duration::from_secs_f64(if truthy(&lc["loadTimeoutSeconds"]) && s.is_finite() && s > 0.0 { s } else { 300.0 })
}

/// llama.cpp's own --fit-target, and the extra room on top of what was short (guppi-calibrate.js).
const FIT_DEFAULT_MIB: u64 = 1024;
const ROOM_EXTRA_MIB: u64 = 256;
/// Past this the room would take most of a small card; the spill is left as it is (and the note in the log stays).
const FIT_ROOM_MAX: u64 = 6144;

/// The most the engine says the card spilled into shared memory while loading ("spilled 628 MiB into shared
/// memory"), or 0.
pub fn spill_mib(log: &str) -> u64 {
    let re = regex::Regex::new(r"spilled (\d+) MiB into shared memory").unwrap();
    re.captures_iter(log).filter_map(|c| c[1].parse::<u64>().ok()).max().unwrap_or(0)
}

fn fit_room_file(data: &std::path::Path) -> std::path::PathBuf {
    data.join("engine-fit-room.json")
}

pub fn load_fit_room(data: &std::path::Path) -> std::collections::BTreeMap<String, u64> {
    std::fs::read_to_string(fit_room_file(data)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_fit_room(data: &std::path::Path, m: &std::collections::BTreeMap<String, u64>) {
    let _ = std::fs::create_dir_all(data);
    let _ = std::fs::write(fit_room_file(data), serde_json::to_string_pretty(m).unwrap_or_default());
}

fn pump(mut out: Box<dyn Read + Send>, tail: Arc<Mutex<(String, String)>>, st: Arc<Mutex<State>>, dots: Arc<Mutex<Dots>>, gen: u64) {
    let mut buf = [0u8; 8192];
    while let Ok(n) = out.read(&mut buf) {
        if n == 0 {
            return;
        }
        let d = String::from_utf8_lossy(&buf[..n]).into_owned();
        {
            let mut t = tail.lock().unwrap();
            t.0.push_str(&d);
            if t.0.len() > TAIL {
                let cut = t.0.len() - TAIL;
                let cut = (cut..t.0.len()).find(|i| t.0.is_char_boundary(*i)).unwrap_or(t.0.len());
                t.0.drain(..cut);
            }
            if t.1.len() < FULL {
                t.1.push_str(&d);
            }
        }
        let pct = dots.lock().unwrap().feed(&d);
        if let Some(p) = pct {
            let mut s = st.lock().unwrap();
            // Lamplight's own "load_progress:" lines are kept even when they are read just after /health said 200:
            // on Windows a pipe can hand over the lines a moment after the engine wrote them. Dots alone only count
            // while loading, as other output can hold dots too.
            if s.gen == gen && (!s.loaded_ok || d.contains("load_progress: ")) {
                s.progress = Some(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_windows_engine_always_gets_the_keys_winsock_needs() {
        let got = system_keys(&|k| (k == "SystemRoot").then(|| "C:\\Windows".to_string()));
        if cfg!(windows) {
            assert_eq!(got, vec![("SystemRoot".to_string(), "C:\\Windows".to_string())]);
        } else {
            assert!(got.is_empty());
        }
    }

    use super::*;

    #[test]
    fn spare_ports_skip_the_neighbours() {
        assert_eq!(pick_port(8091, &[], &|_| true), Some(8091));
        assert_eq!(pick_port(8091, &[8101], &|p| p != 8091), Some(8104));
        assert_eq!(pick_port(8091, &[], &|_| false), None);
    }

    #[test]
    fn load_progress_reads_both_kinds() {
        let mut d = Dots::default();
        assert_eq!(d.feed("load_progress: text_model 10"), Some(10));
        assert_eq!(d.feed("load_progress: text_model 11"), None);
        assert_eq!(d.feed("load_progress: text_model 50"), Some(50));
        let mut d = Dots::default();
        assert_eq!(d.feed("....."), Some(5));
        assert_eq!(d.feed("model.gguf 1.5 ..."), None);
    }

    #[test]
    fn a_progress_line_written_in_pieces_still_counts() {
        let mut d = super::Dots::default();
        assert_eq!(d.feed("load_progress: text_model "), None);
        assert_eq!(d.feed("0"), Some(0));
        assert_eq!(d.feed("\n"), None);
        assert_eq!(d.feed("load_progr"), None);
        assert_eq!(d.feed("ess: text_model 40\n"), Some(40));
    }
}

#[cfg(test)]
mod spill_tests {
    #[test]
    fn the_largest_spill_the_engine_names_is_read() {
        let log = "x\nGUPPI: the card already spilled 628 MiB into shared memory as this context was made\nlater: spilled 712 MiB into shared memory\n";
        assert_eq!(super::spill_mib(log), 712);
        assert_eq!(super::spill_mib("all on the card"), 0);
    }
}
