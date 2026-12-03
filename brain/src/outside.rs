// What a few routes ask outside the brain: a program on the computer (nvidia-smi, PowerShell) and a page on the web
// (GitHub's release list). Both go through `Outside`, so tests pass a fake and never reach the real computer or the
// network; the brain itself uses `Real`.
//
// Web calls have a connect timeout only, never a whole-request timeout (Lightsmith's rule for every call it makes;
// Node gives GitHub 30 seconds in all). Lightsmith has no TLS library of its own, so `Real` asks curl, which ships
// with Windows 10 and newer, macOS and nearly every Linux, and keeps the computer's own proxy settings.

use std::collections::BTreeMap;
use std::time::Duration;

/// A web answer: its status and body text.
#[derive(Debug, Clone, PartialEq)]
pub struct WebReply {
    pub status: u16,
    pub body: String,
}

pub trait Outside: Send + Sync {
    /// Runs a program and gives its standard output when it ends well, or None when it is missing, fails or takes
    /// longer than `timeout` (Node's execFile with a timeout, null on any error).
    fn run(&self, file: &str, args: &[String], timeout: Duration) -> Option<String>;
    /// Runs a program with `input` on its standard input (execFileSync's `input`): the locked box's key keepers. A fake
    /// that doesn't say otherwise has no such programs.
    fn run_input(&self, _file: &str, _args: &[String], _input: &[u8], _timeout: Duration) -> Option<String> {
        None
    }
    /// GETs a web address with these headers. Err(why) when no answer came back at all (Node's fetch throwing).
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<WebReply, String>;
    /// Runs a voice or picture program to its end with this environment and `input` (runner.rs). Err is Node's words
    /// when it couldn't start; a fake that doesn't say otherwise has no such programs.
    fn start(&self, exe: &str, _args: &[String], _env: &BTreeMap<String, String>, _input: &[u8], _timeout: Duration) -> Result<crate::runner::Ran, String> {
        Err(format!("spawn {exe} ENOENT"))
    }
    /// Starts a program to keep (the voice worker, sd-server).
    fn keep(&self, exe: &str, _args: &[String], _env: &BTreeMap<String, String>) -> Result<Box<dyn crate::runner::Kid>, String> {
        Err(format!("spawn {exe} ENOENT"))
    }
    /// Starts a program that runs on its own (the Forge, its lesson importer: procs.rs), giving its process id. A fake
    /// that doesn't say otherwise has no such programs.
    fn launch(&self, l: &crate::procs::Launch, _on_exit: crate::procs::OnExit) -> Result<u32, String> {
        Err(format!("spawn {} ENOENT", l.exe))
    }
    /// Whether a process still runs (process.kill(pid, 0)).
    fn alive(&self, _pid: u32) -> bool {
        false
    }
    /// process.kill(pid).
    fn kill(&self, _pid: u32) {}
    /// Runs a program to its end in its folder and gives its exit code and what it printed (-1 when it couldn't
    /// start or was stopped after `timeout`).
    fn run_in(&self, _l: &crate::procs::Launch, _timeout: Option<Duration>) -> (i32, String) {
        (-1, String::new())
    }
    /// Starts a command the Lab console runs, its input kept for what is typed (procs.rs start_job).
    fn start_job(&self, l: &crate::procs::Launch, _out: crate::procs::OnOutput, _on_exit: crate::procs::OnExit) -> Result<Box<dyn crate::procs::JobIn>, String> {
        Err(format!("spawn {} ENOENT", l.exe))
    }
    /// Ends a command and everything it started (lab-console.js killTree).
    fn kill_tree(&self, _pid: u32, _platform: &str) -> bool {
        false
    }
}

/// The real computer and the real network.
pub struct Real;

/// How long a web call may take to connect. Once connected, an answer may take as long as it takes.
pub const CONNECT: Duration = Duration::from_secs(15);

impl Outside for Real {
    fn run(&self, file: &str, args: &[String], timeout: Duration) -> Option<String> {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        crate::host::run(file, &a, timeout)
    }

    fn run_input(&self, file: &str, args: &[String], input: &[u8], timeout: Duration) -> Option<String> {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        crate::host::run_input(file, &a, input, timeout)
    }

    fn start(&self, exe: &str, args: &[String], env: &BTreeMap<String, String>, input: &[u8], timeout: Duration) -> Result<crate::runner::Ran, String> {
        crate::runner::start(exe, args, env, input, timeout)
    }

    fn keep(&self, exe: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<Box<dyn crate::runner::Kid>, String> {
        crate::runner::keep(exe, args, env)
    }

    fn launch(&self, l: &crate::procs::Launch, on_exit: crate::procs::OnExit) -> Result<u32, String> {
        crate::procs::launch(l, on_exit)
    }

    fn alive(&self, pid: u32) -> bool {
        crate::procs::alive(pid)
    }

    fn kill(&self, pid: u32) {
        crate::procs::kill(pid)
    }

    fn run_in(&self, l: &crate::procs::Launch, timeout: Option<Duration>) -> (i32, String) {
        crate::procs::run_in(l, timeout)
    }

    fn start_job(&self, l: &crate::procs::Launch, out: crate::procs::OnOutput, on_exit: crate::procs::OnExit) -> Result<Box<dyn crate::procs::JobIn>, String> {
        crate::procs::start_job(l, out, on_exit)
    }

    fn kill_tree(&self, pid: u32, platform: &str) -> bool {
        crate::procs::kill_tree(pid, platform)
    }

    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<WebReply, String> {
        if !url.starts_with("https://") {
            return Err("only https addresses are asked".into());
        }
        let mut c = std::process::Command::new("curl");
        c.args(["-sS", "-L", "--proto", "=https", "--connect-timeout", &CONNECT.as_secs().to_string(), "-w", "\n%{http_code}"]);
        // Headers go in on standard input (-H @-), never on the command line, where other programs on the computer
        // could read a key from the process list.
        let lines: String = headers.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
        if !lines.is_empty() {
            c.args(["-H", "@-"]);
        }
        c.arg("--").arg(url);
        c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        let mut kid = c.spawn().map_err(|_| "fetch failed".to_string())?;
        if let Some(mut input) = kid.stdin.take() {
            use std::io::Write as _;
            let _ = input.write_all(lines.as_bytes());
        }
        let out = kid.wait_with_output().map_err(|_| "fetch failed".to_string())?;
        if !out.status.success() {
            return Err("fetch failed".into());
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let (body, code) = text.rsplit_once('\n').ok_or("fetch failed")?;
        let status = code.trim().parse::<u16>().map_err(|_| "fetch failed".to_string())?;
        Ok(WebReply { status, body: body.to_string() })
    }
}

// ---------------------------------------------------------------- downloads
//
// The model shop's downloads ask the web through `Fetch`: one request at a time, redirects not followed (the shop
// follows them itself and checks every host as Node does), the body read as it comes. `Curl` is the real one (https
// only, through the computer's curl); `Plain` speaks plain HTTP/1.1 to a server on this computer, for tests and their
// fake servers. Neither has a whole-request timeout: a download is stopped by its own quiet guard or by Pause and
// Cancel, through a `Cut`.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

/// A way to stop a request that is under way: every hook runs once when it is cut (a hook added after runs at once).
#[derive(Default)]
pub struct Cut {
    done: Mutex<bool>,
    hooks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl Cut {
    pub fn new() -> Arc<Cut> {
        Arc::new(Cut::default())
    }
    pub fn cut(&self) {
        *self.done.lock().unwrap() = true;
        let hooks = std::mem::take(&mut *self.hooks.lock().unwrap());
        for h in hooks {
            h();
        }
    }
    pub fn is_cut(&self) -> bool {
        *self.done.lock().unwrap()
    }
    pub fn on_cut(&self, f: impl FnOnce() + Send + 'static) {
        let done = self.done.lock().unwrap();
        if *done {
            drop(done);
            f();
        } else {
            self.hooks.lock().unwrap().push(Box::new(f));
        }
    }
}

/// One answer: status, headers (names in lower case) and the body as it comes.
pub struct Opened {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read + Send>,
}

impl Opened {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

pub trait Fetch: Send + Sync {
    /// One request (GET or HEAD), redirects not followed. Err(why) when no answer came at all (Node's fetch throwing).
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String>;
}

/// Status line and headers, up to the blank line. HTTP/2 ("HTTP/2 200") and HTTP/1.x alike; a 1xx block is skipped.
fn read_head(r: &mut dyn BufRead) -> Result<(u16, Vec<(String, String)>), String> {
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("fetch failed".into());
        }
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or("fetch failed")?;
        let mut headers = Vec::new();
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
        if (100..200).contains(&status) {
            continue;
        }
        return Ok((status, headers));
    }
}

/// The real web, through curl (Windows 10 and newer, macOS and nearly every Linux have it): https only, the
/// computer's own proxy settings, a connect timeout and nothing more.
pub struct Curl;

struct CurlBody {
    child: Arc<Mutex<std::process::Child>>,
    out: BufReader<std::process::ChildStdout>,
}

impl Read for CurlBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.out.read(buf)?;
        if n == 0 {
            // The end: curl says whether the whole answer came.
            let status = self.child.lock().unwrap().wait()?;
            if !status.success() {
                return Err(std::io::Error::other("the download was cut off"));
            }
        }
        Ok(n)
    }
}

impl Drop for CurlBody {
    fn drop(&mut self) {
        let mut c = self.child.lock().unwrap();
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl Fetch for Curl {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        if !url.starts_with("https://") {
            return Err("only https addresses are asked".into());
        }
        let mut c = std::process::Command::new("curl");
        c.args(["-sS", "--proto", "=https", "--connect-timeout", &CONNECT.as_secs().to_string()]);
        // The headers come first on standard output: -I for a HEAD, -D - (dump them, then the body) for a GET.
        if method == "HEAD" {
            c.arg("-I");
        } else {
            c.args(["-D", "-"]);
        }
        for (k, v) in headers {
            c.arg("-H").arg(format!("{k}: {v}"));
        }
        c.arg("--").arg(url);
        let mut child = c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|_| "fetch failed".to_string())?;
        let out = child.stdout.take().ok_or("fetch failed")?;
        let child = Arc::new(Mutex::new(child));
        let k = child.clone();
        cut.on_cut(move || {
            let _ = k.lock().unwrap().kill();
        });
        let mut body = CurlBody { child, out: BufReader::new(out) };
        let (status, headers) = read_head(&mut body.out)?;
        Ok(Opened { status, headers, body: Box::new(body) })
    }
}

/// Plain HTTP/1.1 to a server on this computer (http://127.0.0.1:port/...): tests and their fake servers.
pub struct Plain;

struct PlainBody {
    r: BufReader<std::net::TcpStream>,
    left: Option<u64>,
    /// A chunked answer: the bytes left in this chunk, and whether the last chunk has come.
    chunked: Option<(u64, bool)>,
}

impl PlainBody {
    /// The next chunk's size line (and the line end after the chunk before it).
    fn next_chunk(&mut self) -> std::io::Result<u64> {
        loop {
            let mut line = String::new();
            if self.r.read_line(&mut line)? == 0 {
                return Err(std::io::Error::other("the answer was cut off"));
            }
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            let hex = t.split(';').next().unwrap_or("").trim();
            return u64::from_str_radix(hex, 16).map_err(|_| std::io::Error::other("a chunk size that isn't one"));
        }
    }
}

impl Read for PlainBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some((left, done)) = self.chunked {
            if done {
                return Ok(0);
            }
            let left = if left == 0 { self.next_chunk()? } else { left };
            if left == 0 {
                self.chunked = Some((0, true));
                return Ok(0);
            }
            let want = (left as usize).min(buf.len());
            let n = self.r.read(&mut buf[..want])?;
            if n == 0 {
                return Err(std::io::Error::other("the answer was cut off"));
            }
            self.chunked = Some((left - n as u64, false));
            return Ok(n);
        }
        if self.left == Some(0) {
            return Ok(0);
        }
        let want = self.left.map(|l| (l as usize).min(buf.len())).unwrap_or(buf.len());
        let n = self.r.read(&mut buf[..want])?;
        if let Some(l) = self.left.as_mut() {
            if n == 0 {
                return Err(std::io::Error::other("the download was cut off"));
            }
            *l -= n as u64;
        }
        Ok(n)
    }
}

impl Plain {
    /// One request with a body (the Lab console's relay): as `open`, the body sent with its length.
    pub fn send(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Result<Opened, String> {
        let rest = url.strip_prefix("http://").ok_or("only http addresses here")?;
        let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
        if !(host.starts_with("127.0.0.1:") || host.starts_with("localhost:")) {
            return Err("only this computer is asked".into());
        }
        let addr: std::net::SocketAddr = host.replace("localhost", "127.0.0.1").parse().map_err(|_| "fetch failed".to_string())?;
        let mut s = std::net::TcpStream::connect_timeout(&addr, CONNECT).map_err(|_| "fetch failed".to_string())?;
        let k = s.try_clone().map_err(|e| e.to_string())?;
        cut.on_cut(move || {
            let _ = k.shutdown(std::net::Shutdown::Both);
        });
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() || !matches!(method, "GET" | "HEAD") {
            req.push_str(&format!("content-length: {}\r\n", body.len()));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).and_then(|_| s.write_all(body)).map_err(|_| "fetch failed".to_string())?;
        let mut r = BufReader::new(s);
        let (status, headers) = read_head(&mut r)?;
        let chunked = headers.iter().any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
        let left = if method == "HEAD" || status == 204 || status == 304 { Some(0) } else { headers.iter().rev().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()) };
        Ok(Opened { status, headers, body: Box::new(PlainBody { r, left, chunked: (chunked && method != "HEAD").then_some((0, false)) }) })
    }
}

impl Curl {
    /// One request with a body to an https address (the Lab console's relay to a rented card): headers and body go to
    /// curl in its config on standard input, never on the command line, so a key a tool sends never shows in the
    /// process list. A connect timeout only.
    pub fn send(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Result<Opened, String> {
        if !url.starts_with("https://") {
            return Err("only https addresses are asked".into());
        }
        let q = |s: &str| {
            let mut o = String::from("\"");
            for c in s.chars() {
                match c {
                    '\\' => o.push_str("\\\\"),
                    '"' => o.push_str("\\\""),
                    '\n' => o.push_str("\\n"),
                    '\r' => o.push_str("\\r"),
                    '\t' => o.push_str("\\t"),
                    c => o.push(c),
                }
            }
            o.push('"');
            o
        };
        let mut conf = format!("request = {}\nurl = {}\n", q(method), q(url));
        for (k, v) in headers {
            conf.push_str(&format!("header = {}\n", q(&format!("{k}: {v}"))));
        }
        if !matches!(method, "GET" | "HEAD") {
            conf.push_str(&format!("data-binary = {}\n", q(&String::from_utf8_lossy(body))));
        }
        let mut c = std::process::Command::new("curl");
        c.args(["-sS", "-N", "--proto", "=https", "--connect-timeout", &CONNECT.as_secs().to_string(), "-D", "-", "--config", "-"]);
        let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|_| "fetch failed".to_string())?;
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(conf.as_bytes());
        }
        let out = child.stdout.take().ok_or("fetch failed")?;
        let child = Arc::new(Mutex::new(child));
        let k = child.clone();
        cut.on_cut(move || {
            let _ = k.lock().unwrap().kill();
        });
        let mut body = CurlBody { child, out: BufReader::new(out) };
        let (status, headers) = read_head(&mut body.out)?;
        Ok(Opened { status, headers, body: Box::new(body) })
    }
}

impl Fetch for Plain {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        let rest = url.strip_prefix("http://").ok_or("only http addresses here")?;
        let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
        if !(host.starts_with("127.0.0.1:") || host.starts_with("localhost:")) {
            return Err("only this computer is asked".into());
        }
        let addr: std::net::SocketAddr = host.replace("localhost", "127.0.0.1").parse().map_err(|_| "fetch failed".to_string())?;
        let mut s = std::net::TcpStream::connect_timeout(&addr, CONNECT).map_err(|_| "fetch failed".to_string())?;
        let k = s.try_clone().map_err(|e| e.to_string())?;
        cut.on_cut(move || {
            let _ = k.shutdown(std::net::Shutdown::Both);
        });
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).map_err(|_| "fetch failed".to_string())?;
        let mut r = BufReader::new(s);
        let (status, headers) = read_head(&mut r)?;
        let left = if method == "HEAD" { Some(0) } else { headers.iter().rev().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()) };
        Ok(Opened { status, headers, body: Box::new(PlainBody { r, left, chunked: None }) })
    }
}
