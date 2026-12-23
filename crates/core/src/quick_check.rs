//! `bob-core --quick-check`: does this copy of Lightsmith start? (Bob's installer/quick-check.js.) An installer runs it
//! once the files are in place. It starts the brain program in an empty temporary home on a free port, asks it for its
//! version and engine state, stops it and removes the folder. Nothing of the person's is read or changed, and no model
//! is loaded. Prints one PASS or FAIL line a check; exit code 0 when all pass, 1 when any fails.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the program may take to start and answer (a first start can wait on a virus scan).
const PATIENCE: Duration = Duration::from_secs(90);

/// Folders and keys a program finds its owner's files by. The check points them at its own folder or leaves them out.
const HOME_KEYS: &[&str] = &["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"];

struct Report(bool);
impl Report {
    fn say(&mut self, ok: bool, what: &str, more: &str) {
        println!("{} {what}{}", if ok { "PASS" } else { "FAIL" }, if more.is_empty() { String::new() } else { format!(": {more}") });
        self.0 &= ok;
    }
}

/// Stops the program and removes the folder, however the check ends.
struct Cleanup<'a>(Option<Child>, &'a Path);
impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
        // Windows lets go of a stopped program's files a moment later.
        for _ in 0..20 {
            if std::fs::remove_dir_all(self.1).is_ok() || !self.1.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Runs the check on `exe` (this program). Returns whether everything passed.
pub fn run(exe: &Path) -> bool {
    let mut r = Report(true);
    let window = exe.with_file_name(format!("lightsmith{}", std::env::consts::EXE_SUFFIX));
    r.say(window.is_file(), "the Lightsmith program is beside its brain program", "");
    let dir = std::env::temp_dir().join(format!("lightsmith-quick-check-{}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("config.json"), "{}")) {
        r.say(false, "a temporary folder can be made", &e.to_string());
        return false;
    }
    let mut c = Cleanup(None, &dir);
    let why = start(exe, &dir).and_then(|(child, port, began)| {
        c.0 = Some(child);
        status(port, began)
    });
    match why {
        Ok(s) => {
            r.say(true, "Lightsmith starts and its settings load", "");
            let label = s["version"].as_str().or(s["version"]["label"].as_str()).unwrap_or("");
            r.say(label.starts_with(|c: char| c.is_ascii_digit()), "it says its version", label);
            r.say(s.as_object().is_some_and(|o| o.keys().any(|k| k.to_lowercase().contains("engine"))), "it says the state of its engine", "");
        }
        Err(e) => r.say(false, "Lightsmith starts and its settings load", &e),
    }
    drop(c);
    println!("{}", if r.0 { "The quick check passed." } else { "The quick check failed." });
    r.0
}

/// The program started in the empty home, and the port it says it listens on.
fn start(exe: &Path, dir: &Path) -> Result<(Child, u16, Instant), String> {
    let began = Instant::now();
    let mut cmd = Command::new(exe);
    cmd.args(["--listen", "0", "--brain", "none", "--rust", "all"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).current_dir(dir);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("BOB_") || k.to_string_lossy().starts_with("LIGHTSMITH_") {
            cmd.env_remove(k);
        }
    }
    for k in HOME_KEYS {
        cmd.env(k, dir);
    }
    cmd.env("BOB_AGENT_DIR", dir.join("home")).env("BOB_CONFIG", dir.join("config.json"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let out = child.stdout.take().ok_or("no output")?;
    let (tx, rx) = mpsc::channel();
    // Reads on to the end, so the program never waits on a full pipe.
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(p) = l.split("127.0.0.1:").nth(1).and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u16>().ok()) {
                let _ = tx.send(p);
            }
        }
    });
    match rx.recv_timeout(PATIENCE) {
        Ok(port) => Ok((child, port, began)),
        Err(e) => {
            let _ = child.kill();
            let ended = child.wait().ok().and_then(|s| s.code());
            Err(match (e, ended) {
                (mpsc::RecvTimeoutError::Disconnected, Some(code)) => format!("it stopped (exit {code})"),
                _ => format!("no answer in {} seconds", PATIENCE.as_secs()),
            })
        }
    }
}

/// GET /api/status, asked again until it answers.
fn status(port: u16, began: Instant) -> Result<Value, String> {
    let ask = || -> Option<Value> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(20))).ok()?;
        write!(s, "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
        let mut all = Vec::new();
        s.read_to_end(&mut all).ok()?;
        let all = String::from_utf8_lossy(&all).into_owned();
        let (head, body) = all.split_once("\r\n\r\n")?;
        // A body sent in pieces has their sizes on lines of their own; the answer is one JSON object either way.
        let json = body.get(body.find('{')?..=body.rfind('}')?)?;
        head.starts_with("HTTP/1.1 200").then(|| serde_json::from_str(json).ok())?
    };
    while began.elapsed() < PATIENCE {
        if let Some(v) = ask() {
            return Ok(v);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(format!("no answer in {} seconds", PATIENCE.as_secs()))
}
