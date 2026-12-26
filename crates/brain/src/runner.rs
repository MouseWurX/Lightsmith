// The programs Bob starts for his voice and his pictures (whisper-cli, Piper, the Kokoro or Chatterbox worker, sd-cli
// and sd-server), started as Node starts them. They go through `Outside::start` (one run to its end) and
// `Outside::keep` (a program kept running and talked to in lines), so tests pass fakes and never start a real one.
//
// A child gets Bob's own environment (the `Machine`'s, which is the computer's own outside tests) with the keys Bob
// adds on top, as Node's spawn with `{ ...process.env, ... }` does.

use crate::outside::Cut;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a program left when it ended: its exit code (None when it was stopped, as Node's `code` is null after a
/// kill), and what it printed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ran {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// A program kept running (the voice worker, sd-server).
pub trait Kid: Send {
    /// Writes to its input. False when it can't take it (it has ended).
    fn send(&mut self, text: &str) -> bool;
    /// The next line it printed on its output, waiting at most `wait`; None when none came in time or it has ended.
    fn line(&mut self, wait: Duration) -> Option<String>;
    /// Some(exit code) once it has ended (the code None when it was stopped by a signal).
    fn ended(&mut self) -> Option<Option<i32>>;
    /// The last of what it printed on its error output (the last 1500 characters, as tts.js keeps).
    fn err(&self) -> String;
    /// The last of everything it printed (the last 6000 characters, as painter-server.js keeps).
    fn log(&self) -> String;
    fn pid(&self) -> u32;
    /// Stops it and waits until it has gone.
    fn stop(&mut self);
}

/// Node's words for a program that couldn't be started: "spawn <file> ENOENT" (libuv's error names).
pub fn spawn_words(file: &str, e: &std::io::Error) -> String {
    let code = match e.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::PermissionDenied => "EACCES",
        _ => "UNKNOWN",
    };
    format!("spawn {file} {code}")
}

/// The last `n` characters of a text (JavaScript's slice(-n), counted in characters).
pub fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

fn command(exe: &str, args: &[String], env: &BTreeMap<String, String>) -> Command {
    let mut c = Command::new(exe);
    c.args(args).env_clear().envs(env);
    crate::no_data_out::apply(&mut c);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as Node's windowsHide
    }
    c
}

/// Runs a program to its end with `input` on its standard input, stopping it after `timeout`. Err is Node's words
/// when it couldn't start.
pub fn start(exe: &str, args: &[String], env: &BTreeMap<String, String>, input: &[u8], timeout: Duration) -> Result<Ran, String> {
    run_to_end(command(exe, args, env), exe, input, timeout)
}

fn run_to_end(mut c: Command, exe: &str, input: &[u8], timeout: Duration) -> Result<Ran, String> {
    let mut kid = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| spawn_words(exe, &e))?;
    if let Some(mut stdin) = kid.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut v);
            }
            v
        })
    };
    let out = read(kid.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = read(kid.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let began = Instant::now();
    let code = loop {
        match kid.try_wait() {
            Ok(Some(st)) => break st.code(),
            Ok(None) if began.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = kid.kill();
                let _ = kid.wait();
                break None;
            }
        }
    };
    Ok(Ran { code, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

/// What a streamed program left: its exit code (None when it was stopped) and the last `keep` characters of what it
/// printed on both outputs, in the order they came (audio.js run and model3d.js runProg keep 3000 and 4000).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Streamed {
    pub code: Option<i32>,
    pub tail: String,
}

/// How a streamed program runs: its working folder (None: Bob's own), its whole environment, what goes on its
/// standard input (then closed), the stop button and how much of its output to keep.
pub struct StreamRun<'a> {
    pub cwd: Option<&'a Path>,
    pub env: &'a BTreeMap<String, String>,
    pub input: &'a [u8],
    pub cut: &'a Arc<Cut>,
    pub keep: usize,
}

/// Runs a program that takes minutes (uv, Python) as Node's spawn with piped outputs does: each piece of output, from
/// either stream, goes to `on_text` as it comes, and the run ends when the program does. There is no time limit;
/// cutting `run.cut` stops it (child.kill()). Err is Node's words when it couldn't start.
pub fn stream(exe: &str, args: &[String], run: &StreamRun, on_text: &mut dyn FnMut(&str)) -> Result<Streamed, String> {
    let mut c = command(exe, args, run.env);
    if let Some(d) = run.cwd {
        c.current_dir(d);
    }
    let mut kid = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| spawn_words(exe, &e))?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let outs = [kid.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), kid.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)];
    for mut r in outs.into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    if let Some(mut stdin) = kid.stdin.take() {
        let input = run.input.to_vec();
        // On its own thread, so a program that prints before it reads never waits on us.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let mut kept = String::new();
    let mut killed = false;
    loop {
        if run.cut.is_cut() && !killed {
            let _ = kid.kill();
            killed = true;
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(b) => {
                let t = String::from_utf8_lossy(&b).into_owned();
                kept.push_str(&t);
                if kept.len() > run.keep * 8 {
                    kept = tail(&kept, run.keep);
                }
                on_text(&t);
            }
            // Once stopped, a program it started may still hold the outputs open: its own end is enough.
            Err(RecvTimeoutError::Timeout) if killed && kid.try_wait().is_ok_and(|s| s.is_some()) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let code = kid.wait().ok().and_then(|s| s.code());
    Ok(Streamed { code: if killed { None } else { code }, tail: tail(&kept, run.keep) })
}

/// Node's execFile with windowsVerbatimArguments: the argument line handed to the program exactly as written (msiexec
/// wants `TARGETDIR="C:\Some Folder"`, quotes round the value only, which the standard quoting can't give). Windows
/// only; elsewhere there is no such thing, and it says so.
pub fn start_line(exe: &str, line: &str, env: &BTreeMap<String, String>, timeout: Duration) -> Result<Ran, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = command(exe, &[], env);
        c.raw_arg(line);
        run_to_end(c, exe, b"", timeout)
    }
    #[cfg(not(windows))]
    {
        let _ = (line, env, timeout);
        Err(format!("spawn {exe} ENOTSUP"))
    }
}

/// A real kept program.
struct RealKid {
    child: Child,
    /// Ends it with the brain's process, however that ends.
    #[cfg(windows)]
    _job: Option<crate::job_object::Job>,
    lines: Receiver<String>,
    err: Arc<Mutex<String>>,
    log: Arc<Mutex<String>>,
    gone: Option<Option<i32>>,
}

fn keep_tail(into: &Arc<Mutex<String>>, more: &str, n: usize) {
    let mut g = into.lock().unwrap_or_else(|e| e.into_inner());
    g.push_str(more);
    if g.len() > n * 4 {
        *g = tail(&g, n);
    }
}

/// Starts a program to keep: its output is read line by line on its own thread, its error output kept as a tail.
pub fn keep(exe: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<Box<dyn Kid>, String> {
    let mut child = command(exe, args, env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| spawn_words(exe, &e))?;
    let (tx, rx) = mpsc::channel();
    let err = Arc::new(Mutex::new(String::new()));
    let log = Arc::new(Mutex::new(String::new()));
    if let Some(out) = child.stdout.take() {
        let log = log.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).into_owned();
                keep_tail(&log, &format!("{line}\n"), 6000);
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(mut e) = child.stderr.take() {
        let (err, log) = (err.clone(), log.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = e.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let t = String::from_utf8_lossy(&buf[..n]).into_owned();
                keep_tail(&err, &t, 1500);
                keep_tail(&log, &t, 6000);
            }
        });
    }
    #[cfg(windows)]
    let job = crate::job_object::Job::kill_on_close(&child);
    Ok(Box::new(RealKid {
        child,
        #[cfg(windows)]
        _job: job,
        lines: rx,
        err,
        log,
        gone: None,
    }))
}

impl Kid for RealKid {
    fn send(&mut self, text: &str) -> bool {
        self.child.stdin.as_mut().is_some_and(|s| s.write_all(text.as_bytes()).and_then(|_| s.flush()).is_ok())
    }
    fn line(&mut self, wait: Duration) -> Option<String> {
        match self.lines.recv_timeout(wait) {
            Ok(l) => Some(l),
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => None,
        }
    }
    fn ended(&mut self) -> Option<Option<i32>> {
        if self.gone.is_none() {
            if let Ok(Some(st)) = self.child.try_wait() {
                self.gone = Some(st.code());
            }
        }
        self.gone
    }
    fn err(&self) -> String {
        tail(&self.err.lock().unwrap_or_else(|e| e.into_inner()), 1500)
    }
    fn log(&self) -> String {
        tail(&self.log.lock().unwrap_or_else(|e| e.into_inner()), 6000)
    }
    fn pid(&self) -> u32 {
        self.child.id()
    }
    fn stop(&mut self) {
        if self.ended().is_none() {
            let _ = self.child.kill();
            self.gone = Some(self.child.wait().ok().and_then(|s| s.code()));
        }
    }
}

impl Drop for RealKid {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_a_program_that_cant_start_are_nodes() {
        let e = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(spawn_words("/x/whisper-cli", &e), "spawn /x/whisper-cli ENOENT");
        let e = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(spawn_words("p", &e), "spawn p EACCES");
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("ab", 3), "ab");
    }

    /// Not a test on its own: the program `stream` runs below (this test binary again, with a key that says what to do).
    #[test]
    fn stream_helper() {
        match std::env::var("LS_STREAM_HELPER").as_deref() {
            Ok("talk") => {
                let mut input = String::new();
                let _ = std::io::stdin().read_line(&mut input);
                println!("Resolved 12 packages\nDownloading torch (2.4GiB)\r\ninput: {}", input.trim());
                eprintln!("a warning");
                std::process::exit(3);
            }
            Ok("sleep") => {
                println!("Building wheel");
                let _ = std::io::stdout().flush();
                std::thread::sleep(Duration::from_secs(60));
            }
            _ => {}
        }
    }

    fn helper(what: &str) -> (String, Vec<String>, BTreeMap<String, String>) {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let args = ["--exact", "runner::tests::stream_helper", "--nocapture", "--test-threads=1"].map(String::from).to_vec();
        let mut env = BTreeMap::from([("LS_STREAM_HELPER".to_string(), what.to_string())]);
        // Windows needs its own folder to start a program at all.
        if let Ok(v) = std::env::var("SystemRoot") {
            env.insert("SystemRoot".into(), v);
        }
        (exe, args, env)
    }

    #[test]
    fn a_streamed_program_reports_as_it_goes_and_gives_its_code() {
        let (exe, args, env) = helper("talk");
        let cut = Cut::new();
        let mut seen = String::new();
        let r = stream(&exe, &args, &StreamRun { cwd: Some(&std::env::temp_dir()), env: &env, input: b"hello\n", cut: &cut, keep: 3000 }, &mut |t| seen.push_str(t)).unwrap();
        assert_eq!(r.code, Some(3), "{seen}");
        for want in ["Resolved 12 packages", "Downloading torch (2.4GiB)", "input: hello", "a warning"] {
            assert!(seen.contains(want) && r.tail.contains(want), "{want} in {seen}");
        }
        let r = stream(&exe, &args, &StreamRun { cwd: None, env: &env, input: b"x\n", cut: &cut, keep: 5 }, &mut |_| {}).unwrap();
        assert_eq!(r.tail.chars().count(), 5);
    }

    #[test]
    fn a_streamed_program_stops_when_cut() {
        let (exe, args, env) = helper("sleep");
        let cut = Cut::new();
        let began = Instant::now();
        let c2 = cut.clone();
        let r = stream(&exe, &args, &StreamRun { cwd: None, env: &env, input: b"", cut: &cut, keep: 3000 }, &mut |t| {
            if t.contains("Building wheel") {
                c2.cut();
            }
        })
        .unwrap();
        assert_eq!(r.code, None);
        assert!(began.elapsed() < Duration::from_secs(30), "stopped at once");
        let missing = std::env::temp_dir().join(format!("ls-no-such-program-s-{}", std::process::id()));
        let exe = missing.to_string_lossy().into_owned();
        assert_eq!(stream(&exe, &[], &StreamRun { cwd: None, env: &env, input: b"", cut: &cut, keep: 10 }, &mut |_| {}).unwrap_err(), format!("spawn {exe} ENOENT"));
    }

    #[test]
    fn a_verbatim_line_runs_only_on_windows() {
        #[cfg(not(windows))]
        assert_eq!(start_line("msiexec.exe", "/a \"x.msi\" /qn TARGETDIR=\"C:\\A B\"", &BTreeMap::new(), Duration::from_secs(1)).unwrap_err(), "spawn msiexec.exe ENOTSUP");
    }

    #[test]
    fn a_missing_program_is_enoent() {
        let missing = std::env::temp_dir().join(format!("ls-no-such-program-{}", std::process::id()));
        let exe = missing.to_string_lossy().into_owned();
        let e = start(&exe, &[], &BTreeMap::new(), b"", Duration::from_secs(1)).unwrap_err();
        assert_eq!(e, format!("spawn {exe} ENOENT"));
        assert_eq!(keep(&exe, &[], &BTreeMap::new()).err().unwrap(), format!("spawn {exe} ENOENT"));
    }
}
