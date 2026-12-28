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
    /// Runs a program that takes minutes and reports as it goes (uv, Bob's Python for the workshops: audio.js run,
    /// model3d.js runProg), each piece of its output handed to `on_text` as it comes (runner.rs stream). No time limit:
    /// `run.cut` stops it. Err is Node's words when it couldn't start; a fake that doesn't say otherwise has no such
    /// programs.
    fn stream(&self, exe: &str, _args: &[String], _run: &crate::runner::StreamRun, _on_text: &mut dyn FnMut(&str)) -> Result<crate::runner::Streamed, String> {
        Err(format!("spawn {exe} ENOENT"))
    }
    /// Runs a program with its argument line passed exactly as written (Windows' msiexec; runner.rs start_line), to its
    /// end or `timeout`.
    fn start_line(&self, exe: &str, _line: &str, _env: &BTreeMap<String, String>, _timeout: Duration) -> Result<crate::runner::Ran, String> {
        Err(format!("spawn {exe} ENOENT"))
    }
    /// Starts a program to keep (the voice worker, sd-server).
    fn keep(&self, exe: &str, _args: &[String], _env: &BTreeMap<String, String>) -> Result<Box<dyn crate::runner::Kid>, String> {
        Err(format!("spawn {exe} ENOENT"))
    }
    /// Starts a program and lets it go on by itself (Explorer, the system's opener, an update or removal window).
    /// false when it couldn't start; a fake that doesn't say otherwise starts nothing.
    fn launch(&self, _exe: &str, _args: &[String]) -> bool {
        false
    }
    /// Tells Lightsmith's window something (shell/window.rs: bring it to the front, open a file, copy text, close).
    /// false when no window is attached, as Node finds no bobWindow or bobShell outside Bob's own window.
    fn window(&self, _msg: &serde_json::Value) -> bool {
        false
    }
    /// Asks the window and waits up to `wait` for its answer (a folder picked); None with no window or no answer.
    fn window_ask(&self, _msg: &serde_json::Value, _wait: Duration) -> Option<serde_json::Value> {
        None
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

    fn stream(&self, exe: &str, args: &[String], run: &crate::runner::StreamRun, on_text: &mut dyn FnMut(&str)) -> Result<crate::runner::Streamed, String> {
        crate::runner::stream(exe, args, run, on_text)
    }

    fn start_line(&self, exe: &str, line: &str, env: &BTreeMap<String, String>, timeout: Duration) -> Result<crate::runner::Ran, String> {
        crate::runner::start_line(exe, line, env, timeout)
    }

    fn launch(&self, exe: &str, args: &[String]) -> bool {
        crate::shell::window::launch(exe, args)
    }

    fn window(&self, msg: &serde_json::Value) -> bool {
        crate::shell::window::tell(msg)
    }

    fn window_ask(&self, msg: &serde_json::Value, wait: Duration) -> Option<serde_json::Value> {
        crate::shell::window::ask(msg, wait)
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
    /// The same for Bob's web tools (fetch_page, web_search), which read http links as well as https ones.
    fn open_web(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        self.open(method, url, headers, cut)
    }
    /// A request for Bob's web tools that has a body (a POST) or carries a key (the backup search services): the
    /// address, headers and body never go on a command line. Err when this way to the web can't send one.
    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Result<Opened, String> {
        let _ = (method, url, headers, body, cut);
        Err("fetch failed".into())
    }
}

/// Status line and headers, up to the blank line. HTTP/2 ("HTTP/2 200") and HTTP/1.x alike; a 1xx block is skipped.
pub(crate) fn read_head(r: &mut dyn BufRead) -> Result<(u16, Vec<(String, String)>), String> {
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
    /// A body curl read from a file (a recording, or anything too long for its settings line), taken away at the end.
    sent: Option<SentFile>,
}

/// A request body written to a file only this account can read, for curl to send as it is (`data-binary = "@file"`):
/// curl's settings lines can't hold bytes that aren't text, nor more than a few megabytes. Gone when dropped.
struct SentFile(std::path::PathBuf);

impl SentFile {
    fn write(body: &[u8]) -> Result<SentFile, String> {
        let name: String = crate::agent::live::random_bytes(8).iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("lightsmith-send-{name}.bin"));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let sent = SentFile(path);
        o.open(&sent.0).and_then(|mut f| f.write_all(body)).map_err(|_| "fetch failed".to_string())?;
        Ok(sent)
    }
}

impl Drop for SentFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The longest body that goes on curl's settings line as text; a longer one, or one that isn't text, goes in a file.
const INLINE_BODY: usize = 64 * 1024;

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
        drop(c);
        self.sent.take(); // the body's file goes once curl has ended
    }
}

impl Fetch for Curl {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        if !url.starts_with("https://") {
            return Err("only https addresses are asked".into());
        }
        curl_open("=https", method, url, headers, cut)
    }

    fn open_web(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("fetch failed".into());
        }
        curl_open("=http,https", method, url, headers, cut)
    }

    /// The address, the headers and the body go to curl on its standard input (--config -), so a key in them is never
    /// on its command line, where other programs on the computer could read it.
    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Result<Opened, String> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("fetch failed".into());
        }
        let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t"));
        let mut conf = format!("url = {}\nrequest = {}\n", q(url), q(method));
        for (k, v) in headers {
            conf.push_str(&format!("header = {}\n", q(&format!("{k}: {v}"))));
        }
        let mut sent = None;
        if !body.is_empty() {
            match std::str::from_utf8(body) {
                Ok(text) if body.len() <= INLINE_BODY => conf.push_str(&format!("data-raw = {}\n", q(text))),
                _ => {
                    let f = SentFile::write(body)?;
                    conf.push_str(&format!("data-binary = {}\n", q(&format!("@{}", f.0.to_string_lossy()))));
                    sent = Some(f);
                }
            }
        }
        let mut c = std::process::Command::new("curl");
        c.args(["-sS", "-N", "--proto", "=http,https", "--connect-timeout", &CONNECT.as_secs().to_string(), "-D", "-", "--config", "-"]);
        let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|_| "fetch failed".to_string())?;
        {
            let mut stdin = child.stdin.take().ok_or("fetch failed")?;
            if stdin.write_all(conf.as_bytes()).is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return Err("fetch failed".into());
            }
        }
        let out = child.stdout.take().ok_or("fetch failed")?;
        let child = Arc::new(Mutex::new(child));
        let k = child.clone();
        cut.on_cut(move || {
            let _ = k.lock().unwrap().kill();
        });
        let mut body = CurlBody { child, out: BufReader::new(out), sent };
        let (status, headers) = read_head(&mut body.out)?;
        Ok(Opened { status, headers, body: Box::new(body) })
    }
}

fn curl_open(protos: &str, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
    let mut c = std::process::Command::new("curl");
    c.args(["-sS", "--proto", protos, "--connect-timeout", &CONNECT.as_secs().to_string()]);
    // The headers come first on standard output: -I for a HEAD, -D - (dump them, then the body) for a GET.
    if method == "HEAD" {
        c.arg("-I");
    } else {
        c.args(["-D", "-"]);
    }
    // The headers (a key among them, for a gated model) go in on standard input, never on the command line, where other
    // programs on the computer could read them.
    let lines: String = headers.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
    if !lines.is_empty() {
        c.args(["-H", "@-"]);
    }
    c.arg("--").arg(url);
    let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|_| "fetch failed".to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(lines.as_bytes());
    }
    let out = child.stdout.take().ok_or("fetch failed")?;
    let child = Arc::new(Mutex::new(child));
    let k = child.clone();
    cut.on_cut(move || {
        let _ = k.lock().unwrap().kill();
    });
    let mut body = CurlBody { child, out: BufReader::new(out), sent: None };
    let (status, headers) = read_head(&mut body.out)?;
    Ok(Opened { status, headers, body: Box::new(body) })
}

/// Plain HTTP/1.1 to a server on this computer (http://127.0.0.1:port/...): tests and their fake servers.
pub struct Plain;

/// A connection to a server on this computer that a cut ends while a read waits. Shutting the socket down from another
/// thread wakes a waiting read on Linux and Mac but not always on Windows, so each read waits at most a moment and
/// tries again until data comes or the cut is made. Nothing else limits how long a read may wait.
struct Wakeful {
    s: std::net::TcpStream,
    cut: Arc<Cut>,
}

impl Read for Wakeful {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.cut.is_cut() {
                return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "cut"));
            }
            match self.s.read(buf) {
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => continue,
                r => return r,
            }
        }
    }
}

struct PlainBody {
    r: BufReader<Wakeful>,
    left: Option<u64>,
}

impl Read for PlainBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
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

impl Fetch for Plain {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        self.send_web(method, url, headers, &[], cut)
    }

    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Result<Opened, String> {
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
        if !body.is_empty() {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        req.push_str("\r\n");
        let mut all = req.into_bytes();
        all.extend_from_slice(body);
        s.write_all(&all).map_err(|_| "fetch failed".to_string())?;
        let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(250)));
        let mut r = BufReader::new(Wakeful { s, cut: cut.clone() });
        let (status, headers) = read_head(&mut r)?;
        let left = if method == "HEAD" { Some(0) } else { headers.iter().rev().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()) };
        Ok(Opened { status, headers, body: Box::new(PlainBody { r, left }) })
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn headers_reach_the_server_through_standard_input() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            let mut s = l.accept().unwrap().0;
            let lines: Vec<String> = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|x| !x.is_empty()).collect();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").unwrap();
            lines
        });
        let mut o = curl_open("=http", "GET", &url, &[("Authorization".into(), "Bearer made-up".into()), ("X-Two".into(), "b".into())], &Cut::new()).unwrap();
        let mut t = String::new();
        o.body.read_to_string(&mut t).unwrap();
        assert_eq!((o.status, t.as_str()), (200, "ok"));
        let lines = got.join().unwrap();
        assert!(lines.contains(&"Authorization: Bearer made-up".to_string()) && lines.contains(&"X-Two: b".to_string()), "{lines:?}");
    }
}
