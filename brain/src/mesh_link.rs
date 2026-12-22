// The link to the person's other Mesh devices (Bob's share-brains.js Lenders: bobs, call, callAt, login, nearOf,
// learnNear, remember, homeDoor; net-cards.js bobFrom). One place calls another device; lending, pairing, card sharing
// and file sending build on it.
//
// A call goes over the device's home-network door first when it has one, then its own address, then its Tailscale
// address. The other device's door asks for its passcode once (POST /login) and gives a cookie, kept in memory only.
// A sent job or chat that timed out may have arrived, so it is never sent twice; one that didn't connect is.
//
// The device list and the passcodes are read from config.json each time (mesh.rs), so a change in Settings counts at
// once. `Wire` carries the bytes: `Tcp` is the real one, and tests pass their own, so no test touches a network.

use crate::js::{get, is_true, string, truthy};
use crate::mesh::{self, HomeIp};
use crate::outside::{Cut, Opened};
use crate::Brain;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// share-brains.js HELLO_MS: how long "are you there?" and a sign-in may take.
pub const HELLO: Duration = Duration::from_millis(2500);
/// A home or first address gets this long before the next one is tried.
const FIRST_TRY: Duration = Duration::from_millis(4000);
/// A home door that didn't answer isn't tried again for this long.
const NEAR_REST: Duration = Duration::from_secs(600);
/// Two shared networks are timed again after this long.
const TIMED_FOR: Duration = Duration::from_secs(300);
/// This computer's own addresses are read again after this long (reading them runs a program).
const HOME_FOR: Duration = Duration::from_secs(30);
/// An answer that has started and then sends nothing for this long is over (Node's fetch: bodyTimeout).
const QUIET: Duration = Duration::from_secs(300);
/// The error of a call whose answer didn't start in time: it may have arrived, so it is not sent again.
pub const TIMEOUT: &str = "timeout";
/// The error of a call its own caller stopped.
pub const STOPPED: &str = "stopped";

/// One device on the Mesh list (config.json share.borrow.bobs), without its passcode.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Device {
    pub name: String,
    /// The address it was added with: its key everywhere ("100.64.0.2:7777").
    pub address: String,
    /// Its address on the home network, when known.
    pub home: String,
    /// Its Tailscale address, when it was added by its home one.
    pub ts: String,
    /// "Home network only": never called over Tailscale.
    pub home_only: bool,
}

impl Device {
    /// The name to show: its own, else its address.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            &self.address
        } else {
            &self.name
        }
    }
}

/// One network this computer shares with a device.
#[derive(Debug, Clone, PartialEq)]
pub struct Road {
    /// The device's address on it, with its port.
    pub at: String,
    pub host: String,
    pub port: u16,
    /// This computer's own address on it.
    pub mine: String,
}

/// Carries one request to one address.
pub trait Wire: Send + Sync {
    /// Sends a request and gives the answer once its headers are in, its body still to be read. `wait` covers
    /// connecting and the wait for the headers, never the body. Err(TIMEOUT) when it connected but didn't answer in
    /// time; any other error when it never got there.
    fn send(&self, at: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String>;
    /// How many milliseconds a connection to `at` takes, or None when it doesn't connect in time.
    fn trip(&self, at: &str, wait: Duration) -> Option<f64>;
}

/// Where the link reads its settings: the real home folder, or a test's own.
pub trait Source: Send + Sync {
    /// Settings with `share` as config.json holds it.
    fn cfg(&self) -> Value;
    /// A device's passcode, opened.
    fn passcode(&self, address: &str) -> String;
    /// This computer's own home-network addresses.
    fn home_ips(&self) -> Vec<HomeIp>;
    /// Keeps a device's other addresses on its entry, so they are there after a restart.
    fn keep(&self, address: &str, home: &str, ts: &str);
}

#[derive(Default)]
struct State {
    /// address -> its door on the home network, from its hello.
    near: HashMap<String, String>,
    near_down: HashMap<String, Instant>,
    roads: HashMap<String, Vec<Road>>,
    timed: HashMap<String, (String, Instant, Vec<String>)>,
    cookies: HashMap<String, String>,
    home: Option<(Instant, Vec<HomeIp>)>,
}

pub struct Link {
    src: Box<dyn Source>,
    wire: Arc<dyn Wire>,
    state: Mutex<State>,
}

/// The host part of an address, and of a socket's ("::ffff:192.168.1.5").
pub fn host_of(a: &str) -> String {
    let a = a.strip_prefix("::ffff:").unwrap_or(a);
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h.to_string(),
        _ => a.to_string(),
    }
}

impl Link {
    pub fn new(src: Box<dyn Source>, wire: Arc<dyn Wire>) -> Link {
        Link { src, wire, state: Mutex::default() }
    }

    /// The link of a real brain.
    pub fn for_brain(b: &Brain) -> Link {
        // A twin with a link cell of its own, so the link and the brain don't hold each other for ever.
        let mut twin = b.twin();
        twin.mesh = Arc::default();
        Link::new(Box::new(Saved(twin)), Arc::new(Tcp))
    }

    /// This computer's own home-network addresses, read again every half minute.
    pub fn home_ips(&self) -> Vec<HomeIp> {
        if let Some((at, l)) = &self.state.lock().unwrap().home {
            if at.elapsed() < HOME_FOR {
                return l.clone();
            }
        }
        let l = self.src.home_ips();
        self.state.lock().unwrap().home = Some((Instant::now(), l.clone()));
        l
    }

    /// Lenders.bobs: the listed devices whose address this computer can use.
    pub fn devices(&self) -> Vec<Device> {
        let cfg = self.src.cfg();
        let text = |x: &Value, k: &str| get(x, k).filter(|v| truthy(Some(v))).map(|v| string(Some(v))).unwrap_or_default();
        mesh::listed_bobs(&cfg, &|| self.home_ips())
            .iter()
            .map(|x| Device { name: text(x, "name"), address: text(x, "address"), home: text(x, "home"), ts: text(x, "ts"), home_only: is_true(get(x, "homeOnly")) })
            .collect()
    }

    /// The listed device with this address.
    pub fn device(&self, address: &str) -> Option<Device> {
        self.devices().into_iter().find(|d| d.address == address)
    }

    /// net-cards.js bobFrom: which listed device a caller is, by the address it came from, else by its name.
    pub fn device_from(&self, ip: &str, name: &str) -> Option<Device> {
        let h = host_of(ip);
        let list = self.devices();
        let roads = self.state.lock().unwrap().roads.clone();
        let known = |d: &&Device| [&d.address, &d.home, &d.ts].iter().any(|a| !a.is_empty() && host_of(a) == h) || roads.get(&d.address).is_some_and(|r| r.iter().any(|f| f.host == h));
        list.iter().find(known).or_else(|| if name.is_empty() { None } else { list.iter().find(|d| d.name == name) }).cloned()
    }

    /// nearOf: the device's door on the home network (its hello's, else the saved one), unless it failed lately.
    pub fn near_of(&self, d: &Device) -> Option<String> {
        let near = {
            let s = self.state.lock().unwrap();
            if s.near_down.get(&d.address).is_some_and(|t| *t > Instant::now()) {
                return None;
            }
            s.near.get(&d.address).cloned()
        };
        near.or_else(|| (!d.home.is_empty() && d.home != d.address && mesh::clean_home_address(&d.home, &self.home_ips()).as_deref() == Some(d.home.as_str())).then(|| d.home.clone()))
    }

    /// homeDoor: its door on the home network, or its own address when that is a home one.
    pub fn home_door(&self, d: &Device) -> Option<String> {
        self.near_of(d).or_else(|| mesh::is_home_ip(&host_of(&d.address)).then(|| d.address.clone()))
    }

    /// nearMine: this computer's own addresses on the networks it shares with a device, quickest first.
    pub fn near_mine(&self, address: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.roads(address) {
            if !out.contains(&r.mine) {
                out.push(r.mine);
            }
        }
        out
    }

    /// nearAll: every network shared with a device, quickest first.
    pub fn roads(&self, address: &str) -> Vec<Road> {
        self.state.lock().unwrap().roads.get(address).cloned().unwrap_or_default()
    }

    /// learnNear: from a device's hello, its addresses; only those on a home network of this computer count. With more
    /// than one (Wi-Fi and a cable), each is timed and the quickest is used.
    pub fn learn_near(&self, d: &Device, said: &[String]) {
        let mine = self.home_ips();
        let mut found: Vec<Road> = said
            .iter()
            .filter_map(|x| {
                let (host, port) = x.split_once(':')?;
                let port: u16 = port.parse().ok()?;
                if !mesh::is_home_ip(host) {
                    return None;
                }
                let me = mine.iter().find(|q| mesh::same_net(&q.address, host, &q.netmask))?;
                Some(Road { at: x.clone(), host: host.into(), port, mine: me.address.clone() })
            })
            .collect();
        if found.is_empty() {
            let mut s = self.state.lock().unwrap();
            s.near.remove(&d.address);
            s.roads.remove(&d.address);
            return;
        }
        if found.len() > 1 {
            let key = found.iter().map(|f| f.at.as_str()).collect::<Vec<_>>().join(" ");
            let was = self.state.lock().unwrap().timed.get(&d.address).filter(|(k, at, _)| *k == key && at.elapsed() < TIMED_FOR).map(|x| x.2.clone());
            let order = was.unwrap_or_else(|| {
                let mut timed: Vec<(f64, usize)> = std::thread::scope(|s| {
                    let runs: Vec<_> = found
                        .iter()
                        .map(|f| {
                            s.spawn(|| {
                                let mut best = f64::INFINITY;
                                for _ in 0..3 {
                                    match self.wire.trip(&f.at, Duration::from_millis(400)) {
                                        Some(t) => best = best.min(t),
                                        None => break,
                                    }
                                }
                                best
                            })
                        })
                        .collect();
                    runs.into_iter().enumerate().map(|(i, r)| (r.join().unwrap_or(f64::INFINITY), i)).collect()
                });
                timed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let order: Vec<String> = timed.iter().map(|(_, i)| found[*i].at.clone()).collect();
                self.state.lock().unwrap().timed.insert(d.address.clone(), (key, Instant::now(), order.clone()));
                order
            });
            found.sort_by_key(|f| order.iter().position(|a| *a == f.at).unwrap_or(usize::MAX));
        }
        let mut s = self.state.lock().unwrap();
        s.near.insert(d.address.clone(), found[0].at.clone());
        s.roads.insert(d.address.clone(), found);
    }

    /// How many milliseconds a connection to one of a device's addresses takes, or None when it doesn't connect.
    pub fn trip(&self, at: &str, wait: Duration) -> Option<f64> {
        self.wire.trip(at, wait)
    }

    /// remember: keeps the device's other address on its entry (its home one from learn_near, its Tailscale one from
    /// its hello's `ts` list).
    pub fn remember(&self, d: &Device, ts: &[String]) {
        let home = self.state.lock().unwrap().near.get(&d.address).cloned().filter(|h| *h != d.address && *h != d.home).unwrap_or_default();
        let ts = ts.iter().find_map(|x| mesh::clean_address(x)).filter(|t| *t != d.address && *t != d.ts).unwrap_or_default();
        if !home.is_empty() || !ts.is_empty() {
            self.src.keep(&d.address, &home, &ts);
        }
    }

    /// `call` for an ask whose answer may take long to start (a card lent after its store is filled). Each address must
    /// connect within the usual few seconds; the one that does gets the whole `wait`.
    pub fn call_long(&self, d: &Device, method: &str, path: &str, body: Option<&Value>, wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        let mut at: Vec<String> = self.near_of(d).into_iter().collect();
        if !d.home_only || mesh::is_home_ip(&host_of(&d.address)) {
            at.push(d.address.clone());
        }
        if !d.home_only && !d.ts.is_empty() && mesh::clean_address(&d.ts).as_deref() == Some(d.ts.as_str()) {
            at.push(d.ts.clone());
        }
        at.dedup();
        for a in &at {
            if cut.is_cut() {
                return Err(STOPPED.into());
            }
            if self.wire.trip(a, FIRST_TRY).is_some() {
                return self.call_at(d, a, method, path, body, wait, cut);
            }
        }
        Err("not reachable".into())
    }

    /// Lenders.call: one request to a device, over the first of its addresses that answers. `wait` covers the answer
    /// starting, not its body; `cut` stops it at any point.
    pub fn call(&self, d: &Device, method: &str, path: &str, body: Option<&Value>, wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        // It may have got there: never send a job or a chat twice.
        let over = |e: &str| cut.is_cut() || (method != "GET" && e == TIMEOUT);
        let near = self.near_of(d);
        if let Some(near) = &near {
            match self.call_at(d, near, method, path, body, wait.min(FIRST_TRY), cut) {
                Ok(r) => return Ok(r),
                Err(e) => {
                    if cut.is_cut() {
                        return Err(STOPPED.into());
                    }
                    self.state.lock().unwrap().near_down.insert(d.address.clone(), Instant::now() + NEAR_REST);
                    if over(&e) {
                        return Err(e);
                    }
                }
            }
        }
        if d.home_only {
            if mesh::is_home_ip(&host_of(&d.address)) && near.as_deref() != Some(d.address.as_str()) {
                return self.call_at(d, &d.address, method, path, body, wait, cut);
            }
            return Err("not reachable on the home network".into());
        }
        if d.ts.is_empty() || d.ts == d.address || mesh::clean_address(&d.ts).as_deref() != Some(d.ts.as_str()) {
            return self.call_at(d, &d.address, method, path, body, wait, cut);
        }
        match self.call_at(d, &d.address, method, path, body, wait.min(FIRST_TRY), cut) {
            Err(e) if !over(&e) => self.call_at(d, &d.ts, method, path, body, wait, cut),
            r => r,
        }
    }

    /// callAt: one request to one of a device's addresses, signing in when its door asks.
    pub fn call_at(&self, d: &Device, at: &str, method: &str, path: &str, body: Option<&Value>, wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let go = || {
            let mut headers: Vec<(String, String)> = Vec::new();
            if body.is_some() {
                headers.push(("content-type".into(), "application/json".into()));
                headers.push(("x-bob".into(), "1".into()));
            }
            if let Some(c) = self.state.lock().unwrap().cookies.get(&d.address) {
                headers.push(("cookie".into(), c.clone()));
            }
            self.wire.send(at, method, path, &headers, &bytes, wait, cut)
        };
        let r = go()?;
        if r.status != 401 {
            return Ok(r);
        }
        drop(r);
        self.login(d, at, cut)?;
        go()
    }

    fn login(&self, d: &Device, at: &str, cut: &Arc<Cut>) -> Result<(), String> {
        let form = format!("code={}", form_encode(&self.src.passcode(&d.address)));
        let headers = [("content-type".to_string(), "application/x-www-form-urlencoded".to_string())];
        let r = self.wire.send(at, "POST", "/login", &headers, form.as_bytes(), HELLO, cut)?;
        let cookie = r.header("set-cookie").and_then(|c| c.split(';').next()).map(str::trim).filter(|c| c.strip_prefix("bob_auth=").is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_hexdigit())));
        match (r.status, cookie) {
            (303, Some(c)) => {
                self.state.lock().unwrap().cookies.insert(d.address.clone(), c.to_string());
                Ok(())
            }
            (429, _) => Err("too many tries".into()),
            _ => Err("passcode not accepted".into()),
        }
    }
}

/// An answer's JSON (null when it isn't any), reading at most 8 MB.
pub fn json_of(r: Opened) -> Value {
    let mut b = Vec::new();
    let _ = r.body.take(8 << 20).read_to_end(&mut b);
    serde_json::from_slice(&b).unwrap_or(Value::Null)
}

fn form_encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.*".contains(&b) { (b as char).to_string() } else if b == b' ' { "+".into() } else { format!("%{b:02X}") }).collect()
}

/// The settings of a real home folder.
struct Saved(Brain);

impl Source for Saved {
    fn cfg(&self) -> Value {
        mesh::with_saved_share(&self.0, &mesh::raw_config(&self.0))
    }
    fn passcode(&self, address: &str) -> String {
        let (all, _) = mesh::passcodes(&mesh::raw_config(&self.0), &self.0.locked_box());
        all.into_iter().find(|(a, _)| a == address).map(|(_, p)| p).unwrap_or_default()
    }
    fn home_ips(&self) -> Vec<HomeIp> {
        mesh::home_ips(&self.0)
    }
    fn keep(&self, address: &str, home: &str, ts: &str) {
        let raw = mesh::raw_config(&self.0);
        let mut share = get(&raw, "share").cloned().unwrap_or(Value::Null);
        let Some(entry) = share.pointer_mut("/borrow/bobs").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|x| get(x, "address").and_then(Value::as_str) == Some(address))) else { return };
        for (k, v) in [("home", home), ("ts", ts)] {
            if !v.is_empty() {
                entry[k] = json!(v);
            }
        }
        // Passcodes stay locked as they were read; one that can't be locked refuses the write, and nothing is lost.
        if let Ok(out) = mesh::with_share(&raw, &share, mesh::lock_secrets(&self.cfg()), &self.0.locked_box()) {
            let _ = mesh::write_config(&self.0.home.config_file, &out);
        }
    }
}

// ---------------------------------------------------------------- the real wire

/// Plain HTTP/1.1 over a connection of its own (the Mesh speaks http inside Tailscale or the home network, as Bob's
/// does). No proxy, no redirects followed.
pub struct Tcp;

fn connect(at: &str, wait: Duration) -> Result<TcpStream, String> {
    let end = Instant::now() + wait;
    let mut why = "the address wasn't found".to_string();
    for a in at.to_socket_addrs().map_err(|_| why.clone())? {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&a, left) {
            Ok(s) => return Ok(s),
            Err(e) => why = format!("couldn't connect ({})", e.kind()),
        }
    }
    Err(why)
}

/// A socket whose reads end when the call is cut, or at `until` (the headers' limit), or after QUIET with no data.
struct Watched {
    s: TcpStream,
    cut: Arc<Cut>,
    until: Option<Instant>,
}

impl Read for Watched {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::ErrorKind::*;
        let from = Instant::now();
        loop {
            if self.cut.is_cut() {
                return Err(std::io::Error::new(ConnectionAborted, STOPPED));
            }
            if self.until.is_some_and(|u| Instant::now() >= u) || from.elapsed() > QUIET {
                return Err(std::io::Error::new(TimedOut, TIMEOUT));
            }
            match self.s.read(buf) {
                Err(e) if matches!(e.kind(), WouldBlock | TimedOut | Interrupted) => continue,
                r => return r,
            }
        }
    }
}

/// How an answer's body ends.
enum Ends {
    /// After this many bytes.
    After(u64),
    /// Chunked: bytes left in this chunk, and whether a chunk came before it.
    Chunks { left: u64, any: bool },
    Done,
    /// When the connection closes.
    AtClose,
}

struct Body {
    r: BufReader<Watched>,
    ends: Ends,
}

fn cut_off() -> std::io::Error {
    std::io::Error::other("the connection dropped")
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Ends::Chunks { left: 0, any } = self.ends {
            let mut line = String::new();
            if any {
                self.r.read_line(&mut line)?; // the end of the chunk before
                line.clear();
            }
            self.r.by_ref().take(1024).read_line(&mut line)?;
            let n = u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| cut_off())?;
            self.ends = if n == 0 { Ends::Done } else { Ends::Chunks { left: n, any: true } };
        }
        let most = match self.ends {
            Ends::Done | Ends::After(0) => return Ok(0),
            Ends::After(n) | Ends::Chunks { left: n, .. } => n.min(buf.len() as u64) as usize,
            Ends::AtClose => buf.len(),
        };
        let n = self.r.read(&mut buf[..most])?;
        match &mut self.ends {
            Ends::After(l) | Ends::Chunks { left: l, .. } => {
                if n == 0 {
                    return Err(cut_off());
                }
                *l -= n as u64;
            }
            _ => {}
        }
        Ok(n)
    }
}

fn read_answer(method: &str, r: BufReader<Watched>) -> Result<Opened, String> {
    let mut r = r;
    let said = |e: std::io::Error| if e.kind() == std::io::ErrorKind::TimedOut { TIMEOUT.to_string() } else { e.to_string() };
    let line = |r: &mut BufReader<Watched>| -> Result<String, String> {
        let mut l = String::new();
        match r.by_ref().take(64 << 10).read_line(&mut l).map_err(said)? {
            0 => Err("the connection dropped".into()),
            _ => Ok(l.trim_end_matches(['\r', '\n']).to_string()),
        }
    };
    let (status, headers) = loop {
        let first = line(&mut r)?;
        let status: u16 = first.strip_prefix("HTTP/1.").and_then(|x| x.split_whitespace().nth(1)).and_then(|x| x.parse().ok()).ok_or("not a Mesh device's answer")?;
        let mut headers = Vec::new();
        loop {
            let h = line(&mut r)?;
            if h.is_empty() {
                break;
            }
            if headers.len() > 200 {
                return Err("not a Mesh device's answer".into());
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        if status >= 200 {
            break (status, headers);
        }
    };
    let h = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let ends = if method == "HEAD" || status == 204 || status == 304 {
        Ends::Done
    } else if h("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
        Ends::Chunks { left: 0, any: false }
    } else {
        h("content-length").and_then(|v| v.parse().ok()).map_or(Ends::AtClose, Ends::After)
    };
    r.get_mut().until = None;
    Ok(Opened { status, headers, body: Box::new(Body { r, ends }) })
}

impl Wire for Tcp {
    fn send(&self, at: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], wait: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        let until = Instant::now() + wait;
        if cut.is_cut() {
            return Err(STOPPED.into());
        }
        let mut s = connect(at, wait)?;
        let k = s.try_clone().map_err(|e| e.to_string())?;
        cut.on_cut(move || {
            let _ = k.shutdown(std::net::Shutdown::Both);
        });
        let _ = s.set_nodelay(true);
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {at}\r\nConnection: close\r\n");
        for (k, v) in headers {
            req.push_str(&format!("{k}: {}\r\n", v.replace(['\r', '\n'], " ")));
        }
        if method != "GET" && method != "HEAD" {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        req.push_str("\r\n");
        let mut all = req.into_bytes();
        all.extend_from_slice(body);
        let _ = s.set_write_timeout(Some(wait.max(Duration::from_secs(1))));
        s.write_all(&all).map_err(|_| TIMEOUT.to_string())?;
        let _ = s.set_read_timeout(Some(Duration::from_millis(250)));
        read_answer(method, BufReader::with_capacity(256 << 10, Watched { s, cut: cut.clone(), until: Some(until) }))
    }

    fn trip(&self, at: &str, wait: Duration) -> Option<f64> {
        let t = Instant::now();
        // A door that says no still answered: that is a trip too.
        connect(at, wait).err().is_none_or(|e| e.contains(&std::io::ErrorKind::ConnectionRefused.to_string())).then_some(())?;
        Some(t.elapsed().as_secs_f64() * 1000.0)
    }
}

impl Brain {
    /// The link to the other Mesh devices, made on first use and shared by every twin.
    pub fn mesh_link(&self) -> Arc<Link> {
        self.mesh.get_or_init(|| Arc::new(Link::for_brain(self))).clone()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Settings kept in memory. `keep` writes them, as the real one writes config.json.
    pub struct Made {
        pub cfg: Mutex<Value>,
        pub home: Vec<HomeIp>,
    }
    impl Source for Arc<Made> {
        fn cfg(&self) -> Value {
            self.cfg.lock().unwrap().clone()
        }
        fn passcode(&self, _: &str) -> String {
            "pass word&1".into()
        }
        fn home_ips(&self) -> Vec<HomeIp> {
            self.home.clone()
        }
        fn keep(&self, address: &str, home: &str, ts: &str) {
            let mut c = self.cfg.lock().unwrap();
            let e = c.pointer_mut("/share/borrow/bobs").unwrap().as_array_mut().unwrap().iter_mut().find(|x| x["address"] == address).unwrap();
            for (k, v) in [("home", home), ("ts", ts)] {
                if !v.is_empty() {
                    e[k] = json!(v);
                }
            }
        }
    }

    type Answer = Box<dyn Fn(&str, &str, &str, &[(String, String)], &[u8]) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> + Send + Sync>;
    /// A network made of a function: (address, method, path, headers, body) -> status, headers, body.
    pub struct Fake {
        pub answer: Answer,
        pub trips: HashMap<String, f64>,
        pub seen: Mutex<Vec<String>>,
    }
    impl Wire for Arc<Fake> {
        fn send(&self, at: &str, method: &str, path: &str, headers: &[(String, String)], body: &[u8], _: Duration, _: &Arc<Cut>) -> Result<Opened, String> {
            self.seen.lock().unwrap().push(format!("{at} {method} {path}"));
            let (status, headers, body) = (self.answer)(at, method, path, headers, body)?;
            Ok(Opened { status, headers, body: Box::new(std::io::Cursor::new(body)) })
        }
        fn trip(&self, at: &str, _: Duration) -> Option<f64> {
            self.trips.get(at).copied()
        }
    }

    fn made(bobs: Value) -> Arc<Made> {
        Arc::new(Made { cfg: Mutex::new(json!({ "share": { "borrow": { "bobs": bobs } } })), home: vec![HomeIp { address: "192.168.1.10".into(), netmask: "255.255.255.0".into() }, HomeIp { address: "169.254.0.1".into(), netmask: "255.255.0.0".into() }] })
    }
    fn link(m: &Arc<Made>, answer: Answer, trips: &[(&str, f64)]) -> (Link, Arc<Fake>) {
        let f = Arc::new(Fake { answer, trips: trips.iter().map(|(a, t)| (a.to_string(), *t)).collect(), seen: Mutex::default() });
        (Link::new(Box::new(m.clone()), Arc::new(f.clone())), f)
    }
    fn ok() -> Answer {
        Box::new(|_, _, _, _, _| Ok((200, vec![], b"{}".to_vec())))
    }
    const W: Duration = Duration::from_secs(1);

    #[test]
    fn it_signs_in_once_and_keeps_the_cookie() {
        let m = made(json!([{ "name": "Den", "address": "100.64.0.2:7777" }]));
        let (l, f) = link(
            &m,
            Box::new(|_, _, path, h, body| {
                if path == "/login" {
                    assert_eq!(body, b"code=pass+word%261");
                    return Ok((303, vec![("set-cookie".into(), "bob_auth=abc123; HttpOnly".into())], vec![]));
                }
                Ok((if h.iter().any(|x| *x == ("cookie".into(), "bob_auth=abc123".into())) { 200 } else { 401 }, vec![], b"{\"a\":1}".to_vec()))
            }),
            &[],
        );
        let d = l.device("100.64.0.2:7777").unwrap();
        assert_eq!(json_of(l.call(&d, "GET", "/x", None, W, &Cut::new()).unwrap()), json!({ "a": 1 }));
        l.call(&d, "GET", "/y", None, W, &Cut::new()).unwrap();
        let a = "100.64.0.2:7777";
        assert_eq!(*f.seen.lock().unwrap(), [format!("{a} GET /x"), format!("{a} POST /login"), format!("{a} GET /x"), format!("{a} GET /y")]);
        let (l, _) = link(&m, Box::new(|_, _, p, _, _| Ok((if p == "/login" { 429 } else { 401 }, vec![], vec![]))), &[]);
        assert_eq!(l.call(&d, "GET", "/x", None, W, &Cut::new()).err().unwrap(), "too many tries");
    }

    #[test]
    fn home_first_then_its_own_address_then_tailscale() {
        let m = made(json!([{ "name": "Den", "address": "192.168.1.20:7777", "ts": "100.64.0.2:7777" }, { "address": "100.64.0.3:7777", "home": "192.168.1.30:7777" }, { "address": "100.64.0.4:7777", "homeOnly": true }]));
        let (l, f) = link(&m, Box::new(|at, _, _, _, _| if at.starts_with("192.") { Err("couldn't connect".into()) } else { Ok((200, vec![], vec![])) }), &[]);
        let ds = l.devices();
        assert!(l.call(&ds[0], "POST", "/p", Some(&json!({})), W, &Cut::new()).is_ok());
        assert!(l.call(&ds[1], "GET", "/g", None, W, &Cut::new()).is_ok());
        assert!(l.call(&ds[1], "GET", "/again", None, W, &Cut::new()).is_ok(), "a home door that failed rests");
        assert!(l.call(&ds[2], "GET", "/h", None, W, &Cut::new()).is_err(), "home only never goes over Tailscale");
        assert_eq!(*f.seen.lock().unwrap(), ["192.168.1.20:7777 POST /p", "100.64.0.2:7777 POST /p", "192.168.1.30:7777 GET /g", "100.64.0.3:7777 GET /g", "100.64.0.3:7777 GET /again"]);
        // One that may have arrived is never sent twice; a question may be.
        let (l, f) = link(&m, Box::new(|at, _, _, _, _| if at.starts_with("192.") { Err(TIMEOUT.into()) } else { Ok((200, vec![], vec![])) }), &[]);
        assert_eq!(l.call(&ds[1], "POST", "/p", Some(&json!({})), W, &Cut::new()).err().unwrap(), TIMEOUT);
        assert_eq!(l.call(&ds[0], "POST", "/p", Some(&json!({})), W, &Cut::new()).err().unwrap(), TIMEOUT);
        assert!(l.call(&ds[0], "GET", "/g", None, W, &Cut::new()).is_ok());
        assert_eq!(f.seen.lock().unwrap().len(), 4);
    }

    #[test]
    fn it_learns_the_quickest_shared_network_and_keeps_both_addresses() {
        let m = made(json!([{ "name": "Den", "address": "100.64.0.2:7777" }]));
        let (l, _) = link(&m, ok(), &[("192.168.1.20:7777", 4.0), ("169.254.0.2:7777", 0.4)]);
        let d = l.device("100.64.0.2:7777").unwrap();
        l.learn_near(&d, &["8.8.8.8:7777".into(), "192.168.1.20:7777".into(), "10.0.0.2:7777".into(), "169.254.0.2:7777".into()]);
        assert_eq!(l.near_of(&d).as_deref(), Some("169.254.0.2:7777"));
        assert_eq!(l.near_mine(&d.address), ["169.254.0.1", "192.168.1.10"]);
        assert_eq!(l.device_from("::ffff:192.168.1.20", "").unwrap().name, "Den");
        l.remember(&d, &["100.64.0.2:7777".into()]);
        assert_eq!(l.device(&d.address).unwrap().home, "169.254.0.2:7777");
        l.learn_near(&d, &[]);
        assert!(l.roads(&d.address).is_empty());
    }

    #[test]
    fn a_caller_is_known_by_its_address_then_its_name() {
        let m = made(json!([{ "name": "Den", "address": "100.64.0.2:7777", "home": "192.168.1.20:7777" }, { "name": "Attic", "address": "100.64.0.3:7777" }]));
        let (l, _) = link(&m, ok(), &[]);
        assert_eq!(l.device_from("192.168.1.20", "Attic").unwrap().name, "Den");
        assert_eq!(l.device_from("100.64.0.9", "Attic").unwrap().name, "Attic");
        assert!(l.device_from("100.64.0.9", "").is_none() && l.device_from("100.64.0.9", "Nobody").is_none());
        assert_eq!((host_of("::ffff:10.0.0.1").as_str(), host_of("a.ts.net:7777").as_str(), host_of("::1").as_str()), ("10.0.0.1", "a.ts.net", "::1"));
    }

    /// A server on this computer that gives one fixed answer, then closes.
    fn once(answer: &'static [u8], hold: Duration) -> String {
        let s = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = s.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut c, _) = s.accept().unwrap();
            let mut b = [0u8; 4096];
            let _ = c.read(&mut b);
            let _ = c.write_all(answer);
            std::thread::sleep(hold);
        });
        at
    }
    fn body(at: &str) -> std::io::Result<Vec<u8>> {
        let mut out = Vec::new();
        Tcp.send(at, "GET", "/", &[], &[], Duration::from_secs(5), &Cut::new()).unwrap().body.read_to_end(&mut out).map(|_| out)
    }

    #[test]
    fn the_real_wire_reads_every_kind_of_body() {
        let z = Duration::ZERO;
        assert_eq!(body(&once(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloEXTRA", z)).unwrap(), b"hello");
        assert_eq!(body(&once(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n", z)).unwrap(), b"abcde");
        assert_eq!(body(&once(b"HTTP/1.1 200 OK\r\n\r\nto the end", z)).unwrap(), b"to the end");
        assert!(body(&once(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort", z)).is_err(), "a dropped line is an error, not an end");
        assert!(body(&once(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc", z)).is_err());
    }

    #[test]
    fn the_real_wire_gives_up_on_silence_and_stops_when_cut() {
        let at = once(b"", Duration::from_secs(3));
        assert_eq!(Tcp.send(&at, "GET", "/", &[], &[], Duration::from_millis(300), &Cut::new()).err().unwrap(), TIMEOUT);
        let at = once(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort", Duration::from_secs(3));
        let cut = Cut::new();
        let mut r = Tcp.send(&at, "GET", "/", &[], &[], Duration::from_secs(5), &cut).unwrap();
        let c = cut.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            c.cut();
        });
        let t = Instant::now();
        assert!(r.body.read_to_end(&mut Vec::new()).is_err());
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}
