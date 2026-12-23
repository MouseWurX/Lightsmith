// The door for phones and paired devices (Settings, Devices: Pair a phone; crates/brain/src/phone.rs has the settings). Off
// unless phone access is on with a passcode. While it is on, bob-core listens on this computer's Tailscale addresses
// (and its home-network addresses, unless Home network access is switched off) on the same port, never on every
// address. Bob's server.js applyRemote and its request checks, so phones and Bob's own Mesh peers get in as before:
//
// - the Host must be one the phone was given (remote.hosts) or one of this computer's own door addresses;
// - the caller must come from Tailscale's range (100.64.0.0/10), or from this computer's own home network while Home
//   network access is on;
// - every request needs the passcode's cookie (bob_auth), which POST /login (a plain form, 5 tries a minute) sets;
//   without it the caller gets the sign-in page (401).
//
// A request through the door is never "local": routes that change this computer's settings refuse it (Call.local).
// The addresses are looked at again every minute (Tailscale can connect later) and whenever the settings change.

use crate::Body;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{header, Request, Response, StatusCode};
use lightsmith_brain::phone::{self, DoorConf};
use lightsmith_brain::Brain;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Starts serving one connection that came through the door (main.rs), with the caller's address.
pub type Serve = Arc<dyn Fn(tokio::net::TcpStream, IpAddr) + Send + Sync>;

pub struct Keeper {
    ctx: Arc<crate::routes::Ctx>,
    rt: tokio::runtime::Handle,
    serve: Serve,
    conf: Mutex<DoorConf>,
    /// This computer's door addresses (Tailscale, and home ones while Home network access is on), with their masks.
    mine: Mutex<Vec<lightsmith_brain::mesh::HomeIp>>,
    servers: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    tries: Mutex<VecDeque<Instant>>,
}

impl Keeper {
    /// None without a brain (no home).
    pub fn start(ctx: Arc<crate::routes::Ctx>, rt: tokio::runtime::Handle, serve: Serve) -> Option<Arc<Keeper>> {
        ctx.brain.as_ref()?;
        let k = Arc::new(Keeper { ctx, rt, serve, conf: Mutex::default(), mine: Mutex::default(), servers: Mutex::default(), tries: Mutex::default() });
        let _ = k.brain().door.set(k.clone());
        let w = Arc::downgrade(&k);
        std::thread::spawn(move || loop {
            match w.upgrade() {
                Some(k) => k.refresh(),
                None => return,
            }
            std::thread::sleep(Duration::from_secs(60));
        });
        Some(k)
    }

    fn brain(&self) -> &Brain {
        self.ctx.brain.as_ref().expect("checked in start")
    }

    /// Reads the settings and this computer's addresses again, and listens on exactly the addresses wanted now.
    pub fn refresh(&self) {
        let conf = phone::door_conf(self.brain());
        let mut mine = Vec::new();
        if conf.on {
            let all = lightsmith_brain::mesh::own_ipv4s(self.brain());
            for m in all {
                let ts = lightsmith_brain::mesh::is_tailscale_ip(&m.address);
                if ts || (conf.home_net && lightsmith_brain::mesh::is_home_ip(&m.address)) {
                    mine.push(m);
                }
            }
        }
        let want: Vec<String> = mine.iter().map(|m| m.address.clone()).collect();
        let port = conf.port;
        *self.conf.lock().unwrap() = conf;
        *self.mine.lock().unwrap() = mine;
        let mut servers = self.servers.lock().unwrap();
        servers.retain(|ip, h| {
            let keep = want.contains(ip) && !h.is_finished();
            if !keep {
                h.abort();
            }
            keep
        });
        for ip in want {
            if servers.contains_key(&ip) {
                continue;
            }
            let Ok(addr) = ip.parse::<IpAddr>() else { continue };
            let std_listener = match std::net::TcpListener::bind((addr, port)).and_then(|l| l.set_nonblocking(true).map(|_| l)) {
                Ok(l) => l,
                Err(e) => {
                    lightsmith_brain::logbook::log(&self.brain().cfg(), "settings", &format!("couldn't listen on {ip}:{port} ({e})"));
                    continue;
                }
            };
            let _g = self.rt.enter();
            let Ok(listener) = tokio::net::TcpListener::from_std(std_listener) else { continue };
            lightsmith_brain::logbook::log(&self.brain().cfg(), "settings", &format!("listening on {ip}:{port} for your other devices"));
            let serve = self.serve.clone();
            servers.insert(
                ip,
                self.rt.spawn(async move {
                    loop {
                        match listener.accept().await {
                            Ok((stream, peer)) => {
                                let _ = stream.set_nodelay(true);
                                serve(stream, peer.ip());
                            }
                            Err(_) => continue,
                        }
                    }
                }),
            );
        }
    }

    fn conf(&self) -> DoorConf {
        self.conf.lock().unwrap().clone()
    }

    /// The caller's address may use the door: Tailscale's range, or this computer's own home network while Home
    /// network access is on.
    fn from_allowed(&self, conf: &DoorConf, peer: IpAddr) -> bool {
        let a = match peer {
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => v4.to_string(),
                None => return v6.is_loopback(),
            },
            IpAddr::V4(v4) => v4.to_string(),
        };
        if a == "127.0.0.1" || lightsmith_brain::mesh::is_tailscale_ip(&a) {
            return true;
        }
        conf.home_net && lightsmith_brain::mesh::is_home_ip(&a) && self.mine.lock().unwrap().iter().any(|m| lightsmith_brain::mesh::is_home_ip(&m.address) && lightsmith_brain::mesh::same_net(&m.address, &a, &m.netmask))
    }

    /// The Host the caller sent is one this door answers to.
    fn host_allowed(&self, conf: &DoorConf, host: &str) -> bool {
        conf.hosts.iter().any(|h| h == host) || self.mine.lock().unwrap().iter().any(|m| format!("{}:{}", m.address, conf.port) == host)
    }

    /// Whether a sign-in may be tried now (5 a minute).
    fn may_try(&self) -> bool {
        let now = Instant::now();
        let mut t = self.tries.lock().unwrap();
        while t.front().is_some_and(|x| now.duration_since(*x) > Duration::from_secs(60)) {
            t.pop_front();
        }
        if t.len() >= 5 {
            return false;
        }
        t.push_back(now);
        true
    }
}

impl phone::Door for Keeper {
    fn live(&self) -> bool {
        self.conf.lock().unwrap().on && self.servers.lock().unwrap().values().any(|h| !h.is_finished())
    }
    fn apply(&self) {
        self.refresh();
    }
}

/// The sign-in page: plain, no picture, in the app's own words.
pub fn login_page(wrong: bool) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Lightsmith</title><style>body{{background:#16181d;color:#e8e9ec;font:16px system-ui,sans-serif;display:grid;place-items:center;min-height:100vh;margin:0}}form{{background:#1f2229;padding:24px;border-radius:10px;display:grid;gap:12px;width:min(320px,90vw)}}input,button{{font:inherit;padding:10px;border-radius:6px;border:1px solid #3a3f4b}}input{{background:#16181d;color:#e8e9ec}}button{{background:#4c8dff;color:#fff;border:none;font-weight:600}}p{{margin:0;font-size:14px;color:#ff8a80}}</style></head><body><form method=\"post\" action=\"/login\"><label for=\"c\">Lightsmith passcode</label><input id=\"c\" name=\"code\" type=\"password\" autocomplete=\"current-password\" required><button>Sign in</button>{}</form></body></html>",
        if wrong { "<p>That passcode isn't right.</p>" } else { "" }
    )
}

fn page(code: StatusCode, html: String) -> Response<Body> {
    Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(html)).map_err(|never| match never {}).boxed())
        .expect("fixed headers")
}

fn text(code: StatusCode, t: &str) -> Response<Body> {
    Response::builder().status(code).header(header::CONTENT_TYPE, "text/plain").body(Full::new(Bytes::from(t.to_string())).map_err(|never| match never {}).boxed()).expect("fixed headers")
}

/// The cookie the caller sent is the door's.
pub fn has_cookie(cookie: &str, token: &str) -> bool {
    cookie.split(';').map(str::trim).filter_map(|c| c.strip_prefix("bob_auth=")).any(|v| same(v.as_bytes(), token.as_bytes()))
}

/// Compares in time that doesn't depend on where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A form field's value (application/x-www-form-urlencoded).
pub fn form_field(raw: &str, key: &str) -> Option<String> {
    lightsmith_brain::parse_query(raw).into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Where a caller stands at the door.
#[derive(Debug, PartialEq)]
pub enum Admit {
    /// The door is off, or the address or Host isn't one it answers to.
    Refused,
    /// The passcode's cookie: on to the routes.
    In,
    /// Allowed to try the passcode.
    SignIn,
}

impl Keeper {
    pub fn admit(&self, host: &str, peer: IpAddr, cookie: &str) -> Admit {
        let conf = self.conf();
        if !conf.on || !self.from_allowed(&conf, peer) || !self.host_allowed(&conf, host) {
            Admit::Refused
        } else if has_cookie(cookie, &conf.token) {
            Admit::In
        } else {
            Admit::SignIn
        }
    }
}

/// A Mesh pairing call at the door (crates/brain/src/mesh_pair): the asker doesn't know the passcode yet, so these come
/// before it, from Tailscale or this home network only. The POSTs then meet the usual checks (x-bob, other websites).
#[derive(Debug, PartialEq)]
pub enum Pass {
    On,
    Refused,
    Unknown,
}

impl Keeper {
    /// None when the path isn't pairing's.
    pub fn pairing(&self, method: &str, path: &str, host: &str, peer: IpAddr) -> Option<Pass> {
        if !path.starts_with("/api/pair/") {
            return None;
        }
        let conf = self.conf();
        if !conf.on || !self.from_allowed(&conf, peer) {
            return Some(Pass::Refused);
        }
        let get = method == "GET" && path == "/api/pair/hello";
        let post = method == "POST" && matches!(path, "/api/pair/ask" | "/api/pair/status" | "/api/pair/finish") && self.host_allowed(&conf, host);
        Some(if get || post { Pass::On } else { Pass::Unknown })
    }
}

/// What happens to a request that came through the door: Ok to go on to the routes, or the answer it gets here.
pub async fn gate(k: &Keeper, req: Request<hyper::body::Incoming>, peer: IpAddr) -> Result<Request<hyper::body::Incoming>, Response<Body>> {
    let conf = k.conf();
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let cookie = req.headers().get(header::COOKIE).and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    match k.pairing(req.method().as_str(), req.uri().path(), &host, peer) {
        Some(Pass::On) => return Ok(req),
        Some(Pass::Refused) => return Err(crate::routes::json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "Pairing goes over Tailscale or this home network only." }))),
        Some(Pass::Unknown) => return Err(crate::routes::json(StatusCode::NOT_FOUND, &serde_json::json!({ "error": "not found" }))),
        None => {}
    }
    match k.admit(&host, peer, &cookie) {
        Admit::Refused => return Err(crate::routes::json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" }))),
        Admit::In => return Ok(req),
        Admit::SignIn => {}
    }
    if req.method() == hyper::Method::POST && req.uri().path() == "/login" {
        if !k.may_try() {
            return Err(text(StatusCode::TOO_MANY_REQUESTS, "Too many tries. Wait a minute."));
        }
        let body = http_body_util::Limited::new(req.into_body(), 2000).collect().await.map(|b| b.to_bytes()).unwrap_or_default();
        let raw = String::from_utf8_lossy(&body).into_owned();
        let code = form_field(&raw, "code").unwrap_or_default();
        let next = if form_field(&raw, "next").as_deref() == Some("/phone/") { "/phone/" } else { "/" };
        if same(&lightsmith_brain::hash::sha256(code.as_bytes()), &lightsmith_brain::hash::sha256(conf.passcode.as_bytes())) {
            return Err(Response::builder()
                .status(StatusCode::SEE_OTHER)
                .header(header::LOCATION, next)
                .header(header::SET_COOKIE, format!("bob_auth={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000", conf.token))
                .body(Full::new(Bytes::new()).map_err(|never| match never {}).boxed())
                .expect("fixed headers"));
        }
        if let Some(b) = k.ctx.brain.as_ref() {
            lightsmith_brain::logbook::log(&b.cfg(), "settings", "phone access: a wrong passcode was typed");
        }
        return Err(page(StatusCode::UNAUTHORIZED, login_page(true)));
    }
    Err(page(StatusCode::UNAUTHORIZED, login_page(false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keeper(conf: DoorConf, mine: Vec<lightsmith_brain::mesh::HomeIp>) -> Keeper {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let ctx = Arc::new(crate::routes::Ctx { port: 7777, home: None, plugins: false, rust: vec![], brain: None });
        let k = Keeper { ctx, rt: rt.handle().clone(), serve: Arc::new(|_, _| {}), conf: Mutex::new(conf), mine: Mutex::new(mine), servers: Mutex::default(), tries: Mutex::default() };
        std::mem::forget(rt);
        k
    }

    #[test]
    fn pairing_comes_before_the_passcode_from_allowed_callers_only() {
        let conf = DoorConf { on: true, home_net: false, port: 7777, hosts: vec![], passcode: "12345678".into(), token: "ab".repeat(32) };
        let mine = vec![lightsmith_brain::mesh::HomeIp { address: "100.64.0.5".into(), netmask: "255.192.0.0".into() }];
        let k = keeper(conf.clone(), mine.clone());
        let other: IpAddr = "100.64.0.9".parse().unwrap();
        assert_eq!(k.pairing("GET", "/api/pair/hello", "anything", other), Some(Pass::On));
        assert_eq!(k.pairing("POST", "/api/pair/ask", "100.64.0.5:7777", other), Some(Pass::On));
        assert_eq!(k.pairing("POST", "/api/pair/ask", "evil.example", other), Some(Pass::Unknown), "a POST needs a Host the door answers to");
        assert_eq!(k.pairing("GET", "/api/pair/ask", "100.64.0.5:7777", other), Some(Pass::Unknown));
        assert_eq!(k.pairing("GET", "/api/pair/hello", "x", "192.168.1.20".parse().unwrap()), Some(Pass::Refused), "home network off");
        assert_eq!(k.pairing("GET", "/api/settings", "x", other), None);
        assert_eq!(keeper(DoorConf { on: false, ..conf }, mine).pairing("GET", "/api/pair/hello", "x", other), Some(Pass::Refused));
    }

    #[test]
    fn the_door_lets_in_only_its_own_callers_with_the_cookie() {
        let token = "ab".repeat(32);
        let conf = DoorConf { on: true, home_net: true, port: 7777, hosts: vec!["my-pc.tail1.ts.net:7777".into()], passcode: "12345678".into(), token: token.clone() };
        let mine = vec![
            lightsmith_brain::mesh::HomeIp { address: "100.64.0.5".into(), netmask: "255.192.0.0".into() },
            lightsmith_brain::mesh::HomeIp { address: "192.168.1.5".into(), netmask: "255.255.255.0".into() },
        ];
        let k = keeper(conf.clone(), mine.clone());
        let phone: IpAddr = "100.64.0.9".parse().unwrap();
        let cookie = format!("bob_auth={token}");
        assert_eq!(k.admit("my-pc.tail1.ts.net:7777", phone, &cookie), Admit::In);
        assert_eq!(k.admit("100.64.0.5:7777", phone, ""), Admit::SignIn);
        assert_eq!(k.admit("192.168.1.5:7777", "192.168.1.20".parse().unwrap(), &cookie), Admit::In, "the home network, while it is on");
        assert_eq!(k.admit("192.168.1.5:7777", "192.168.2.20".parse().unwrap(), &cookie), Admit::Refused, "another network");
        assert_eq!(k.admit("192.168.1.5:7777", "8.8.8.8".parse().unwrap(), &cookie), Admit::Refused, "the internet");
        assert_eq!(k.admit("evil.example:7777", phone, &cookie), Admit::Refused, "a Host it doesn't answer to");
        assert_eq!(k.admit("100.64.0.5:7778", phone, &cookie), Admit::Refused, "another port");
        let no_home = keeper(DoorConf { home_net: false, ..conf.clone() }, mine.clone());
        assert_eq!(no_home.admit("192.168.1.5:7777", "192.168.1.20".parse().unwrap(), &cookie), Admit::Refused);
        let off = keeper(DoorConf { on: false, ..conf }, mine);
        assert_eq!(off.admit("100.64.0.5:7777", phone, &cookie), Admit::Refused);
    }

    #[test]
    fn five_sign_in_tries_a_minute() {
        let k = keeper(DoorConf::default(), vec![]);
        assert!((0..5).all(|_| k.may_try()));
        assert!(!k.may_try());
    }

    #[test]
    fn only_the_doors_cookie_counts() {
        let t = "ab".repeat(32);
        assert!(has_cookie(&format!("theme=dark; bob_auth={t}"), &t));
        assert!(!has_cookie(&format!("bob_auth={}", "cd".repeat(32)), &t));
        assert!(!has_cookie("bob_auth=", &t));
        assert!(!has_cookie("", &t));
    }

    #[test]
    fn the_form_is_read_as_a_browser_sends_it() {
        assert_eq!(form_field("code=12+34%2556&next=%2Fphone%2F", "code").as_deref(), Some("12 34%56"));
        assert_eq!(form_field("code=1&next=%2Fphone%2F", "next").as_deref(), Some("/phone/"));
        assert_eq!(form_field("x=1", "code"), None);
    }

    #[test]
    fn the_sign_in_page_says_when_the_passcode_was_wrong() {
        assert!(login_page(true).contains("That passcode isn't right."));
        assert!(!login_page(false).contains("isn't right"));
        assert!(login_page(false).contains("action=\"/login\""));
    }
}
