// run_code: the assistant runs a short Python, JavaScript or Lean program and reads what it prints. The tool's name,
// inputs and result wording follow the contract the Models project writes its lessons against (Bob
// app/model-lab/science/tools.json, version 1; docs/handoffs/between-projects.md ask A1), so a model taught there uses
// it here unchanged. Offered only with the "Code sandbox" setting (sandboxCode) on; off by default.
//
// Where it runs: <Bob's home>/sandbox. Each run gets a fresh scratch folder (sandbox/scratch, emptied first) as its
// working folder. Python runs in Lightsmith's own virtual environment (sandbox/python) with numpy, scipy, sympy, pint,
// rdkit, biopython and qutip; JavaScript in the installed Node.js; Lean in a Mathlib project (sandbox/lean/sandbox) made
// with the installed Lean toolchain (elan's lake). The libraries and Mathlib install themselves on the first call that
// needs them, in the background; until they are ready the call answers that they are being set up.
//
// "No internet" is a guard, not an operating-system wall: Python and JavaScript start with their socket and fetch
// functions replaced by ones that fail. A program that loads native code could get round it. Lean programs aren't
// guarded (Lean's IO can't open sockets without a C extension). Unproven in our lab, as we have yet to test it as a
// security boundary; it keeps an honest program from reaching the network, nothing more.
//
// Everything that touches the computer sits behind `Exec`, so tests pass a fake and never run a program.

use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The contract's limits (tools.json "results").
const OK_CHARS: usize = 4000;
const ERROR_CHARS: usize = 2000;
const LIMIT: Duration = Duration::from_secs(60);
const LEAN_LIMIT: Duration = Duration::from_secs(300);
/// How long a first install may take before it is stopped (Mathlib's cache is several GB).
const SETUP_LIMIT: Duration = Duration::from_secs(90 * 60);
/// What a run keeps of each stream while it reads (the result keeps far less).
const KEEP_BYTES: usize = 256 * 1024;
/// Python's ready libraries, as the contract names them.
pub const PYTHON_LIBS: &[&str] = &["numpy", "scipy", "sympy", "pint", "rdkit", "biopython", "qutip"];
/// Bumped when the set of libraries changes, so an older environment installs the new ones.
const PYTHON_READY: &str = ".lightsmith-ready-1";
const LEAN_READY: &str = ".lightsmith-ready-1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Python,
    Javascript,
    Lean,
}

impl Lang {
    fn parse(s: &str) -> Option<Lang> {
        match s.trim().to_ascii_lowercase().as_str() {
            "python" => Some(Lang::Python),
            "javascript" => Some(Lang::Javascript),
            "lean" => Some(Lang::Lean),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Lang::Python => "python",
            Lang::Javascript => "javascript",
            Lang::Lean => "lean",
        }
    }
    pub fn limit(self) -> Duration {
        if self == Lang::Lean { LEAN_LIMIT } else { LIMIT }
    }
}

/// One call's inputs, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub lang: Lang,
    pub code: String,
    pub tests: String,
}

/// The call's arguments as the contract gives them (language, code, optional tests).
pub fn parse(args: &Value) -> Result<Job, String> {
    let lang = args.get("language").and_then(Value::as_str).ok_or("say which language: python, javascript or lean.")?;
    let lang = Lang::parse(lang).ok_or_else(|| format!("{lang} isn't a language I can run. Use python, javascript or lean."))?;
    let code = args.get("code").and_then(Value::as_str).unwrap_or("");
    if code.trim().is_empty() {
        return Err("there is no code to run.".into());
    }
    let tests = args.get("tests").and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Job { lang, code: code.to_string(), tests })
}

/// The program as one file: the code, then the tests after it, so the tests see what the code defined.
pub fn program(job: &Job) -> String {
    if job.tests.trim().is_empty() {
        job.code.clone()
    } else {
        format!("{}\n\n{}\n", job.code.trim_end(), job.tests)
    }
}

/// What a finished run gave back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    /// The exit code; None when it was stopped or ended by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// Whether a language's libraries are ready to run.
#[derive(Debug, Clone, PartialEq)]
pub enum Ready {
    Yes,
    /// Being installed now (in the background).
    SettingUp,
    /// Can't be used here; the text says why and what to do.
    No(String),
}

/// The computer, for run_code. `Real` in the app; tests pass a fake.
pub trait Exec {
    /// Makes sure the language can run, starting its first install when needed (that runs in the background).
    fn ready(&self, lang: Lang) -> Ready;
    /// Runs one program in a fresh scratch folder, stopping it at the language's time limit.
    fn run(&self, lang: Lang, program: &str) -> Result<Output, String>;
}

/// The last `n` characters of a text.
fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        return s.to_string();
    }
    s.chars().skip(count - n).collect()
}

/// A Lean file that adds an axiom of its own (the contract: never accepted).
fn adds_axiom(program: &str) -> bool {
    static RX: OnceLock<regex::Regex> = OnceLock::new();
    RX.get_or_init(|| regex::Regex::new(r"(?m)^\s*(?:@\[[^\]]*\]\s*)?(?:(?:private|protected|noncomputable|unsafe)\s+)*axiom\s").expect("axiom pattern"))
        .is_match(program)
}

/// The contract's result for a finished run: Ok is the printed output, Err the error text (the caller writes it as
/// "Error: ...").
pub fn shape(lang: Lang, program: &str, out: &Output) -> Result<String, String> {
    if out.timed_out {
        return Err(format!("it ran past {} seconds and was stopped.", lang.limit().as_secs()));
    }
    let printed = out.stdout.trim_end();
    if out.code != Some(0) {
        let said = if out.stderr.trim().is_empty() { printed.to_string() } else { out.stderr.trim_end().to_string() };
        let said = if said.is_empty() { format!("it stopped with exit code {}.", out.code.map_or("none".into(), |c| c.to_string())) } else { said };
        return Err(tail(&said, ERROR_CHARS));
    }
    match lang {
        Lang::Lean => {
            // Lean prints its messages, warnings included, on standard output.
            let all = format!("{}\n{}", out.stdout, out.stderr);
            if all.contains("declaration uses 'sorry'") || all.contains("declaration uses `sorry`") {
                return Err(tail(&format!("the proof uses sorry, so Lean doesn't accept it.\n{}", all.trim()), ERROR_CHARS));
            }
            if adds_axiom(program) {
                return Err("it adds an axiom of its own, so Lean doesn't accept it.".into());
            }
            Ok(if printed.is_empty() { "Lean accepts it.".into() } else { format!("Lean accepts it.\n{}", tail(printed, OK_CHARS)) })
        }
        _ => Ok(if printed.is_empty() { "(It printed nothing.)".into() } else { tail(printed, OK_CHARS) }),
    }
}

/// Runs one run_code call: Ok is the tool's answer, Err a message the loop writes as "Error: ...".
pub fn run_code(exec: &dyn Exec, args: &Value) -> Result<String, String> {
    let job = parse(args)?;
    match exec.ready(job.lang) {
        Ready::Yes => {}
        Ready::SettingUp => {
            return Err(format!(
                "{} is being set up for the first time (its libraries are downloading). This takes a few minutes; try again shortly.",
                match job.lang {
                    Lang::Python => "Python",
                    Lang::Javascript => "JavaScript",
                    Lang::Lean => "Lean with Mathlib",
                }
            ))
        }
        Ready::No(why) => return Err(why),
    }
    let program = program(&job);
    let out = exec.run(job.lang, &program)?;
    shape(job.lang, &program, &out)
}

// The real computer.

/// Python's guard: the network functions fail, then the program runs as __main__ with its own file name.
const PY_GUARD: &str = r#"import socket as _s, sys as _sys, runpy as _runpy
def _no(*a, **k):
    raise OSError("No internet in the code sandbox.")
_s.socket.connect = _no
_s.socket.connect_ex = _no
_s.socket.sendto = _no
_s.create_connection = _no
_s.getaddrinfo = _no
_main = _sys.argv[1]
_sys.argv = [_main]
del _s, _no
_runpy.run_path(_main, run_name="__main__")
"#;

/// JavaScript's guard, loaded with --require before the program.
const JS_GUARD: &str = r#"'use strict';
const no = () => { throw new Error('No internet in the code sandbox.'); };
for (const m of ['net', 'tls', 'http', 'https', 'http2', 'dgram', 'dns']) {
  const mod = require(m);
  for (const k of ['connect', 'createConnection', 'request', 'get', 'lookup', 'resolve', 'createSocket']) {
    if (typeof mod[k] === 'function') mod[k] = no;
  }
}
require('net').Socket.prototype.connect = no;
globalThis.fetch = no;
globalThis.WebSocket = undefined;
"#;

/// A finished first install, or its failure (the next call tries again).
#[derive(Clone)]
enum Setup {
    Running,
    Done,
    Failed(String),
}

fn setups() -> &'static Mutex<HashMap<(PathBuf, Lang), Setup>> {
    static S: OnceLock<Mutex<HashMap<(PathBuf, Lang), Setup>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The sandbox on this computer, under Bob's home.
pub struct Real {
    pub root: PathBuf,
    /// The person's home folder, where elan puts Lean when it isn't on the PATH.
    pub user_home: PathBuf,
    /// The folder a run works in, made fresh each time. Two jobs that run code at once need one each.
    pub scratch: &'static str,
}

impl Real {
    pub fn new(agent_dir: &Path, user_home: &str) -> Real {
        Real { root: agent_dir.join("sandbox"), user_home: PathBuf::from(user_home), scratch: "scratch" }
    }
    fn venv_python(&self) -> PathBuf {
        let v = self.root.join("python");
        if cfg!(windows) { v.join("Scripts").join("python.exe") } else { v.join("bin").join("python") }
    }
    fn lean_project(&self) -> PathBuf {
        self.root.join("lean").join("sandbox")
    }
    fn lake(&self) -> Option<PathBuf> {
        let exe = if cfg!(windows) { "lake.exe" } else { "lake" };
        let elan = self.user_home.join(".elan").join("bin").join(exe);
        on_path(exe).or_else(|| elan.is_file().then_some(elan))
    }
    fn is_ready(&self, lang: Lang) -> bool {
        match lang {
            Lang::Python => self.root.join("python").join(PYTHON_READY).is_file() && self.venv_python().is_file(),
            Lang::Javascript => true,
            Lang::Lean => self.lean_project().join(LEAN_READY).is_file(),
        }
    }
    /// The first install, run in the background (its own thread); its log goes to sandbox/<language>-setup.log.
    fn install(root: PathBuf, venv_python: PathBuf, project: PathBuf, lake: Option<PathBuf>, lang: Lang) -> Result<(), String> {
        std::fs::create_dir_all(&root).map_err(|e| format!("couldn't make the sandbox folder: {e}"))?;
        let log = root.join(format!("{}-setup.log", lang.name()));
        let step = |cmd: &mut Command, what: &str| -> Result<(), String> {
            let out = run_limited(cmd, SETUP_LIMIT)?;
            let mut text = std::fs::read_to_string(&log).unwrap_or_default();
            text.push_str(&format!("== {what}\n{}\n{}\n", out.stdout, out.stderr));
            let _ = std::fs::write(&log, text);
            if out.timed_out {
                return Err(format!("setting up {} took too long ({what}). The log is in {}.", lang.name(), log.display()));
            }
            if out.code != Some(0) {
                return Err(format!("setting up {} failed ({what}): {}", lang.name(), tail(out.stderr.trim(), 400)));
            }
            Ok(())
        };
        let _ = std::fs::remove_file(&log);
        match lang {
            Lang::Python => {
                let venv = root.join("python");
                if !venv_python.is_file() {
                    let (exe, pre) = system_python().ok_or("Python 3 isn't installed on this computer. Install it from python.org, then try again.")?;
                    step(Command::new(exe).args(pre).args(["-m", "venv"]).arg(&venv), "making the Python environment")?;
                }
                step(Command::new(&venv_python).args(["-m", "pip", "install", "--disable-pip-version-check", "--upgrade"]).args(PYTHON_LIBS), "installing the Python libraries")?;
                std::fs::write(venv.join(PYTHON_READY), PYTHON_LIBS.join("\n")).map_err(|e| e.to_string())?;
            }
            Lang::Lean => {
                let lake = lake.ok_or("Lean isn't installed on this computer. Install it with elan (lean-lang.org), then try again.")?;
                let parent = project.parent().map(Path::to_path_buf).unwrap_or_default();
                std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
                if !project.join("lakefile.toml").is_file() && !project.join("lakefile.lean").is_file() {
                    let _ = std::fs::remove_dir_all(&project);
                    step(Command::new(&lake).args(["new", "sandbox", "math"]).current_dir(&parent), "making the Mathlib project")?;
                }
                step(Command::new(&lake).args(["exe", "cache", "get"]).current_dir(&project), "downloading Mathlib")?;
                step(Command::new(&lake).arg("build").current_dir(&project), "building the project")?;
                std::fs::write(project.join(LEAN_READY), "ready").map_err(|e| e.to_string())?;
            }
            Lang::Javascript => {}
        }
        Ok(())
    }
}

impl Exec for Real {
    fn ready(&self, lang: Lang) -> Ready {
        if lang == Lang::Javascript {
            return if on_path(if cfg!(windows) { "node.exe" } else { "node" }).is_some() {
                Ready::Yes
            } else {
                Ready::No("Node.js isn't installed on this computer. Install it from nodejs.org, then try again.".into())
            };
        }
        if self.is_ready(lang) {
            return Ready::Yes;
        }
        let key = (self.root.clone(), lang);
        let mut all = setups().lock().unwrap_or_else(|e| e.into_inner());
        match all.get(&key).cloned() {
            Some(Setup::Running) => return Ready::SettingUp,
            Some(Setup::Done) => return Ready::Yes,
            Some(Setup::Failed(why)) => {
                // Said once; the next call tries again.
                all.remove(&key);
                return Ready::No(why);
            }
            None => {}
        }
        // A missing toolchain is said at once, not after a background start.
        if lang == Lang::Python && !self.venv_python().is_file() && system_python().is_none() {
            return Ready::No("Python 3 isn't installed on this computer. Install it from python.org, then try again.".into());
        }
        let lake = self.lake();
        if lang == Lang::Lean && lake.is_none() {
            return Ready::No("Lean isn't installed on this computer. Install it with elan (lean-lang.org), then try again.".into());
        }
        all.insert(key.clone(), Setup::Running);
        drop(all);
        let (root, py, project) = (self.root.clone(), self.venv_python(), self.lean_project());
        let done = Arc::new(Mutex::new(false));
        let flag = done.clone();
        std::thread::spawn(move || {
            let result = Real::install(root, py, project, lake, lang);
            let mut all = setups().lock().unwrap_or_else(|e| e.into_inner());
            all.insert(key, match result {
                Ok(()) => Setup::Done,
                Err(why) => Setup::Failed(why),
            });
            *flag.lock().unwrap_or_else(|e| e.into_inner()) = true;
        });
        // A quick install (Python with a warm download cache) is waited for, up to the run's own limit.
        let started = Instant::now();
        while started.elapsed() < LIMIT {
            if *done.lock().unwrap_or_else(|e| e.into_inner()) {
                return self.ready(lang);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ready::SettingUp
    }

    fn run(&self, lang: Lang, program: &str) -> Result<Output, String> {
        let scratch = self.root.join(self.scratch);
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).map_err(|e| format!("couldn't make the scratch folder: {e}"))?;
        let guards = self.root.join("guards");
        std::fs::create_dir_all(&guards).map_err(|e| e.to_string())?;
        let mut cmd = match lang {
            Lang::Python => {
                let guard = guards.join("guard.py");
                std::fs::write(&guard, PY_GUARD).map_err(|e| e.to_string())?;
                let main = scratch.join("main.py");
                std::fs::write(&main, program).map_err(|e| e.to_string())?;
                let mut c = Command::new(self.venv_python());
                c.args(["-I", "-B", "-X", "utf8"]).arg(&guard).arg(&main);
                c
            }
            Lang::Javascript => {
                let guard = guards.join("guard.cjs");
                std::fs::write(&guard, JS_GUARD).map_err(|e| e.to_string())?;
                let main = scratch.join("main.cjs");
                std::fs::write(&main, program).map_err(|e| e.to_string())?;
                let mut c = Command::new(if cfg!(windows) { "node.exe" } else { "node" });
                c.arg("--require").arg(&guard).arg(&main);
                c
            }
            Lang::Lean => {
                let lake = self.lake().ok_or("Lean isn't installed on this computer. Install it with elan (lean-lang.org), then try again.")?;
                let main = scratch.join("Main.lean");
                std::fs::write(&main, program).map_err(|e| e.to_string())?;
                let mut c = Command::new(lake);
                c.args(["env", "lean"]).arg(&main).current_dir(self.lean_project());
                c
            }
        };
        if lang != Lang::Lean {
            cmd.current_dir(&scratch);
        }
        cmd.env("PYTHONIOENCODING", "utf-8");
        let out = run_limited(&mut cmd, lang.limit())?;
        Ok(out)
    }
}

/// A program on the PATH.
fn on_path(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(exe)).find(|p| p.is_file())
}

/// The installed Python 3 and the arguments that pick it (Windows' py launcher needs -3).
fn system_python() -> Option<(PathBuf, Vec<&'static str>)> {
    if cfg!(windows) {
        if let Some(p) = on_path("py.exe") {
            return Some((p, vec!["-3"]));
        }
        return on_path("python.exe").map(|p| (p, vec![]));
    }
    on_path("python3").or_else(|| on_path("python")).map(|p| (p, vec![]))
}

/// Reads a stream on its own thread, keeping the last KEEP_BYTES.
fn reader(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept: Vec<u8> = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > KEEP_BYTES * 2 {
                kept.drain(..kept.len() - KEEP_BYTES);
            }
        }
        if kept.len() > KEEP_BYTES {
            kept.drain(..kept.len() - KEEP_BYTES);
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

/// Runs a program with no input, stopping it and everything it started at `limit`.
fn run_limited(cmd: &mut Command, limit: Duration) -> Result<Output, String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|e| format!("couldn't start {name}: {e}"))?;
    let out = reader(child.stdout.take().expect("stdout is piped"));
    let err = reader(child.stderr.take().expect("stderr is piped"));
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() >= limit => {
                timed_out = true;
                kill_tree(&mut child);
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(format!("couldn't wait for {name}: {e}")),
        }
    };
    // Whatever the program left running in its group goes too.
    if !timed_out {
        kill_tree(&mut child);
    }
    Ok(Output { code: status.and_then(|s| s.code()), stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default(), timed_out })
}

pub(crate) fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // The child leads its own process group (process_group(0)), so this ends what it started too.
        let pid = child.id() as i32;
        // SAFETY: kill only sends a signal; a group that has already gone answers an error, which is fine.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).creation_flags(0x0800_0000).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    struct Fake {
        ready: Ready,
        out: Output,
        ran: RefCell<Vec<(Lang, String)>>,
    }

    impl Exec for Fake {
        fn ready(&self, _: Lang) -> Ready {
            self.ready.clone()
        }
        fn run(&self, lang: Lang, program: &str) -> Result<Output, String> {
            self.ran.borrow_mut().push((lang, program.to_string()));
            Ok(self.out.clone())
        }
    }

    fn fake(code: Option<i32>, stdout: &str, stderr: &str) -> Fake {
        Fake { ready: Ready::Yes, out: Output { code, stdout: stdout.into(), stderr: stderr.into(), timed_out: false }, ran: RefCell::new(vec![]) }
    }

    #[test]
    fn printed_output_comes_back_cut_to_the_last_4000_characters() {
        let long = format!("{}END", "x".repeat(5000));
        let f = fake(Some(0), &long, "");
        let got = run_code(&f, &json!({ "language": "python", "code": "print(1)" })).unwrap();
        assert_eq!(got.chars().count(), 4000);
        assert!(got.ends_with("END"));
        assert_eq!(run_code(&fake(Some(0), "4\n", ""), &json!({ "language": "python", "code": "print(2+2)" })), Ok("4".into()));
    }

    #[test]
    fn tests_run_after_the_code_in_the_same_program() {
        let f = fake(Some(0), "", "");
        run_code(&f, &json!({ "language": "javascript", "code": "const a = 1;", "tests": "console.assert(a === 1);" })).unwrap();
        let ran = f.ran.borrow();
        assert_eq!(ran[0].0, Lang::Javascript);
        assert_eq!(ran[0].1, "const a = 1;\n\nconsole.assert(a === 1);\n");
    }

    #[test]
    fn errors_keep_the_last_2000_characters_of_what_it_said() {
        let long = format!("{}ZeroDivisionError", "y".repeat(3000));
        let got = run_code(&fake(Some(1), "partial", &long), &json!({ "language": "python", "code": "1/0" })).unwrap_err();
        assert_eq!(got.chars().count(), 2000);
        assert!(got.ends_with("ZeroDivisionError"));
        // With nothing on stderr, what it printed is the error.
        assert_eq!(run_code(&fake(Some(2), "bad\n", ""), &json!({ "language": "python", "code": "x" })), Err("bad".into()));
    }

    #[test]
    fn a_run_past_the_limit_says_so() {
        let mut f = fake(None, "", "");
        f.out.timed_out = true;
        assert_eq!(run_code(&f, &json!({ "language": "python", "code": "while True: pass" })), Err("it ran past 60 seconds and was stopped.".into()));
        assert_eq!(run_code(&f, &json!({ "language": "lean", "code": "theorem t : True := trivial" })), Err("it ran past 300 seconds and was stopped.".into()));
    }

    #[test]
    fn lean_accepts_a_proof_and_shows_eval_output() {
        let ok = run_code(&fake(Some(0), "", ""), &json!({ "language": "lean", "code": "theorem t : 1 + 1 = 2 := rfl" }));
        assert_eq!(ok, Ok("Lean accepts it.".into()));
        let eval = run_code(&fake(Some(0), "4\n", ""), &json!({ "language": "lean", "code": "def f := 2 + 2", "tests": "#eval f" }));
        assert_eq!(eval, Ok("Lean accepts it.\n4".into()));
    }

    #[test]
    fn lean_never_accepts_sorry_or_a_new_axiom() {
        let sorry = run_code(&fake(Some(0), "Main.lean:1:8: warning: declaration uses 'sorry'\n", ""), &json!({ "language": "lean", "code": "theorem t : False := sorry" }));
        assert!(sorry.unwrap_err().starts_with("the proof uses sorry"));
        let axiom = run_code(&fake(Some(0), "", ""), &json!({ "language": "lean", "code": "axiom cheat : False\ntheorem t : False := cheat" }));
        assert_eq!(axiom, Err("it adds an axiom of its own, so Lean doesn't accept it.".into()));
        // The word inside a name or a comment line's text isn't an axiom.
        assert!(!adds_axiom("theorem no_axiom_here : True := trivial"));
        assert!(adds_axiom("  private axiom x : Nat"));
    }

    #[test]
    fn bad_calls_say_what_is_wrong_and_run_nothing() {
        let f = fake(Some(0), "", "");
        assert!(run_code(&f, &json!({ "language": "rust", "code": "fn main(){}" })).unwrap_err().contains("isn't a language I can run"));
        assert!(run_code(&f, &json!({ "language": "python", "code": "  " })).is_err());
        assert!(run_code(&f, &json!({ "code": "print(1)" })).is_err());
        assert!(f.ran.borrow().is_empty());
    }

    #[test]
    fn a_language_still_setting_up_or_missing_says_so() {
        let mut f = fake(Some(0), "", "");
        f.ready = Ready::SettingUp;
        assert!(run_code(&f, &json!({ "language": "lean", "code": "#eval 1" })).unwrap_err().contains("Lean with Mathlib is being set up"));
        f.ready = Ready::No("Python 3 isn't installed on this computer.".into());
        assert_eq!(run_code(&f, &json!({ "language": "python", "code": "print(1)" })), Err("Python 3 isn't installed on this computer.".into()));
        assert!(f.ran.borrow().is_empty());
    }

    #[test]
    fn nothing_printed_says_so() {
        assert_eq!(run_code(&fake(Some(0), "", ""), &json!({ "language": "python", "code": "x = 1" })), Ok("(It printed nothing.)".into()));
    }
}
