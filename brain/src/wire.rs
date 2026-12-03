// Talking to another Bob: plain HTTP/1.1 to his door ("100.64.0.2:7777", "192.168.1.20:7777" or "name.tailnet.ts.net:7777"),
// as Node's fetch does it in share-brains.js callAt, bob-net-pair.js and their callers. Every call goes through `Wire`,
// so tests pass `Loop`, which takes a made-up address to a fake Bob on 127.0.0.1 and refuses everything else: no test
// reaches another computer.
//
// Waiting: `wait` covers connecting and the answer's head only (Node's AbortSignal timeout, cleared once fetch has the
// headers); the body then comes as it comes, with no whole-request limit, stopped only by its `Cut`. Reads wake every
// tenth of a second to look at the cut and the head's time, so a stopped call ends on every system (a socket shut from
// another thread doesn't always wake a blocked read on Windows).

use crate::outside::{Cut, Opened};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub trait Wire: Send + Sync {
    /// One request to `at`. Err("timeout") when connecting or the head took longer than `wait`, Err("stopped") when cut,
    /// else Err with why no answer came (Node's fetch throwing).
    #[allow(clippy::too_many_arguments)]
    fn send(&self, at: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String>;
    /// wifi-tune.js tcpTrip: milliseconds to connect to host:port (a refusal is a trip too), or None when nothing
    /// answered within `wait`.
    fn trip(&self, host: &str, port: u16, wait: Duration) -> Option<f64>;
}

/// The real network.
pub struct Real;

impl Wire for Real {
    fn send(&self, at: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        let addrs: Vec<SocketAddr> = at.to_socket_addrs().map_err(|_| "fetch failed".to_string())?.collect();
        request(&addrs, at, method, path, headers, body, wait, cut)
    }

    fn trip(&self, host: &str, port: u16, wait: Duration) -> Option<f64> {
        let addr = (host, port).to_socket_addrs().ok()?.next()?;
        trip_to(addr, wait)
    }
}

fn trip_to(addr: SocketAddr, wait: Duration) -> Option<f64> {
    let t0 = Instant::now();
    match TcpStream::connect_timeout(&addr, wait) {
        Ok(_) => Some(t0.elapsed().as_secs_f64() * 1000.0),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Some(t0.elapsed().as_secs_f64() * 1000.0),
        Err(_) => None,
    }
}

/// Tests: made-up addresses ("100.64.0.2:7777") lead to fake Bobs on 127.0.0.1; any other address is unreachable.
#[derive(Default)]
pub struct Loop {
    map: Mutex<BTreeMap<String, u16>>,
}

impl Loop {
    pub fn new() -> Arc<Loop> {
        Arc::new(Loop::default())
    }
    /// Calls to `at` go to 127.0.0.1:`port`.
    pub fn route(&self, at: &str, port: u16) {
        self.map.lock().unwrap().insert(at.to_string(), port);
    }
    fn port_of(&self, at: &str) -> Option<u16> {
        self.map.lock().unwrap().get(at).copied()
    }
}

impl Wire for Loop {
    fn send(&self, at: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        let port = self.port_of(at).ok_or("fetch failed")?;
        request(&[SocketAddr::from(([127, 0, 0, 1], port))], at, method, path, headers, body, wait, cut)
    }

    fn trip(&self, host: &str, port: u16, wait: Duration) -> Option<f64> {
        let p = self.port_of(&format!("{host}:{port}"))?;
        trip_to(SocketAddr::from(([127, 0, 0, 1], p)), wait)
    }
}

/// A socket whose reads wake every tenth of a second to look at the cut and, until the head is in, its time.
struct Wake {
    s: TcpStream,
    cut: Arc<Cut>,
    until: Arc<Mutex<Option<Instant>>>,
}

impl Read for Wake {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.cut.is_cut() {
                return Err(std::io::Error::other("stopped"));
            }
            match self.s.read(buf) {
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {
                    if self.until.lock().unwrap().is_some_and(|t| Instant::now() >= t) {
                        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout"));
                    }
                }
                r => return r,
            }
        }
    }
}

/// The body as it comes: by its length, chunked, or to the end.
struct Body {
    r: BufReader<Wake>,
    left: Option<u64>,
    chunked: Option<(u64, bool)>,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some((left, done)) = self.chunked {
            if done {
                return Ok(0);
            }
            let left = if left == 0 {
                let mut line = String::new();
                loop {
                    line.clear();
                    if self.r.read_line(&mut line)? == 0 {
                        return Err(std::io::Error::other("the answer was cut off"));
                    }
                    if !line.trim().is_empty() {
                        break;
                    }
                }
                u64::from_str_radix(line.trim().split(';').next().unwrap_or("").trim(), 16).map_err(|_| std::io::Error::other("a chunk size that isn't one"))?
            } else {
                left
            };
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
                return Err(std::io::Error::other("the answer was cut off"));
            }
            *l -= n as u64;
        }
        Ok(n)
    }
}

#[allow(clippy::too_many_arguments)]
fn request(addrs: &[SocketAddr], host: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
    let start = Instant::now();
    let mut stream = None;
    let mut timed_out = false;
    for a in addrs {
        let left = wait.saturating_sub(start.elapsed());
        if left.is_zero() {
            timed_out = true;
            break;
        }
        match TcpStream::connect_timeout(a, left) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => timed_out |= e.kind() == std::io::ErrorKind::TimedOut,
        }
    }
    let Some(s) = stream else { return Err(if timed_out { "timeout" } else { "fetch failed" }.into()) };
    if cut.is_cut() {
        return Err("stopped".into());
    }
    let _ = s.set_nodelay(true);
    s.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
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
    let mut w = s.try_clone().map_err(|e| e.to_string())?;
    w.write_all(req.as_bytes()).and_then(|_| w.write_all(body)).map_err(|_| "fetch failed".to_string())?;
    let until = Arc::new(Mutex::new(Some(start + wait)));
    let mut r = BufReader::new(Wake { s, cut: cut.clone(), until: until.clone() });
    let (status, headers) = read_head(&mut r).map_err(|e| if cut.is_cut() { "stopped".into() } else { e })?;
    // The head is in: from here on, only the cut stops the body.
    *until.lock().unwrap() = None;
    let chunked = headers.iter().any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
    let left = if method == "HEAD" || status == 204 || status == 304 { Some(0) } else { headers.iter().rev().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()) };
    Ok(Opened { status, headers, body: Box::new(Body { r, left, chunked: (chunked && method != "HEAD").then_some((0, false)) }) })
}

fn read_head(r: &mut dyn BufRead) -> Result<(u16, Vec<(String, String)>), String> {
    let line_of = |r: &mut dyn BufRead| -> Result<String, String> {
        let mut l = String::new();
        match r.read_line(&mut l) {
            Ok(0) => Err("fetch failed".into()),
            Ok(_) => Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Err("timeout".into()),
            Err(_) => Err("fetch failed".into()),
        }
    };
    loop {
        let line = line_of(r)?;
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or("fetch failed")?;
        let mut headers = vec![];
        loop {
            let h = line_of(r)?;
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

/// The whole body as text (r.json() and r.text() read it to its end). Err when it was cut off or stopped.
pub fn text(o: &mut Opened) -> Result<String, String> {
    let mut b = vec![];
    o.body.read_to_end(&mut b).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// `await r.json().catch(() => ({}))`: the body as JSON, or {} when it isn't (or didn't all come).
pub fn json(o: &mut Opened) -> serde_json::Value {
    text(o).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}))
}
