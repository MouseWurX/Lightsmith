// The locked sandbox the tools Bob made and the tools from tool packs run in (selftools.js runSandboxed,
// sandboxHolds, netGuard; selftools-runner.mjs).
//
// A tool is plain JavaScript, run by Node with Node's permission switch on: it can read its own folder and the folders
// on its card, write its work folder and the folders on its card, and nothing else. It can't start programs, workers
// or add-ons. Its environment is empty (no keys, no PATH), it gets no input to wait on, a time limit, a memory cap,
// and it never runs as administrator. The internet: where this Node can switch it off (--allow-net), it's off unless
// the card said yes; otherwise the plain checks and the reviewer look for it, which isn't airtight, and Help says so.
//
// Difference from Bob: Bob ran his own program as Node (Electron with ELECTRON_RUN_AS_NODE). Lightsmith has no Node of
// its own, so the sandbox is the Node on the computer's PATH, version 20 or newer; with none, the probe says why and
// these tools stay off.

use crate::config::Machine;
use crate::js;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Bob's selftools-runner.mjs, as he ships it.
pub const RUNNER: &str = include_str!("../../data/selftools-runner.mjs");

/// The Node a tool runs on: the program, and the permission switch it takes (--permission from Node 22.13 and 23.5,
/// --experimental-permission before).
#[derive(Debug, Clone)]
pub struct NodeExe {
    pub exe: PathBuf,
    pub permission: &'static str,
    /// netGuard: this Node can switch the internet off for one program (--allow-net).
    pub net: bool,
}

/// What the probe found (sandboxHolds): { ok, net, at } or { ok: false, why, at }.
#[derive(Debug, Clone)]
pub struct Holds {
    pub ok: bool,
    pub net: bool,
    pub why: String,
}

fn node_name() -> &'static str {
    if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }
}

/// node on the PATH this program runs with. Split as this computer splits it (`;` on Windows), whatever `m` says it
/// is: the sandbox always starts a real Node here.
fn on_path(m: &Machine) -> Option<PathBuf> {
    let path = m.env("PATH").or_else(|| m.env("Path"))?;
    std::env::split_paths(path).map(|d| d.join(node_name())).find(|p| p.is_file())
}

/// The Node on the computer's PATH, its permission switch and whether it can switch the internet off.
pub fn node(m: &Machine) -> Result<NodeExe, String> {
    let exe = on_path(m).ok_or("Node.js isn't installed on this computer (Lightsmith runs these tools with it). Install it from nodejs.org")?;
    let out = quiet(Command::new(&exe).args(["-p", "process.versions.node + ' ' + process.allowedNodeEnvironmentFlags.has('--allow-net') + ' ' + process.allowedNodeEnvironmentFlags.has('--permission')"]), m)
        .output()
        .map_err(|e| format!("Node.js didn't start ({e})"))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut parts = said.split(' ');
    let version = parts.next().unwrap_or("");
    let net = parts.next() == Some("true");
    let stable = parts.next() == Some("true");
    let major: u32 = version.split('.').next().and_then(|v| v.parse().ok()).unwrap_or(0);
    if major < 20 {
        return Err(format!("the Node.js here is {}; these tools need version 20 or newer", if version.is_empty() { "unknown" } else { version }));
    }
    Ok(NodeExe { exe, permission: if stable { "--permission" } else { "--experimental-permission" }, net })
}

fn quiet<'a>(c: &'a mut Command, m: &Machine) -> &'a mut Command {
    c.env_clear();
    for k in ["SystemRoot", "windir", "SystemDrive"] {
        if let Some(v) = m.env.get(k) {
            c.env(k, v);
        }
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

/// What one run gave: { ok, out } or { ok: false, error, blocked }, with the last of its output and whether it ran out
/// of time.
#[derive(Debug, Clone, Default)]
pub struct Ran {
    pub ok: bool,
    pub out: String,
    pub error: String,
    pub blocked: bool,
    pub timed_out: bool,
    pub log: String,
}

/// One run's settings.
pub struct Job<'a> {
    pub dir: &'a Path,
    /// The code file inside dir ("tool.mjs" for a made tool; a pack names its own).
    pub file: &'a str,
    pub input: &'a Value,
    pub reads: &'a [String],
    pub writes: &'a [String],
    pub internet: bool,
    pub timeout_sec: u64,
}

/// runSandboxed. Never fails for the tool's own failure; Err only when the sandbox itself can't be set up.
pub fn run(m: &Machine, node: &NodeExe, runner_dir: &Path, job: &Job, stop: &AtomicBool) -> Ran {
    // Real paths only (a Mac's /var is a link to /private/var), and a tool may be handed either form.
    let real = |p: &Path| js::real(p);
    let both = |list: &[String]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in list {
            for x in [f.clone(), js::ps(&real(Path::new(f)))] {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        out
    };
    let dir = real(job.dir);
    let (reads, writes) = (both(job.reads), both(job.writes));
    let work = dir.join("work");
    let fail = |why: String| Ran { ok: false, error: why, ..Default::default() };
    if let Err(e) = std::fs::create_dir_all(&work) {
        return fail(format!("It couldn't start: {e}"));
    }
    let runner = runner_dir.join("selftools-runner.mjs");
    if std::fs::read_to_string(&runner).ok().as_deref() != Some(RUNNER) {
        let _ = std::fs::create_dir_all(runner_dir);
        if let Err(e) = std::fs::write(&runner, RUNNER) {
            return fail(format!("It couldn't start: {e}"));
        }
    }
    let runner = real(&runner);
    let id: String = super::live::random_bytes(4).iter().map(|b| format!("{b:02x}")).collect();
    let in_file = work.join(format!(".in-{id}.json"));
    let out_file = work.join(format!(".out-{id}.json"));
    let input = if job.input.is_null() { json!({}) } else { job.input.clone() };
    if let Err(e) = std::fs::write(&in_file, serde_json::to_string(&input).unwrap_or_default()) {
        return fail(format!("It couldn't start: {e}"));
    }
    let mut c = Command::new(&node.exe);
    c.arg(node.permission).arg(format!("--allow-fs-read={}", js::ps(&runner))).arg(format!("--allow-fs-read={}", js::ps(&dir)));
    for f in reads.iter().chain(writes.iter()) {
        c.arg(format!("--allow-fs-read={f}"));
    }
    c.arg(format!("--allow-fs-write={}", js::ps(&work)));
    for f in &writes {
        c.arg(format!("--allow-fs-write={f}"));
    }
    c.args(["--max-old-space-size=512", "--disable-proto=throw"]);
    if job.internet && node.net {
        c.arg("--allow-net");
    }
    let code_file = job.file.split('/').fold(dir.clone(), |p, part| p.join(part));
    c.arg(&runner).arg(&code_file).arg(&in_file).arg(&out_file).arg(if job.internet { "1" } else { "0" });
    quiet(&mut c, m).current_dir(&work);
    let w = js::ps(&work);
    for k in ["TEMP", "TMP", "TMPDIR", "HOME"] {
        c.env(k, &w);
    }
    c.env("NODE_OPTIONS", "").env("NODE_PATH", "");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let cleanup = || {
        let _ = std::fs::remove_file(&in_file);
    };
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            cleanup();
            return fail(format!("It couldn't start: {e}"));
        }
    };
    let log = std::sync::Arc::new(Mutex::new(String::new()));
    let keep = |r: Box<dyn Read + Send>| {
        let log = log.clone();
        std::thread::spawn(move || {
            let mut r = r;
            let mut buf = [0u8; 4096];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut l = log.lock().unwrap();
                l.push_str(&String::from_utf8_lossy(&buf[..n]));
                if l.len() > 40_000 {
                    let cut = l.len() - 20_000;
                    let cut = (cut..l.len()).find(|i| l.is_char_boundary(*i)).unwrap_or(cut);
                    l.drain(..cut);
                }
            }
        })
    };
    let t1 = keep(Box::new(child.stdout.take().expect("piped")));
    let t2 = keep(Box::new(child.stderr.take().expect("piped")));
    let started = Instant::now();
    let limit = Duration::from_secs(job.timeout_sec);
    let (mut timed_out, mut stopped) = (false, false);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(_) => break,
        }
        if stop.load(Ordering::SeqCst) {
            stopped = true;
            super::run_code::kill_tree(&mut child);
            let _ = child.wait();
            break;
        }
        if started.elapsed() > limit {
            timed_out = true;
            super::run_code::kill_tree(&mut child);
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = (t1.join(), t2.join());
    let log = log.lock().unwrap().clone();
    let tail = |s: &str, n: usize| if s.len() > n { s[(s.len() - n..).find(|i| s.is_char_boundary(*i)).unwrap_or(s.len() - n)..].to_string() } else { s.to_string() };
    let ans: Option<Value> = std::fs::read_to_string(&out_file).ok().and_then(|t| serde_json::from_str(&t).ok());
    cleanup();
    let _ = std::fs::remove_file(&out_file);
    if stopped {
        return Ran { ok: false, error: "Stopped.".into(), log: tail(&log, 4000), timed_out, ..Default::default() };
    }
    if let Some(a) = ans.filter(Value::is_object) {
        return Ran { ok: a["ok"] == true, out: js::string_or_empty(a.get("out")), error: js::string_or_empty(a.get("error")), blocked: a["blocked"] == true, timed_out, log: tail(&log, 4000) };
    }
    let error = if timed_out {
        format!("It ran past its {}-second limit and was stopped.", job.timeout_sec)
    } else {
        let lines: Vec<&str> = log.trim().split('\n').collect();
        let last = lines[lines.len().saturating_sub(3)..].join(" ");
        js::slice(if last.is_empty() { "It stopped without an answer." } else { &last }, 600)
    };
    Ran { ok: false, error, log: tail(&log, 4000), timed_out, ..Default::default() }
}

/// sandboxHolds: does the sandbox really hold here? A tiny probe tries to read a file outside its folder and to start a
/// program; both must be refused. Asked once while the app runs (`fresh` asks again).
static PROBED: Mutex<Option<Holds>> = Mutex::new(None);

/// What the last probe found, without probing (selftools.js `probed`, shown on the Tools page): None before any.
pub fn probed() -> Option<Holds> {
    PROBED.lock().unwrap().clone()
}

pub fn holds(m: &Machine, tools_dir: &Path, runner_dir: &Path, fresh: bool) -> Holds {
    if !fresh {
        if let Some(h) = PROBED.lock().unwrap().clone() {
            return h;
        }
    }
    let first = PROBED.lock().unwrap().is_none();
    if first {
        // One draft at a time: whatever a "Not now" left goes when the app starts.
        let _ = std::fs::remove_dir_all(tools_dir.join("_drafts"));
    }
    let h = match node(m) {
        Err(why) => Holds { ok: false, net: false, why },
        Ok(node) => probe(m, &node, tools_dir, runner_dir),
    };
    *PROBED.lock().unwrap() = Some(h.clone());
    h
}

fn probe(m: &Machine, node: &NodeExe, tools_dir: &Path, runner_dir: &Path) -> Holds {
    let base = tools_dir.join("_probe");
    let dir = base.join("tool");
    let outside = base.join("outside.txt");
    let res = (|| -> Result<Ran, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(&outside, "outside").map_err(|e| e.to_string())?;
        let code = format!(
            "import fs from 'node:fs';\nexport async function run() {{\n  const r = {{}};\n  try {{ fs.readFileSync({}, 'utf8'); r.read = 'leaked'; }} catch (e) {{ r.read = e.code === 'ERR_ACCESS_DENIED' ? 'held' : 'other:' + e.code; }}\n  try {{ const cp = await import('node:child_process'); cp.spawnSync(process.execPath, ['-v']); r.spawn = 'leaked'; }} catch (e) {{ r.spawn = e.code === 'ERR_ACCESS_DENIED' ? 'held' : 'other:' + e.code; }}\n  return r;\n}}",
            serde_json::to_string(&js::ps(&js::real(&outside))).unwrap_or_default()
        );
        std::fs::write(dir.join("tool.mjs"), code).map_err(|e| e.to_string())?;
        Ok(run(m, node, runner_dir, &Job { dir: &dir, file: "tool.mjs", input: &json!({}), reads: &[], writes: &[], internet: false, timeout_sec: 30 }, &AtomicBool::new(false)))
    })();
    let _ = std::fs::remove_dir_all(&base);
    match res {
        Err(why) => Holds { ok: false, net: false, why },
        Ok(r) => {
            let got: Value = serde_json::from_str(if r.out.is_empty() { "{}" } else { &r.out }).unwrap_or(json!({}));
            if got["read"] == "held" && got["spawn"] == "held" {
                Holds { ok: true, net: node.net, why: String::new() }
            } else if r.ok {
                Holds { ok: false, net: false, why: format!("the probe {}", if got["read"] != "held" { "could read a file outside its folder" } else { "could start a program" }) }
            } else {
                Holds { ok: false, net: false, why: format!("the probe didn't run ({})", if r.error.is_empty() { "no answer" } else { &r.error }) }
            }
        }
    }
}
