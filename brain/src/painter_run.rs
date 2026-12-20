// Bob's painter at work: sd-server kept with a model loaded (painter-server.js load, paintOnce and stopProcess) and
// sd-cli for one picture or clip (painter.js paint), started through `Outside` (runner.rs) with what painter.rs builds.
// `paint` is the front door (PainterServer.paint): sd-server first, one fresh start if it crashes or won't load, sd-cli
// for that picture if it still fails. sd-server's API is asked over plain HTTP on this computer, with a connect timeout
// and a read limit on each answer; no call to it has a whole-request timeout.
//
// Lightsmith difference: sd-server is stopped once each picture or clip is made, so the chat brain always gets the
// whole card back. Node keeps it loaded for a grace time (the idle unload, "Make another picture?") and has the
// engine launcher make room for a brain (yieldFor); neither is ported. Not ported either: the graphics-card checks
// around sd-server (its memory, the headroom before a brain loads) and stopping an sd-server left over from a crash.

use crate::js::{self, get};
use crate::outside::Outside;
use crate::painter::{self, Ask};
use crate::runner::{tail, Kid};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The way to start the painter's programs: the outside world and the environment they get.
#[derive(Clone, Copy)]
pub struct Way<'a> {
    pub outside: &'a dyn Outside,
    pub env: &'a BTreeMap<String, String>,
}

fn sd(cfg: &Value) -> Value {
    cfg.get("painter").and_then(|p| p.get("sdcpp")).cloned().unwrap_or(json!({}))
}

fn painter_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "painterDir")))
}

/// painter.js checkOutput on a file: its first 16 bytes.
pub fn check_file(file: &Path, kind: &str) -> Result<(), String> {
    let mut buf = [0u8; 16];
    let n = std::fs::File::open(file).and_then(|mut f| f.read(&mut buf)).map_err(|_| "the file is missing".to_string())?;
    painter::check_output(&buf[..n], kind)
}

/// What the painter made: the file and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Painted {
    pub file: PathBuf,
    pub name: String,
}

/// The last "n/total -" counter in a piece of sd-cli's output (painter.js onData).
pub fn progress_in(t: &str) -> Option<(f64, f64)> {
    let re = regex::Regex::new(r"(\d+)/(\d+)\s*-").ok()?;
    let c = re.captures_iter(t).last()?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// painter.js paint: sd-cli run once to the end. `day` is the UTC date and `id` a random id (the file's name), `seed`
/// the picture's seed. `stop` is the Stop button; `progress` hears each step counter as it comes.
#[allow(clippy::too_many_arguments)]
pub fn paint_cli(way: Way, cfg: &Value, kind: &str, ask: &Ask, day: &str, id: &str, seed: u32, stop: &AtomicBool, progress: &dyn Fn(f64, f64)) -> Result<Painted, String> {
    let s = sd(cfg);
    let out = painter::out_file(cfg, kind, day, id);
    let args = painter::cli_args(cfg, kind, ask, &out, seed, false)?;
    let exe = js::string_or_empty(get(&s, "exe"));
    let secs = js::number(get(&s, "timeoutSeconds"));
    let secs = if secs > 0.0 { secs } else if kind == "video" { 1800.0 } else { 300.0 };
    let _ = std::fs::create_dir_all(painter_dir(cfg));
    let cut = crate::outside::Cut::new();
    let done = AtomicBool::new(false);
    let ran = std::thread::scope(|sc| {
        // The Stop button and the time limit both end it (child.kill()).
        sc.spawn(|| {
            let until = Instant::now() + Duration::from_secs_f64(secs);
            while !done.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) || Instant::now() > until {
                    cut.cut();
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let run = crate::runner::StreamRun { cwd: None, env: way.env, input: b"", cut: &cut, keep: 4000 };
        let r = way.outside.stream(&exe, &args, &run, &mut |t| {
            if let Some((n, total)) = progress_in(t) {
                progress(n, total);
            }
        });
        done.store(true, Ordering::SeqCst);
        r
    });
    let ran = ran.map_err(|e| format!("Couldn't start the painter ({e}). Check painter.sdcpp.exe in config.json."))?;
    if stop.load(Ordering::SeqCst) {
        return Err("Stopped.".into());
    }
    let log = tail(&ran.tail, 4000);
    // Some builds pick their own extension for a clip: the newest file that starts with the name asked for.
    let base = Path::new(&out).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = painter_dir(cfg);
    let mut made: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&base)).map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path())).collect())
        .unwrap_or_default();
    if ran.code != Some(0) || made.is_empty() {
        return Err(format!("The painter failed (code {}). Last output: {}", ran.code.map_or("null".into(), |c| c.to_string()), tail(&log, 500)));
    }
    made.sort_by_key(|m| std::cmp::Reverse(m.0));
    let file = made.remove(0).1;
    if let Err(why) = check_file(&file, kind) {
        return Err(format!("The painter finished but {why}. Last output: {}", tail(&log, 300)));
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Painted { file, name })
}

/// A painter error with Node's code (painter-server.js CODES).
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub code: &'static str,
    pub message: String,
    /// sd-server died or hung during it.
    pub crashed: bool,
    /// sd-server said it was busy (429).
    pub busy: bool,
}

fn fail(code: &'static str, message: String) -> Failed {
    Failed { code, message, crashed: false, busy: false }
}

/// GET on sd-server: (status, JSON body or null).
pub fn get_json(port: u16, path: &str, connect: Duration) -> Option<(u16, Value)> {
    http(port, "GET", path, None, connect)
}

/// painter-server.js probe: sd-server's own word on its model.
pub fn probe(port: u16) -> (String, Option<String>) {
    match get_json(port, "/sdcpp/v1/models/status", Duration::from_secs(3)) {
        None => ("down".into(), None),
        Some((404, _)) => ("noapi".into(), None),
        Some((503, _)) => ("loading".into(), None),
        Some((st, body)) => {
            let state = body.get("state").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| if (200..300).contains(&st) { "ready".into() } else { "down".into() });
            (state, body.get("error").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))))
        }
    }
}

/// sd-server kept with one kind of model loaded.
pub struct SdServer {
    pub kid: Option<Box<dyn Kid>>,
    pub port: u16,
    pub kind: String,
    /// How often its status is asked while it loads.
    pub poll: Duration,
}

impl Default for SdServer {
    fn default() -> Self {
        SdServer { kid: None, port: 0, kind: String::new(), poll: Duration::from_millis(400) }
    }
}

impl SdServer {
    /// painter-server.js load: sd-server started on `port` with the kind's model, waited for until it says ready.
    pub fn load(&mut self, way: Way, cfg: &Value, kind: &str, port: u16) -> Result<(), Failed> {
        let exe = painter::server_exe(cfg).ok_or_else(|| fail("painter_unavailable", "sd-server is not available.".into()))?;
        self.stop();
        let args = painter::server_args(cfg, kind, port, false).map_err(|e| fail("painter_unavailable", e))?;
        let data = PathBuf::from(js::string_or_empty(get(cfg, "dataDir")));
        let _ = std::fs::write(data.join("sd-server-args.txt"), painter::args_line(&exe, &args));
        let kid = way.outside.keep(&exe, &args, way.env).map_err(|e| fail("painter_load_failed", format!("Couldn't start sd-server ({e}).")))?;
        let _ = std::fs::write(data.join("sd-server.pid"), kid.pid().to_string());
        self.kid = Some(kid);
        self.port = port;
        self.kind = kind.to_string();
        let s = sd(cfg);
        let secs = js::number(get(&s, "loadTimeoutSeconds"));
        let deadline = Duration::from_secs_f64(if secs > 0.0 { secs } else { 300.0 });
        let since = Instant::now();
        let r = loop {
            let kid = self.kid.as_mut().expect("just started");
            if kid.ended().is_some() {
                break Err(fail("painter_load_failed", format!("sd-server stopped while loading the {kind} model. Last output: {}", tail(&kid.log(), 500))));
            }
            let (state, error) = probe(port);
            match state.as_str() {
                "ready" => break Ok(()),
                "noapi" => break Err(fail("painter_unavailable", "This sd-server build is too old (no /sdcpp/v1 API); pictures will use sd-cli.".into())),
                "error" => break Err(fail("painter_load_failed", format!("sd-server couldn't load the {kind} model: {}", error.unwrap_or_else(|| tail(&kid.log(), 300))))),
                "empty" if since.elapsed() > Duration::from_secs(15) => {
                    break Err(fail("painter_load_failed", format!("sd-server started without the {kind} model loaded. Last output: {}", tail(&kid.log(), 300))))
                }
                _ => {}
            }
            if since.elapsed() > deadline {
                break Err(fail("painter_timeout", format!("The {kind} model took too long to load.")));
            }
            std::thread::sleep(self.poll);
        };
        if r.is_err() {
            self.stop();
        }
        r
    }

    /// Whether it is running and says its model is ready.
    pub fn ready(&mut self) -> bool {
        self.kid.as_mut().is_some_and(|k| k.ended().is_none()) && probe(self.port).0 == "ready"
    }

    /// painter-server.js stopProcess: stopped and waited for.
    pub fn stop(&mut self) {
        if let Some(mut k) = self.kid.take() {
            k.stop();
        }
    }

    fn alive(&mut self) -> bool {
        self.kid.as_mut().is_some_and(|k| k.ended().is_none())
    }

    /// painter-server.js paintOnce: one picture or clip through sd-server, loaded first when it isn't ready with this
    /// kind of model. Err with Node's code; `crashed` when sd-server died or hung during it.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_once(&mut self, way: Way, cfg: &Value, kind: &str, ask: &Ask, seed: u32, day: &str, id: &str, port: u16, stop: &AtomicBool, progress: &dyn Fn(f64, f64)) -> Result<Painted, Failed> {
        if !(self.kind == kind && self.ready()) {
            self.load(way, cfg, kind, port)?;
        }
        let video = kind == "video";
        let what = if video { "clip" } else { "picture" };
        let body = painter::request_for(cfg, kind, ask, seed, false, &|f| std::fs::read(f).unwrap_or_default());
        let path = format!("/sdcpp/v1/{}", if video { "vid_gen" } else { "img_gen" });
        let Some((status, job)) = http(self.port, "POST", &path, Some(&body), Duration::from_secs(3)) else {
            let up = self.alive();
            return Err(Failed { code: "painter_load_failed", message: format!("sd-server didn't take the job (fetch failed)."), crashed: !up, busy: false });
        };
        if status == 429 {
            return Err(Failed { code: "painter_load_failed", message: "sd-server is busy.".into(), crashed: false, busy: true });
        }
        let job_id = job.get("id").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)));
        let Some(job_id) = job_id.filter(|_| (200..300).contains(&status)) else {
            let shown = job.get("error").filter(|v| js::truthy(Some(v))).cloned().unwrap_or(job.clone());
            return Err(fail("painter_load_failed", format!("sd-server refused the job ({status}): {}", js::slice(&serde_json::to_string(&shown).unwrap_or_default(), 300))));
        };
        let s = sd(cfg);
        let secs = js::number(get(&s, "timeoutSeconds"));
        let until = Instant::now() + Duration::from_secs_f64(if secs > 0.0 { secs } else if video { 1800.0 } else { 300.0 });
        let job_path = format!("/sdcpp/v1/jobs/{job_id}");
        let cancel = |port: u16| {
            let _ = http(port, "POST", &format!("{job_path}/cancel"), Some(&json!({})), Duration::from_secs(3));
        };
        let mut misses = 0;
        loop {
            if stop.load(Ordering::SeqCst) {
                cancel(self.port);
                // A cancelled job should say so within a few seconds; if sd-server doesn't, it's stuck: stop it.
                let mut done = false;
                for _ in 0..20 {
                    std::thread::sleep(Duration::from_millis(250));
                    if let Some((_, r)) = get_json(self.port, &job_path, Duration::from_secs(3)) {
                        if ["cancelled", "failed", "completed"].contains(&r["status"].as_str().unwrap_or("")) {
                            done = true;
                            break;
                        }
                    }
                }
                if !done {
                    self.stop();
                }
                return Err(fail("stopped", "Stopped.".into()));
            }
            if Instant::now() > until {
                cancel(self.port);
                self.stop();
                return Err(fail("painter_timeout", format!("The {what} took too long.")));
            }
            if !self.alive() {
                let log = self.kid.as_ref().map(|k| tail(&k.log(), 300)).unwrap_or_default();
                return Err(Failed { code: "painter_load_failed", message: format!("sd-server stopped in the middle of the {what}. {log}"), crashed: true, busy: false });
            }
            let Some((st, j)) = get_json(self.port, &job_path, Duration::from_secs(3)) else {
                // Alive but not answering for 30 s: hung. Stop it so it can be started fresh.
                misses += 1;
                if misses > 60 {
                    self.stop();
                    return Err(Failed { code: "painter_load_failed", message: "sd-server stopped answering.".into(), crashed: true, busy: false });
                }
                std::thread::sleep(self.poll.min(Duration::from_millis(500)));
                continue;
            };
            misses = 0;
            if st == 404 || st == 410 {
                return Err(Failed { code: "painter_load_failed", message: "sd-server lost the job.".into(), crashed: true, busy: false });
            }
            let (step, total) = (js::number(j.pointer("/preview/step")), js::number(j.pointer("/preview/total_steps")));
            if step > 0.0 && total > 0.0 {
                progress(step, total);
            }
            match j["status"].as_str().unwrap_or("") {
                "completed" => return save(cfg, kind, j.get("result").unwrap_or(&json!({})), day, id),
                "failed" => {
                    let m = j.pointer("/error/message").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "unknown error".into());
                    return Err(fail("painter_load_failed", format!("sd-server couldn't make it: {m}")));
                }
                "cancelled" => return Err(fail("stopped", "Stopped.".into())),
                _ => {}
            }
            std::thread::sleep(self.poll.min(Duration::from_millis(500)));
        }
    }
}

/// painter-server.js save: the file sd-server sent back (base64), written to painterDir and checked.
fn save(cfg: &Value, kind: &str, result: &Value, day: &str, id: &str) -> Result<Painted, Failed> {
    let video = kind == "video";
    let b64 = if video { result.get("b64_json") } else { result.pointer("/images/0/b64_json") };
    let b64 = b64.and_then(Value::as_str).filter(|b| !b.is_empty()).ok_or_else(|| fail("painter_load_failed", "sd-server finished but sent no file.".into()))?;
    let s = sd(cfg);
    let ext = if !video {
        "png".to_string()
    } else if js::truthy(result.get("output_format")) {
        js::string(result.get("output_format"))
    } else if js::truthy(get(&s, "videoFormat")) {
        js::string(get(&s, "videoFormat"))
    } else {
        "webm".into()
    };
    let name = format!("{day}-{}.{ext}", js::slice(id, 8));
    let dir = painter_dir(cfg);
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(&name);
    let bytes = crate::crypto::base64_decode(b64);
    std::fs::write(&file, bytes).map_err(|e| fail("painter_load_failed", format!("Couldn't save the {kind}: {e}")))?;
    if let Err(why) = check_file(&file, kind) {
        let _ = std::fs::remove_file(&file);
        return Err(fail("painter_load_failed", format!("sd-server finished but {why}.")));
    }
    Ok(Painted { file, name })
}

/// A free port on this computer for sd-server (Node lets the system pick one the same way).
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").ok().and_then(|l| l.local_addr().ok()).map_or(0, |a| a.port())
}

/// painter-server.js paint, the painter's front door: sd-server first (when there is one), one fresh start if it
/// crashed, hung or refused, sd-cli for this picture if it still fails. Only Stop, a time-out, or sd-cli failing too,
/// reaches the caller. sd-server is stopped at the end (Lightsmith; see the top of this file).
#[allow(clippy::too_many_arguments)]
pub fn paint(way: Way, cfg: &Value, kind: &str, ask: &Ask, day: &str, id: &str, seed: u32, stop: &AtomicBool, progress: &dyn Fn(f64, f64), log: &dyn Fn(&str)) -> Result<Painted, String> {
    if painter::server_exe(cfg).is_some() {
        let mut sv = SdServer::default();
        let mut last: Option<Failed> = None;
        let mut attempt = 0;
        while attempt < 2 {
            attempt += 1;
            match sv.paint_once(way, cfg, kind, ask, seed, day, id, free_port(), stop, progress) {
                Ok(p) => {
                    sv.stop();
                    return Ok(p);
                }
                Err(e) => {
                    if e.code == "stopped" || stop.load(Ordering::SeqCst) {
                        sv.stop();
                        return Err("Stopped.".into());
                    }
                    log(&format!("sd-server: {}", e.message));
                    let end = e.code == "painter_unavailable" || e.code == "painter_timeout";
                    let busy = e.busy;
                    last = Some(e);
                    if end {
                        break;
                    }
                    if busy {
                        std::thread::sleep(Duration::from_secs(2));
                        attempt -= 1;
                        continue;
                    }
                    // Crashed, hung or refused: start fresh once.
                    sv.stop();
                }
            }
        }
        sv.stop();
        if let Some(e) = last.as_ref().filter(|e| e.code == "painter_timeout") {
            return Err(e.message.clone());
        }
        log(&format!("using sd-cli for this {} ({})", if kind == "video" { "clip" } else { "picture" }, last.map_or("sd-server unavailable".into(), |e| e.message)));
    }
    paint_cli(way, cfg, kind, ask, day, id, seed, stop, progress)
}

/// One HTTP call to sd-server on this computer: (status, JSON body or null).
fn http(port: u16, method: &str, path: &str, body: Option<&Value>, connect: Duration) -> Option<(u16, Value)> {
    let b = body.map(|b| serde_json::to_vec(b).unwrap_or_default());
    let (status, body) = local(&format!("127.0.0.1:{port}"), method, path, b.as_deref(), connect)?;
    Some((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// One plain HTTP call to a program on this computer (`addr` is "127.0.0.1:port"): (status, body). A JSON body when
/// one is given. Connect timeout, and a 30-second limit on each read so a wedged socket can't hold the caller; never a
/// limit on the whole call. A chunked answer is put back together.
pub fn local(addr: &str, method: &str, path: &str, body: Option<&[u8]>, connect: Duration) -> Option<(u16, Vec<u8>)> {
    let a: SocketAddr = addr.parse().ok()?;
    let mut s = TcpStream::connect_timeout(&a, connect).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let head = match body {
        Some(b) => format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()),
        None => String::new(),
    };
    s.write_all(format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{head}Connection: close\r\n\r\n").as_bytes()).ok()?;
    if let Some(b) = body {
        s.write_all(b).ok()?;
    }
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    split_http(&got)
}

/// An HTTP answer's status and body (a chunked body put back together).
pub fn split_http(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..at]).to_string();
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let mut body = raw[at + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = Vec::new();
        let mut rest = &body[..];
        while let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") {
            let size = usize::from_str_radix(String::from_utf8_lossy(&rest[..nl]).split(';').next().unwrap_or("").trim(), 16).ok()?;
            if size == 0 {
                break;
            }
            let from = nl + 2;
            out.extend_from_slice(rest.get(from..from + size)?);
            rest = rest.get(from + size + 2..).unwrap_or(&[]);
        }
        body = out;
    }
    Some((status, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Brain;
    use crate::outside::{Outside, WebReply};
    use crate::runner::Ran;
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct FakeKid {
        ended: Arc<Mutex<Option<Option<i32>>>>,
    }
    impl Kid for FakeKid {
        fn send(&mut self, _t: &str) -> bool {
            true
        }
        fn line(&mut self, _w: Duration) -> Option<String> {
            None
        }
        fn ended(&mut self) -> Option<Option<i32>> {
            *self.ended.lock().unwrap()
        }
        fn err(&self) -> String {
            String::new()
        }
        fn log(&self) -> String {
            "loading model\nout of memory".into()
        }
        fn pid(&self) -> u32 {
            4242
        }
        fn stop(&mut self) {
            *self.ended.lock().unwrap() = Some(None);
        }
    }

    struct Fake {
        ran: fn(&[String]) -> Ran,
        /// Each sd-server started ends at once, with code 1.
        dies: Mutex<bool>,
        started: Mutex<Vec<Vec<String>>>,
    }
    impl Outside for Fake {
        fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
            None
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no web in tests".into())
        }
        fn stream(&self, _e: &str, args: &[String], _run: &crate::runner::StreamRun, on_text: &mut dyn FnMut(&str)) -> Result<crate::runner::Streamed, String> {
            self.started.lock().unwrap().push(args.to_vec());
            let r = (self.ran)(args);
            let t = format!("{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
            on_text(&t);
            Ok(crate::runner::Streamed { code: r.code, tail: t })
        }
        fn keep(&self, _e: &str, args: &[String], _env: &BTreeMap<String, String>) -> Result<Box<dyn Kid>, String> {
            self.started.lock().unwrap().push(args.to_vec());
            let ended = if *self.dies.lock().unwrap() { Some(Some(1)) } else { None };
            Ok(Box::new(FakeKid { ended: Arc::new(Mutex::new(ended)) }))
        }
    }

    fn setup(tag: &str, ran: fn(&[String]) -> Ran) -> (Brain, Value, PathBuf, Arc<Fake>) {
        let root = std::env::temp_dir().join(format!("ls-paint-run-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let painter_dir = root.join("painter");
        std::fs::create_dir_all(&painter_dir).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        for f in ["sd-cli", "sd-server", "z.gguf", "ae.safetensors", "llm.gguf"] {
            std::fs::write(root.join(f), b"made-up").unwrap();
        }
        let p = |f: &str| js::ps(&root.join(f));
        let cfg = json!({
            "painterDir": js::ps(&painter_dir), "dataDir": p("data"),
            "painter": { "sdcpp": { "exe": p("sd-cli"), "picture": { "diffusionModel": p("z.gguf"), "vae": p("ae.safetensors"), "llm": p("llm.gguf"), "steps": 8 } } }
        });
        let fake = Arc::new(Fake { ran, dies: Mutex::new(false), started: Mutex::new(vec![]) });
        let h = crate::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(p("config.json")),
            "BOB_AGENT_DIR" => Some(p("home")),
            _ => None,
        })
        .unwrap();
        let mut b = Brain::with_machine(h, crate::Machine::test());
        b.outside = fake.clone();
        (b, cfg, root, fake)
    }

    fn way(b: &Brain) -> Way<'_> {
        Way { outside: b.outside.as_ref(), env: &b.machine.env }
    }

    fn out_of(args: &[String]) -> String {
        args[args.iter().position(|a| a == "-o").unwrap() + 1].clone()
    }

    #[test]
    fn sd_cli_paints_and_its_file_is_checked() {
        let (b, cfg, root, fake) = setup("cli", |args| {
            std::fs::write(out_of(args), [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0]).unwrap();
            Ran { code: Some(0), ..Default::default() }
        });
        let ask = Ask { prompt: "a lighthouse".into(), ..Default::default() };
        let r = paint_cli(way(&b), &cfg, "picture", &ask, "2026-12-03", "abcdef1234", 7, &AtomicBool::new(false), &|_, _| {}).unwrap();
        assert_eq!(r.name, "2026-12-03-abcdef12.png");
        let args = fake.started.lock().unwrap()[0].clone();
        assert!(args.windows(2).any(|w| w == ["-p", "a lighthouse"]) && args.windows(2).any(|w| w == ["-s", "7"]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_cli_failing_says_why_in_nodes_words() {
        let (b, cfg, root, _) = setup("cli-fail", |_| Ran { code: Some(1), stdout: b"step 1/8 -".to_vec(), stderr: b"\nout of memory".to_vec() });
        let ask = Ask { prompt: "x".into(), ..Default::default() };
        let e = paint_cli(way(&b), &cfg, "picture", &ask, "2026-12-03", "abcdef12", 1, &AtomicBool::new(false), &|_, _| {}).unwrap_err();
        assert_eq!(e, "The painter failed (code 1). Last output: step 1/8 -\nout of memory");
        let (b, cfg, root2, _) = setup("cli-bad", |args| {
            std::fs::write(out_of(args), b"not a picture").unwrap();
            Ran { code: Some(0), stdout: b"done".to_vec(), ..Default::default() }
        });
        let e = paint_cli(way(&b), &cfg, "picture", &ask, "2026-12-03", "abcdef12", 1, &AtomicBool::new(false), &|_, _| {}).unwrap_err();
        assert_eq!(e, "The painter finished but it isn't a picture file. Last output: done");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&root2);
    }

    /// A stand-in for sd-server's API on a free port, answering each status ask with the next of `answers`.
    fn api(answers: Vec<&'static str>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (i, s) in l.incoming().flatten().enumerate() {
                let mut s = s;
                // The whole request (head, then as much body as it says) before answering: closing on a client still
                // sending its body resets the connection, and the client sees no answer.
                let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    got.extend_from_slice(&buf[..n]);
                    if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&got[..i]).to_lowercase();
                        let len = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        if got.len() >= i + 4 + len {
                            break;
                        }
                    }
                }
                let a = answers[i.min(answers.len() - 1)];
                let (code, body) = a.split_once(' ').unwrap();
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        port
    }

    #[test]
    fn sd_server_is_waited_for_until_its_model_is_ready() {
        let (b, cfg, root, fake) = setup("server", |_| Ran::default());
        let port = api(vec!["503 {}", r#"200 {"state":"loading"}"#, r#"200 {"state":"ready"}"#]);
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        sv.load(way(&b), &cfg, "picture", port).unwrap();
        assert!(sv.ready());
        let args = fake.started.lock().unwrap()[0].clone();
        assert_eq!(args[args.len() - 4..], ["--listen-ip".to_string(), "127.0.0.1".into(), "--listen-port".into(), port.to_string()]);
        let line = std::fs::read_to_string(root.join("data").join("sd-server-args.txt")).unwrap();
        assert!(line.replace("\r\n", "\n").ends_with(&format!("--listen-port {port}\n")));
        assert_eq!(std::fs::read_to_string(root.join("data").join("sd-server.pid")).unwrap(), "4242");
        sv.stop();
        assert!(sv.kid.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_server_failing_to_load_is_stopped_with_nodes_words() {
        let (b, cfg, root, _) = setup("server-err", |_| Ran::default());
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        let e = sv.load(way(&b), &cfg, "picture", api(vec![r#"200 {"state":"error","error":"bad weights"}"#])).unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("painter_load_failed", "sd-server couldn't load the picture model: bad weights"));
        assert!(sv.kid.is_none(), "stopped after failing");
        let e = sv.load(way(&b), &cfg, "picture", api(vec!["404 {}"])).unwrap_err();
        assert_eq!(e.code, "painter_unavailable");
        let e = sv.load(way(&b), &cfg, "video", 1).unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("painter_unavailable", "No video model is set for the painter."));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_server_that_dies_while_loading_gives_its_last_output() {
        let (b, cfg, root, fake) = setup("server-died", |_| Ran::default());
        *fake.dies.lock().unwrap() = true;
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        let e = sv.load(way(&b), &cfg, "picture", api(vec!["503 {}"])).unwrap_err();
        assert_eq!(e.message, "sd-server stopped while loading the picture model. Last output: loading model\nout of memory");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_server_paints_through_its_api_and_the_file_is_kept() {
        let (b, cfg, root, _) = setup("server-paint", |_| Ran::default());
        let png = crate::storybook::base64(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0]);
        let done: &'static str = Box::leak(format!(r#"200 {{"status":"completed","result":{{"images":[{{"b64_json":"{png}"}}]}}}}"#).into_boxed_str());
        let port = api(vec![r#"200 {"state":"ready"}"#, r#"200 {"id":"j1"}"#, r#"200 {"status":"generating","preview":{"step":3,"total_steps":8}}"#, done]);
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        let ask = Ask { prompt: "a lighthouse".into(), ..Default::default() };
        let seen = std::sync::Mutex::new(vec![]);
        let p = sv.paint_once(way(&b), &cfg, "picture", &ask, 7, "2026-12-20", "abcdef1234", port, &AtomicBool::new(false), &|n, t| seen.lock().unwrap().push((n, t))).unwrap();
        assert_eq!(p.name, "2026-12-20-abcdef12.png");
        assert!(p.file.exists());
        assert_eq!(*seen.lock().unwrap(), vec![(3.0, 8.0)]);
        sv.stop();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_chunked_answer_is_put_back_together() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(split_http(raw), Some((200, b"{\"a\":1}".to_vec())));
    }
}
