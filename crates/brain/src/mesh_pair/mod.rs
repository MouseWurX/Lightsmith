// Mesh pairing (Bob's bob-net-pair.js, "Pair Bobs"): two devices join without typing a passcode. Settings, Devices,
// Find devices asks Tailscale which of your devices are online (and, with Home network access on, knocks across this
// computer's own home network), and knocks on each. Pair asks one of them; both screens show the same 4-digit number
// and the asked device shows a Yes / No card. On Yes the two swap passcodes and each puts the other in its device list.
// Nothing switches on by itself: pairing only fills the list.
//
// Protocol (pair v1, Bob's, so a Lightsmith and a Bob pair with each other). The asked side is served by bob-core's
// door (crates/core/src/door.rs) before the passcode check, since the asker doesn't know the passcode yet, and only to
// Tailscale callers or callers on this home network while Home network access is on:
//   GET  /api/pair/hello                      -> { bob: true, pair: 1, seal: 1, id, name, device, version, door, ts }
//   POST /api/pair/ask    { pair, name, address, code, commit, token? } -> { id, pub }
//   POST /api/pair/status { id, pub? }        -> { state: waiting | no | gone } or { state: yes, name, address, sealed }
//   POST /api/pair/finish { id, sealed }      -> { ok, added }
// The POSTs need the header x-bob: 1. Limits: 3 asks a minute, one waiting card per caller, cards and answers
// forgotten after 3 minutes, the passcode handed over once, and only to the address that asked.
//
// Sealed pairing (Bob 1.5.213): the asker commits to a one-time X25519 key (sha256 of it) before it sees the other's,
// so a device in the middle can't pick keys that make the numbers match. The number on both screens comes from both
// keys; passcodes and the link key travel sealed with AES-256-GCM under a key made with HKDF-SHA256 from the shared
// secret. This port always pairs sealed and refuses an unsealed ask over the home network, as Bob does; an older Bob
// over Tailscale may still ask unsealed.
//
// This computer's side (the page): GET /api/bob-net/find, GET and POST /api/bob-net/pair, POST /api/bob-net/answer
// (the card's Yes or No), GET /api/bob-net/tailnet (a phone or another device, signed in through the door).
//
// Differences from Bob: introductions (Pass my Bob-Net along) vouch for nobody yet, so an ask with a token is refused
// as one nobody expected. Words say "device" and "Lightsmith" where Bob's said "Bob".

use crate::js::{self, get};
use crate::mesh::{self, HomeIp};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PAIR: u32 = 1;
pub const ASK_FOR_MS: i64 = 3 * 60_000;
const ASKS_A_MINUTE: usize = 3;
const HELLO_MS: u64 = 2000;
/// Find on the home network: this computer's own /24 (or smaller) only, at most 2 networks, 64 knocks at a time.
pub const SCAN_NETS: usize = 2;
pub const SCAN_AT_ONCE: usize = 64;
pub const SCAN_HELLO_MS: u64 = 700;
const OLD_OR_SHUT: &str = "That device won't pair over the home network. If it runs Bob older than 1.5.213, update it first. Otherwise turn on Mesh access and Home network access there (Settings, Mesh), then press Pair again.";

// ---------------------------------------------------------------- sealed pairing

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// A one-time X25519 key: its public half as Bob sends it (the 32 raw bytes in base64), and the private half, used once.
pub struct OneTimeKey {
    pub public: String,
    private: Option<ring::agreement::EphemeralPrivateKey>,
}

impl OneTimeKey {
    pub fn new() -> Option<OneTimeKey> {
        let rng = ring::rand::SystemRandom::new();
        let private = ring::agreement::EphemeralPrivateKey::generate(&ring::agreement::X25519, &rng).ok()?;
        let public = b64(private.compute_public_key().ok()?.as_ref());
        Some(OneTimeKey { public, private: Some(private) })
    }
}

/// rawPub: a public key that is 32 bytes in base64 (43 letters and one =), or None.
fn raw_pub(p: &str) -> Option<Vec<u8>> {
    let ok = p.len() == 44 && p.ends_with('=') && p[..43].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/');
    let r = crate::crypto::base64_decode(p);
    (ok && r.len() == 32).then_some(r)
}

/// commitOf: what the asker sends before it sees the other key.
pub fn commit_of(public: &str) -> String {
    crate::hash::sha256_hex(format!("bob-pair-commit:{public}").as_bytes())
}

/// sealKey's second half, from the shared secret: the key to seal with and the number both screens show.
/// `a` is the asker's public key, `b` the asked device's.
pub fn derive(shared: &[u8], a: &str, b: &str) -> ([u8; 32], String) {
    let salt = format!("{a}|{b}");
    let prk = ring::hkdf::Salt::new(ring::hkdf::HKDF_SHA256, salt.as_bytes()).extract(shared);
    let mut key = [0u8; 32];
    struct Len;
    impl ring::hkdf::KeyType for Len {
        fn len(&self) -> usize {
            32
        }
    }
    prk.expand(&[b"bob-pair-v2 seal"], Len).and_then(|okm| okm.fill(&mut key)).expect("32 bytes is a valid HKDF length");
    (key, number_of(&salt))
}

fn number_of(salt: &str) -> String {
    let h = crate::hash::sha256(format!("bob-pair-v2 number|{salt}").as_bytes());
    (u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 9000 + 1000).to_string()
}

/// sealKey: our private key with their public one. None for a broken key.
fn seal_key(k: &mut OneTimeKey, theirs: &str, a: &str, b: &str) -> Option<([u8; 32], String)> {
    let raw = raw_pub(theirs)?;
    let private = k.private.take()?;
    let peer = ring::agreement::UnparsedPublicKey::new(&ring::agreement::X25519, raw);
    ring::agreement::agree_ephemeral(private, &peer, |shared| derive(shared, a, b)).ok()
}

/// seal: { iv 12 | tag 16 | text } in base64, the text being the JSON.
pub fn seal(key: &[u8; 32], v: &Value) -> String {
    let iv: [u8; 12] = crate::vault::random_bytes(12).try_into().unwrap_or([0; 12]);
    let (ct, tag) = crate::crypto::gcm_seal(key, &iv, &[], v.to_string().as_bytes());
    let mut out = iv.to_vec();
    out.extend_from_slice(&tag);
    out.extend_from_slice(&ct);
    b64(&out)
}

pub fn unseal(key: &[u8; 32], sealed: &str) -> Option<Value> {
    let r = crate::crypto::base64_decode(sealed);
    if r.len() < 29 {
        return None;
    }
    let iv: [u8; 12] = r[..12].try_into().ok()?;
    let plain = crate::crypto::gcm_open(key, &iv, &[], &r[28..], &r[12..28])?;
    serde_json::from_slice(&plain).ok()
}

// ---------------------------------------------------------------- the wire

/// One plain JSON call to another device, before any sign-in: (status, JSON body or null). Err when nothing answered
/// in time. Tests pass a fake.
pub trait Knock: Send + Sync {
    fn call(&self, address: &str, method: &str, path: &str, body: Option<&Value>, ms: u64) -> Result<(u16, Value), String>;
}

/// The real one: HTTP/1.1 over a TCP connection, the time limit on the whole call (these are short questions to
/// another device on the network, not model calls).
pub struct Wire;

impl Knock for Wire {
    fn call(&self, address: &str, method: &str, path: &str, body: Option<&Value>, ms: u64) -> Result<(u16, Value), String> {
        let limit = Duration::from_millis(ms.max(1));
        let to = address.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
        let mut s = TcpStream::connect_timeout(&to, limit).map_err(|e| e.to_string())?;
        let _ = s.set_read_timeout(Some(limit));
        let _ = s.set_write_timeout(Some(limit));
        let text = body.map(Value::to_string).unwrap_or_default();
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAccept: application/json\r\n");
        if body.is_some() {
            req.push_str(&format!("Content-Type: application/json\r\nX-Bob: 1\r\nContent-Length: {}\r\n", text.len()));
        }
        req.push_str("\r\n");
        req.push_str(&text);
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match s.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    if raw.len() > 4 << 20 {
                        return Err("too big".into());
                    }
                }
                Err(e) if raw.is_empty() => return Err(e.to_string()),
                Err(_) => break,
            }
        }
        parse_answer(&raw)
    }
}

/// Status and JSON body of an HTTP/1.1 answer (plain, with Content-Length, or chunked).
pub fn parse_answer(raw: &[u8]) -> Result<(u16, Value), String> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or("no status")?;
    let chunked = head.lines().any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
    let mut rest = raw[end + 4..].to_vec();
    if chunked {
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(p) = rest[i..].windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[i..i + p]).trim().split(';').next().unwrap_or(""), 16).unwrap_or(0);
            i += p + 2;
            if n == 0 || i + n > rest.len() {
                break;
            }
            out.extend_from_slice(&rest[i..i + n]);
            i += n + 2;
        }
        rest = out;
    }
    Ok((status, serde_json::from_slice(&rest).unwrap_or(Value::Null)))
}

// ---------------------------------------------------------------- what pairing needs from this computer

/// A device Tailscale knows (peersFromStatus).
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub name: String,
    pub ip: String,
    pub os: String,
    pub online: bool,
}

/// This computer, as pairing sees it. The real one reads the Brain; tests pass a fake.
pub trait Here: Send + Sync {
    /// The settings, with `share` as config.json holds it.
    fn cfg(&self) -> Value;
    /// Device access (the door) is on with a passcode: doorOpen.
    fn door_open(&self) -> bool;
    /// The door's passcode, opened.
    fn passcode(&self) -> String;
    fn name(&self) -> String;
    fn version(&self) -> String;
    /// This computer's Tailscale addresses.
    fn tailscale_ips(&self) -> Vec<String>;
    /// This computer's home-network addresses with their masks.
    fn home(&self) -> Vec<HomeIp>;
    /// Every address this computer has (none of them is knocked on).
    fn own_ips(&self) -> Vec<String>;
    /// The devices Tailscale knows, or None without Tailscale.
    fn peers(&self) -> Option<Vec<Peer>>;
    fn now(&self) -> i64;
    fn broadcast(&self, ev: Value);
    fn log(&self, kind: &str, text: &str);
    /// The share change Settings would make (cleanSharePatch, then saveShare): Err(why) when refused.
    fn change_share(&self, patch: Value) -> Result<(), String>;
    /// An already paired device's home-network address, saved beside its entry (`home`), so it works without Tailscale.
    fn save_bob_home(&self, address: &str, home: &str) -> bool;
    /// The pair's link key for sealed packets (scut-seal.js saveLinkKey): whether it was kept.
    fn save_link_key(&self, address: &str, key: &str) -> bool;
    /// introductions vouched: the name of the device that introduced this caller with this token, or "".
    fn vouched(&self, _address: &str, _token: &Value) -> String {
        String::new()
    }
}

fn clean(s: &str, n: usize) -> String {
    let t: String = s.chars().filter(|c| !matches!(c, '\u{0}'..='\u{1f}' | '<' | '>' | '"' | '\'' | '`')).collect();
    js::slice(t.trim(), n)
}

fn plain_ip(a: &str) -> &str {
    a.strip_prefix("::ffff:").unwrap_or(a)
}

fn port_of(cfg: &Value) -> u64 {
    get(cfg, "port").and_then(Value::as_u64).filter(|p| *p > 0).unwrap_or(u64::from(crate::home_find::PORT))
}

/// peersFromStatus: `tailscale status --json`'s peers with a Tailscale address, online first, then by name.
pub fn peers_from_status(j: &Value) -> Vec<Peer> {
    let mut out: Vec<Peer> = Vec::new();
    for p in j.get("Peer").and_then(Value::as_object).map(|o| o.values().collect::<Vec<_>>()).unwrap_or_default() {
        let Some(ip) = p.get("TailscaleIPs").and_then(Value::as_array).and_then(|a| a.iter().filter_map(Value::as_str).find(|x| mesh::is_tailscale_ip(x))) else { continue };
        let dns = js::string_or_empty(p.get("DNSName"));
        let host = js::string_or_empty(p.get("HostName"));
        let name = clean(if !host.is_empty() { &host } else if !dns.split('.').next().unwrap_or("").is_empty() { dns.split('.').next().unwrap_or("") } else { ip }, 40);
        out.push(Peer { name, ip: ip.to_string(), os: clean(&js::string_or_empty(p.get("OS")), 20), online: p.get("Online") == Some(&Value::Bool(true)) });
    }
    out.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// scanList: the addresses to knock on for one home network: its /24 at most, never this computer.
pub fn scan_list(address: &str, netmask: &str) -> Vec<String> {
    let q: Vec<i64> = address.split('.').map(|x| x.parse().unwrap_or(-1)).collect();
    let m: Vec<i64> = (if netmask.is_empty() { "255.255.255.0" } else { netmask }).split('.').map(|x| x.parse().unwrap_or(0)).collect();
    if q.len() != 4 || m.len() != 4 || q.iter().any(|x| !(0..=255).contains(x)) {
        return vec![];
    }
    let m3 = m[3] & 255;
    (1..255).filter(|x| *x != q[3] && (x & m3) == (q[3] & m3)).map(|x| format!("{}.{}.{}.{x}", q[0], q[1], q[2])).collect()
}

fn is_link_local(a: &str) -> bool {
    a.starts_with("169.254.")
}

// ---------------------------------------------------------------- the state

struct Ask {
    id: String,
    name: String,
    address: String,
    ip: String,
    code: String,
    at: i64,
    state: String,
    home: bool,
    commit: String,
    key: Option<OneTimeKey>,
    shown: Option<bool>,
    revealed: bool,
    seal: Option<[u8; 32]>,
    handed: bool,
    finished: bool,
    by: String,
}

#[derive(Clone)]
struct Out {
    state: String,
    code: String,
    since: i64,
    by: String,
    seal: Option<[u8; 32]>,
    name: String,
    both: Option<bool>,
    why: String,
}

/// Pairing kept while the brain runs: the cards on this computer and the pairings it started.
pub struct Pairing {
    /// This running brain, so Find never lists it to itself.
    pub self_id: String,
    asks: Mutex<Vec<Ask>>,
    ask_times: Mutex<Vec<i64>>,
    outgoing: Mutex<Vec<(String, Out)>>,
    pub knock: Arc<dyn Knock>,
    /// How often an answer is asked for after Pair.
    pub poll: Duration,
}

impl Default for Pairing {
    fn default() -> Self {
        Pairing::new(Arc::new(Wire))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// matchCode: a 4-digit number.
fn match_code() -> String {
    let r = crate::vault::random_bytes(4);
    (u32::from_be_bytes([r[0], r[1], r[2], r[3]]) % 9000 + 1000).to_string()
}

impl Pairing {
    pub fn new(knock: Arc<dyn Knock>) -> Pairing {
        Pairing { self_id: hex(&crate::vault::random_bytes(8)), asks: Mutex::new(vec![]), ask_times: Mutex::new(vec![]), outgoing: Mutex::new(vec![]), knock, poll: Duration::from_secs(2) }
    }

    // ------------------------------------------------ the device being asked

    pub fn hello(&self, h: &dyn Here) -> Value {
        json!({ "bob": true, "pair": PAIR, "seal": 1, "id": self.self_id, "name": h.name(), "device": "computer", "version": h.version(), "door": h.door_open(), "ts": h.tailscale_ips().first().cloned().unwrap_or_default() })
    }

    /// tailnet: names and Tailscale addresses of your devices that are online (at most 40), for a phone signed in here.
    pub fn tailnet(&self, h: &dyn Here) -> Value {
        match h.peers() {
            None => json!({ "tailscale": false, "peers": [] }),
            Some(p) => json!({ "tailscale": true, "peers": p.iter().filter(|x| x.online).take(40).map(|x| json!({ "name": x.name, "ip": x.ip, "os": x.os })).collect::<Vec<_>>() }),
        }
    }

    fn home_caller(h: &dyn Here, cfg: &Value, ip: &str) -> bool {
        mesh::home_on(cfg) && mesh::clean_home_address(ip, &h.home()).is_some()
    }

    fn home_mine(h: &dyn Here, cfg: &Value, ip: &str) -> String {
        if !mesh::home_on(cfg) {
            return String::new();
        }
        h.home().into_iter().find(|q| mesh::same_net(&q.address, ip, &q.netmask)).map(|m| format!("{}:{}", m.address, port_of(cfg))).unwrap_or_default()
    }

    fn tidy(&self, h: &dyn Here, asks: &mut Vec<Ask>) {
        let now = h.now();
        asks.retain(|a| {
            let keep = now - a.at <= ASK_FOR_MS;
            if !keep && a.state == "waiting" {
                h.broadcast(json!({ "type": "pair-gone", "id": a.id }));
            }
            keep
        });
    }

    fn card(h: &dyn Here, a: &Ask) -> Value {
        let known = js::at(&h.cfg(), &["share", "borrow", "bobs"]).and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| js::string_or_empty(get(x, "address")) == a.address));
        json!({ "type": "pair-ask", "id": a.id, "name": a.name, "address": a.address, "number": a.code, "already": known })
    }

    /// POST /api/pair/ask from `remote`: (status, answer).
    pub fn ask(&self, h: &dyn Here, b: &Value, remote: &str) -> (u16, Value) {
        let mut asks = self.asks.lock().unwrap();
        self.tidy(h, &mut asks);
        let cfg = h.cfg();
        let ip = plain_ip(remote).to_string();
        let home = !mesh::is_tailscale_ip(&ip) && Self::home_caller(h, &cfg, &ip);
        let err = |code: u16, e: &str| (code, json!({ "error": e }));
        if !mesh::is_tailscale_ip(&ip) && !home {
            return err(403, "Tailscale or this home network only");
        }
        if js::number(get(b, "pair")) != PAIR as f64 {
            return err(400, "Different pairing version. Update both devices.");
        }
        let commit = js::string_or_empty(get(b, "commit"));
        let commit = if commit.len() == 64 && commit.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) { commit } else { String::new() };
        if home && commit.is_empty() {
            return err(400, "Pairing over the home network needs Bob 1.5.213 or newer, or Lightsmith, on both. Update the other device.");
        }
        let home_ips = h.home();
        let address = mesh::clean_bob_address(&cfg, &js::string_or_empty(get(b, "address")), &|| home_ips.clone());
        let Some(address) = address.filter(|a| a.split(':').next() == Some(ip.as_str())) else { return err(400, "That address isn't the one you called from.") };
        let code = js::string_or_empty(get(b, "code"));
        if code.len() != 4 || !code.bytes().all(|c| c.is_ascii_digit()) {
            return err(400, "no number");
        }
        let now = h.now();
        let mut times = self.ask_times.lock().unwrap();
        times.retain(|t| now - t <= 60_000);
        if times.len() >= ASKS_A_MINUTE {
            return err(429, "Too many pairing asks. Wait a minute.");
        }
        asks.retain(|a| {
            let same = a.ip == ip && a.state == "waiting";
            if same {
                h.broadcast(json!({ "type": "pair-gone", "id": a.id }));
            }
            !same
        });
        times.push(now);
        let name = clean(&js::string_or_empty(get(b, "name")), 40);
        let mut ask = Ask {
            id: hex(&crate::vault::random_bytes(16)),
            name: if name.is_empty() { ip.clone() } else { name },
            address,
            ip: ip.clone(),
            code,
            at: now,
            state: "waiting".into(),
            home,
            commit: commit.clone(),
            key: None,
            shown: None,
            revealed: false,
            seal: None,
            handed: false,
            finished: false,
            by: String::new(),
        };
        if !commit.is_empty() {
            let Some(k) = OneTimeKey::new() else { return err(500, "No one-time key could be made.") };
            ask.key = Some(k);
            ask.shown = Some(false);
        }
        let pubkey = ask.key.as_ref().map(|k| k.public.clone());
        let answer = |id: &str| {
            let mut o = json!({ "id": id });
            if let Some(p) = &pubkey {
                o["pub"] = json!(p);
            }
            (200, o)
        };
        if let Some(token) = get(b, "token") {
            let by = h.vouched(&ask.address, token);
            if by.is_empty() {
                return err(403, "Nobody here is expecting that introduction.");
            }
            ask.state = "yes".into();
            ask.by = by.clone();
            h.log("bob-net", &format!("{by} introduced {} ({ip}): pairing without a card", ask.name));
            let id = ask.id.clone();
            asks.push(ask);
            return answer(&id);
        }
        if commit.is_empty() {
            h.broadcast(Self::card(h, &ask));
        }
        h.log("bob-net", &format!("{} ({ip}) asked to pair{}", ask.name, if home { " over the home network" } else { "" }));
        let id = ask.id.clone();
        asks.push(ask);
        answer(&id)
    }

    /// Sealed pairing: the asker's key, once, matching what it committed to. Then the number is known and the card shows.
    fn reveal(h: &dyn Here, a: &mut Ask, public: &str) {
        if a.seal.is_some() || a.commit.is_empty() || a.revealed {
            return;
        }
        a.revealed = true;
        let ours = a.key.as_ref().map(|k| k.public.clone()).unwrap_or_default();
        let k = if commit_of(public) == a.commit { a.key.as_mut().and_then(|key| seal_key(key, public, public, &ours)) } else { None };
        let Some((key, number)) = k else {
            a.state = "no".into();
            h.log("bob-net", &format!("pairing with {}: its key didn't match, so no", a.name));
            return;
        };
        a.seal = Some(key);
        a.code = number;
        a.shown = Some(true);
        if a.state == "waiting" {
            h.broadcast(Self::card(h, a));
        }
    }

    /// Cards still waiting, for a window that opens after the ask came in.
    pub fn waiting(&self, h: &dyn Here) -> Vec<Value> {
        let mut asks = self.asks.lock().unwrap();
        self.tidy(h, &mut asks);
        asks.iter().filter(|a| a.state == "waiting" && a.shown != Some(false)).map(|a| Self::card(h, a)).collect()
    }

    /// The owner pressed Yes or No on the card (this computer only).
    pub fn answer(&self, h: &dyn Here, id: &str, yes: bool) -> Value {
        let mut asks = self.asks.lock().unwrap();
        self.tidy(h, &mut asks);
        let Some(a) = asks.iter_mut().find(|a| a.id == id && a.state == "waiting" && a.shown != Some(false)) else {
            return json!({ "ok": false, "why": "That pairing card is too old now. Press Pair again on the other device." });
        };
        if yes && !h.door_open() {
            return json!({ "ok": false, "why": "Turn on Mesh access here first (Settings, Mesh)." });
        }
        a.state = if yes { "yes" } else { "no" }.into();
        a.at = h.now();
        h.broadcast(json!({ "type": "pair-gone", "id": a.id }));
        h.log("bob-net", &format!("pairing with {}: {} (your click)", a.name, if yes { "yes" } else { "no" }));
        json!({ "ok": true, "name": a.name })
    }

    /// POST /api/pair/status from `remote`.
    pub fn status(&self, h: &dyn Here, id: &str, remote: &str, public: Option<&Value>) -> Value {
        let mut asks = self.asks.lock().unwrap();
        self.tidy(h, &mut asks);
        let Some(a) = asks.iter_mut().find(|a| a.id == id && a.ip == plain_ip(remote)) else { return json!({ "state": "gone" }) };
        if !a.commit.is_empty() && a.seal.is_none() {
            if let Some(p) = public {
                Self::reveal(h, a, &js::string(Some(p)));
            }
            let st = if a.seal.is_some() && a.state != "no" {
                "waiting"
            } else if a.seal.is_some() {
                "no"
            } else if a.state == "waiting" && !a.revealed {
                "waiting"
            } else {
                "no"
            };
            return json!({ "state": st });
        }
        if a.state != "yes" {
            return json!({ "state": a.state });
        }
        if a.handed {
            return json!({ "state": "gone" });
        }
        a.handed = true;
        let cfg = h.cfg();
        let mine = if a.home { Self::home_mine(h, &cfg, &a.ip) } else { h.tailscale_ips().first().map(|ip| format!("{ip}:{}", port_of(&cfg))).unwrap_or_default() };
        let link = crate::mesh_seal::new_link_key();
        let kept = h.save_link_key(&a.ip, &link);
        let mut secret = json!({ "passcode": h.passcode() });
        if kept {
            secret["linkKey"] = json!(link);
        }
        match &a.seal {
            Some(k) => json!({ "state": "yes", "name": h.name(), "address": mine, "sealed": seal(k, &secret) }),
            None => {
                let mut o = secret;
                o["state"] = json!("yes");
                o["name"] = json!(h.name());
                o["address"] = json!(mine);
                o
            }
        }
    }

    /// POST /api/pair/finish: the asker's own passcode, after our yes, puts it on our device list. Without one (its door
    /// is off) it can use this computer, but this computer can't use it.
    pub fn finish(&self, h: &dyn Here, b: &Value, remote: &str) -> Value {
        let mut asks = self.asks.lock().unwrap();
        let id = js::string_or_empty(get(b, "id"));
        let Some(i) = asks.iter().position(|a| a.id == id && a.ip == plain_ip(remote) && a.state == "yes" && !a.finished) else { return json!({ "ok": false }) };
        asks[i].finished = true;
        let a = &asks[i];
        let passcode = match &a.seal {
            Some(k) => get(b, "sealed").map(|s| unseal(k, &js::string(Some(s)))).flatten().map(|v| js::string_or_empty(get(&v, "passcode"))).unwrap_or_default(),
            None => js::string_or_empty(get(b, "passcode")),
        };
        let passcode = passcode.trim().to_string();
        let both = passcode.chars().count() >= 6;
        if both {
            if let Err(e) = h.change_share(json!({ "addBob": { "name": a.name, "address": a.address, "passcode": passcode } })) {
                h.log("bob-net", &format!("couldn't add {}: {e}", a.name));
                return json!({ "ok": false, "why": e });
            }
        }
        let a = asks.remove(i);
        let mut ev = json!({ "type": "pair-done", "name": a.name, "both": both });
        if !a.by.is_empty() {
            ev["by"] = json!(a.by);
        }
        h.broadcast(ev);
        json!({ "ok": true, "added": both })
    }

    // ------------------------------------------------ this computer asking

    /// knock: a hello at one address.
    pub fn knock_at(&self, ip: &str, port: u64, ms: u64) -> Value {
        match self.knock.call(&format!("{ip}:{port}"), "GET", "/api/pair/hello", None, ms) {
            Ok((st, j)) if (200..300).contains(&st) && get(&j, "bob") == Some(&Value::Bool(true)) => {
                let id = clean(&js::string_or_empty(get(&j, "id")), 24);
                json!({ "bob": true, "pair": js::number(get(&j, "pair")).max(0.0) as u64, "seal": js::number(get(&j, "seal")).max(0.0) as u64, "self": !id.is_empty() && id == self.self_id,
                        "id": id, "version": clean(&js::string_or_empty(get(&j, "version")), 20), "kind": clean(&js::string_or_empty(get(&j, "device")), 20), "name": clean(&js::string_or_empty(get(&j, "name")), 40) })
            }
            Ok((403, j)) => json!({ "bob": false, "why": "door", "old": js::string_or_empty(get(&j, "error")).starts_with("Pairing goes over") }),
            Ok(_) => json!({ "bob": false, "why": "other" }),
            Err(_) => json!({ "bob": false, "why": "quiet" }),
        }
    }

    /// find: your devices on Tailscale, each with whether Lightsmith or Bob answered there and whether it is already on
    /// your list; with Home network access on, also the addresses on this home network where one answered.
    pub fn find(&self, h: &dyn Here) -> Value {
        let cfg = h.cfg();
        let port = port_of(&cfg);
        let peers = h.peers();
        let mut rows: Vec<Value> = Vec::new();
        if let Some(peers) = &peers {
            let online: Vec<&Peer> = peers.iter().filter(|p| p.online).take(20).collect();
            let seen: Vec<(Value, u64)> = std::thread::scope(|s| {
                let hs: Vec<_> = online
                    .iter()
                    .map(|p| {
                        s.spawn(move || {
                            let hh = self.knock_at(&p.ip, port, HELLO_MS);
                            if hh["bob"] != true && port != 7777 {
                                let h2 = self.knock_at(&p.ip, 7777, HELLO_MS);
                                if h2["bob"] == true || (h2["why"] == "door" && hh["why"] != "door") {
                                    return (h2, 7777);
                                }
                            }
                            (hh, port)
                        })
                    })
                    .collect();
                hs.into_iter().map(|x| x.join().unwrap_or((json!({ "bob": false, "why": "quiet" }), port))).collect()
            });
            for (p, (hh, at)) in online.iter().zip(seen) {
                if hh["self"] == true {
                    continue;
                }
                let mut r = hh.clone();
                let n = js::string_or_empty(get(&hh, "name"));
                r["name"] = json!(if n.is_empty() { p.name.clone() } else { n });
                r["device"] = json!(p.name);
                r["os"] = json!(p.os);
                r["address"] = json!(format!("{}:{at}", p.ip));
                r["via"] = json!("tailscale");
                rows.push(r);
            }
        }
        let home = if mesh::home_on(&cfg) { Some(self.scan_home(h, port)) } else { None };
        for x in home.clone().unwrap_or_default() {
            let mut r = x.clone();
            let n = js::string_or_empty(get(&x, "name"));
            r["device"] = json!(if n.is_empty() { js::string_or_empty(get(&x, "address")).split(':').next().unwrap_or("").to_string() } else { n });
            r["os"] = json!("");
            r["via"] = json!("home");
            rows.push(r);
        }
        if peers.is_none() && home.is_none() {
            return json!({ "tailscale": false, "home": false, "bobs": [] });
        }
        let offline: Vec<String> = peers.clone().unwrap_or_default().into_iter().filter(|p| !p.online).map(|p| p.name).collect();
        json!({ "tailscale": peers.is_some(), "home": home.is_some(), "bobs": self.group(h, rows), "offline": offline })
    }

    /// group: one row per device, however many addresses it answered on. The address Pair uses is the home one while
    /// Home network access is on. A device already paired by its Tailscale address gets its home address saved too.
    fn group(&self, h: &dyn Here, rows: Vec<Value>) -> Vec<Value> {
        let host = |x: &str| x.split('.').next().unwrap_or("").to_lowercase();
        let s = |r: &Value, k: &str| js::string_or_empty(get(r, k));
        let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
        let mut later = Vec::new();
        for r in rows {
            if s(&r, "id").is_empty() && r["bob"] != true && s(&r, "via") == "tailscale" {
                later.push(r);
                continue;
            }
            let key = if !s(&r, "id").is_empty() {
                format!("id:{}", s(&r, "id"))
            } else if r["bob"] == true && !s(&r, "name").is_empty() {
                format!("name:{}", host(&s(&r, "name")))
            } else {
                format!("at:{}", s(&r, "address"))
            };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, l)) => l.push(r),
                None => groups.push((key, vec![r])),
            }
        }
        for r in later {
            let dev = host(&s(&r, "device"));
            match groups.iter_mut().find(|(_, l)| l.iter().any(|x| !s(x, "name").is_empty() && host(&s(x, "name")) == dev)) {
                Some((_, l)) => l.push(r),
                None => groups.push((format!("at:{}", s(&r, "address")), vec![r])),
            }
        }
        let cfg = h.cfg();
        let home_first = mesh::home_on(&cfg);
        let rank = |r: &Value| {
            let good = r["bob"] == true && r["needsUpdate"] != true && js::number(get(r, "pair")) >= 1.0;
            (if good { 0 } else { 2 }) + if home_first { if s(r, "via") == "home" { 0 } else { 1 } } else if s(r, "via") == "home" { 1 } else { 0 }
        };
        let saved: Vec<Value> = js::at(&cfg, &["share", "borrow", "bobs"]).and_then(Value::as_array).cloned().unwrap_or_default();
        let mut homes_to_save: Vec<(String, String)> = Vec::new();
        let outgoing = self.outgoing.lock().unwrap();
        let mut out = Vec::new();
        for (_, mut list) in groups {
            list.sort_by_key(|r| rank(r));
            let top = list[0].clone();
            let mut addrs: Vec<String> = Vec::new();
            for r in &list {
                let a = s(r, "address");
                if !addrs.contains(&a) {
                    addrs.push(a);
                }
            }
            let home_at = list.iter().find(|r| s(r, "via") == "home" && r["bob"] == true && r["needsUpdate"] != true).map(|r| s(r, "address")).unwrap_or_default();
            let ts_row = list.iter().find(|r| s(r, "via") == "tailscale");
            let entry = saved.iter().find(|x| addrs.contains(&s(x, "address"))).or_else(|| {
                (top["bob"] == true && !s(&top, "name").is_empty()).then(|| saved.iter().find(|x| s(x, "name") == s(&top, "name") && mesh::is_tailscale_ip(s(x, "address").split(':').next().unwrap_or("")))).flatten()
            });
            if let Some(e) = entry {
                if !home_at.is_empty() && home_at != s(e, "address") && s(e, "home") != home_at {
                    homes_to_save.push((s(e, "address"), home_at.clone()));
                }
            }
            let mut row = top.clone();
            let top_name = s(&top, "name");
            row["device"] = json!(ts_row.map(|r| s(r, "device")).filter(|d| !d.is_empty()).unwrap_or_else(|| if top_name.is_empty() { s(&top, "device") } else { top_name.clone() }));
            row["os"] = json!(ts_row.map(|r| s(r, "os")).filter(|d| !d.is_empty()).unwrap_or_else(|| s(&top, "os")));
            row["also"] = json!(addrs.iter().filter(|a| **a != s(&top, "address")).collect::<Vec<_>>());
            row["paired"] = json!(entry.is_some());
            row["pairing"] = outgoing.iter().find(|(a, _)| *a == s(&top, "address")).map(|(a, o)| Self::view(a, o)).unwrap_or(Value::Null);
            out.push(row);
        }
        drop(outgoing);
        if !homes_to_save.is_empty() {
            for (address, home) in homes_to_save {
                if h.save_bob_home(&address, &home) {
                    h.log("settings", "Mesh: saved the home-network address of an already paired device, so it works without Tailscale");
                }
            }
        }
        out
    }

    /// scanHome: every address on this computer's home networks (never its own, never 169.254), on its port and on 7777.
    fn scan_home(&self, h: &dyn Here, port: u64) -> Vec<Value> {
        let nets: Vec<HomeIp> = h.home().into_iter().filter(|m| !is_link_local(&m.address)).take(SCAN_NETS).collect();
        let mut own: Vec<String> = h.home().into_iter().map(|m| m.address).collect();
        own.extend(h.own_ips());
        let mut list: Vec<String> = Vec::new();
        for n in &nets {
            for ip in scan_list(&n.address, &n.netmask) {
                if !own.contains(&ip) && !list.contains(&ip) {
                    list.push(ip);
                }
            }
        }
        let mut ports = vec![port];
        if port != 7777 {
            ports.push(7777);
        }
        let tries: Vec<(String, u64)> = list.iter().flat_map(|ip| ports.iter().map(move |p| (ip.clone(), *p))).collect();
        let mut out = Vec::new();
        for part in tries.chunks(SCAN_AT_ONCE) {
            let seen: Vec<Value> = std::thread::scope(|s| {
                let hs: Vec<_> = part.iter().map(|(ip, p)| s.spawn(move || self.knock_at(ip, *p, SCAN_HELLO_MS))).collect();
                hs.into_iter().map(|x| x.join().unwrap_or(json!({ "bob": false }))).collect()
            });
            for ((ip, p), hh) in part.iter().zip(seen) {
                let old = hh["old"] == true;
                if (hh["bob"] == true && hh["self"] != true) || old {
                    let mut r = json!({ "address": format!("{ip}:{p}") });
                    for (k, v) in hh.as_object().cloned().unwrap_or_default() {
                        r[k] = v;
                    }
                    if old || (hh["bob"] == true && js::number(get(&hh, "seal")) == 0.0) {
                        r["needsUpdate"] = json!(true);
                    }
                    out.push(r);
                }
            }
        }
        out
    }

    fn view(address: &str, j: &Out) -> Value {
        let mut o = json!({ "address": address, "state": j.state, "code": j.code, "since": j.since });
        if !j.by.is_empty() {
            o["by"] = json!(j.by);
        }
        o
    }

    /// GET /api/bob-net/pair: the pairings this computer started.
    pub fn outgoing_view(&self) -> Value {
        let mut m = Map::new();
        for (a, j) in self.outgoing.lock().unwrap().iter() {
            let mut o = json!({ "state": j.state, "code": j.code });
            if !j.name.is_empty() {
                o["name"] = json!(j.name);
            }
            if let Some(b) = j.both {
                o["both"] = json!(b);
            }
            if !j.why.is_empty() {
                o["why"] = json!(j.why);
            }
            if !j.by.is_empty() {
                o["by"] = json!(j.by);
            }
            m.insert(a.clone(), o);
        }
        Value::Object(m)
    }

    /// pairWith: ask one device. Returns at once with the number to match; the answer is collected in the background
    /// (`h` moves to that thread). Err(words) when it can't start.
    pub fn pair_with(self: &Arc<Self>, h: Arc<dyn Here>, address_in: &str, token: Option<Value>, by: &str) -> Result<Value, String> {
        let cfg = h.cfg();
        let home_ips = h.home();
        let address = mesh::clean_address(address_in).or_else(|| if mesh::home_on(&cfg) { mesh::clean_home_address(address_in, &home_ips) } else { None });
        let Some(address) = address else {
            return Err(if mesh::home_on(&cfg) {
                "Give the device's Tailscale address (100.x.y.z), its Tailscale name, or its address on this home network.".into()
            } else {
                "Give the device's Tailscale address (100.x.y.z) or its Tailscale name.".into()
            });
        };
        let home = mesh::clean_address(address_in).is_none();
        if let Some((_, cur)) = self.outgoing.lock().unwrap().iter().find(|(a, _)| *a == address) {
            if cur.state == "waiting" {
                return Ok(Self::view(&address, cur));
            }
        }
        // With its own port, since Lightsmith's isn't Bob's 7777 (a bare address is read as a Bob's).
        let mine = if home { Self::home_mine(h.as_ref(), &cfg, address.split(':').next().unwrap_or("")) } else { h.tailscale_ips().first().map(|ip| format!("{ip}:{}", port_of(&cfg))).unwrap_or_default() };
        if mine.is_empty() {
            return Err("This computer isn't on Tailscale right now. Open Tailscale and sign in, then try again.".into());
        }
        let mut code = match_code();
        let Some(mut key) = OneTimeKey::new() else { return Err("No one-time key could be made.".into()) };
        let mut body = json!({ "pair": PAIR, "name": h.name(), "address": mine, "code": code, "commit": commit_of(&key.public) });
        if let Some(t) = &token {
            body["token"] = t.clone();
        }
        let (st, j) = self.knock.call(&address, "POST", "/api/pair/ask", Some(&body), 4000).map_err(|_| "No device answered there. Is Lightsmith or Bob open on it, with Mesh access on?".to_string())?;
        if st == 403 {
            return Err(if home { OLD_OR_SHUT.into() } else { "Mesh access is off on that device. Turn it on there (Settings, Mesh), then press Pair again.".into() });
        }
        if st == 404 {
            return Err("That device is too old to pair. Update it, or add it by hand under Mesh devices.".into());
        }
        let id = js::string_or_empty(get(&j, "id"));
        if !(200..300).contains(&st) || id.is_empty() {
            let e = js::string_or_empty(get(&j, "error"));
            return Err(if e.is_empty() { format!("That device said no ({st}).") } else { e });
        }
        let mut seal_with = None;
        if let Some(theirs) = get(&j, "pub").map(|p| js::string(Some(p))) {
            let ours = key.public.clone();
            let Some((k, n)) = seal_key(&mut key, &theirs, &ours, &theirs) else { return Err("That device sent a broken pairing key. Press Pair again.".into()) };
            seal_with = Some(k);
            code = n;
            let _ = self.knock.call(&address, "POST", "/api/pair/status", Some(&json!({ "id": id, "pub": ours })), 4000);
        } else if home {
            return Err("That device is too old to pair over the home network. Update it to Bob 1.5.213 or newer.".into());
        }
        let job = Out { state: "waiting".into(), code, since: h.now(), by: by.to_string(), seal: seal_with, name: String::new(), both: None, why: String::new() };
        let view = Self::view(&address, &job);
        {
            let mut o = self.outgoing.lock().unwrap();
            o.retain(|(a, _)| *a != address);
            o.push((address.clone(), job));
        }
        let me = Arc::clone(self);
        std::thread::spawn(move || me.collect(h.as_ref(), &address, &id));
        Ok(view)
    }

    fn set_out(&self, address: &str, f: impl FnOnce(&mut Out)) {
        if let Some((_, o)) = self.outgoing.lock().unwrap().iter_mut().find(|(a, _)| a == address) {
            f(o);
        }
    }

    fn out_of(&self, address: &str) -> Option<Out> {
        self.outgoing.lock().unwrap().iter().find(|(a, _)| a == address).map(|(_, o)| o.clone())
    }

    /// collect: ask for the answer every couple of seconds until yes, no, or 3 minutes and 10 seconds.
    fn collect(&self, h: &dyn Here, address: &str, id: &str) {
        let Some(job) = self.out_of(address) else { return };
        let post = |path: &str, body: Value| self.knock.call(address, "POST", path, Some(&body), 4000).map(|(_, j)| j).unwrap_or_else(|_| json!({ "state": "quiet" }));
        let mut quiet = 0;
        while h.now() - job.since < ASK_FOR_MS + 10_000 {
            std::thread::sleep(self.poll);
            let s = post("/api/pair/status", json!({ "id": id }));
            let state = js::string_or_empty(get(&s, "state"));
            if state == "quiet" {
                quiet += 1;
                if quiet >= 10 {
                    break;
                }
                continue;
            }
            quiet = 0;
            match state.as_str() {
                "waiting" => continue,
                "no" => {
                    self.set_out(address, |o| o.state = "no".into());
                    return;
                }
                "yes" => {}
                _ => break,
            }
            let boxed = match &job.seal {
                Some(k) => get(&s, "sealed").and_then(|b| unseal(k, &js::string(Some(b)))),
                None => Some(s.clone()),
            };
            let Some(boxed) = boxed else {
                self.set_out(address, |o| {
                    o.state = "failed".into();
                    o.why = "The passcode didn't arrive safely. Press Pair again.".into();
                });
                return;
            };
            let them = js::string_or_empty(get(&boxed, "passcode"));
            let n = clean(&js::string_or_empty(get(&s, "name")), 40);
            let name = if n.is_empty() { address.split(':').next().unwrap_or("").to_string() } else { n };
            if let Err(e) = h.change_share(json!({ "addBob": { "name": name, "address": address, "passcode": them } })) {
                self.set_out(address, |o| {
                    o.state = "failed".into();
                    o.why = e;
                });
                post("/api/pair/finish", json!({ "id": id }));
                return;
            }
            let link = js::string_or_empty(get(&boxed, "linkKey"));
            if link.len() == 64 && link.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
                h.save_link_key(address, &link);
            }
            let ours = if h.door_open() { h.passcode() } else { String::new() };
            post("/api/pair/finish", match &job.seal {
                Some(k) => json!({ "id": id, "sealed": seal(k, &json!({ "passcode": ours })) }),
                None => json!({ "id": id, "passcode": ours }),
            });
            let both = !ours.is_empty();
            self.set_out(address, |o| {
                o.state = "paired".into();
                o.name = name.clone();
                o.both = Some(both);
            });
            let by = if job.by.is_empty() { String::new() } else { format!(", introduced by {}", job.by) };
            h.log("bob-net", &format!("paired with {name}{}{by}", if both { " (both ways)" } else { " (one way: this door is off)" }));
            let mut ev = json!({ "type": "pair-done", "name": name, "both": both, "asker": true });
            if !job.by.is_empty() {
                ev["by"] = json!(job.by);
            }
            h.broadcast(ev);
            return;
        }
        self.set_out(address, |o| o.state = "timeout".into());
    }
}

// ---------------------------------------------------------------- this computer, read from the brain

/// The real `Here`: the brain's settings, its door, Tailscale through its program, the logbook and the window.
pub struct BrainHere(pub Brain);

impl Here for BrainHere {
    fn cfg(&self) -> Value {
        mesh::cfg_with_saved_share(&self.0)
    }
    fn door_open(&self) -> bool {
        let d = crate::phone::door_conf(&self.0);
        d.on && d.passcode.chars().count() >= 6
    }
    fn passcode(&self) -> String {
        crate::phone::door_conf(&self.0).passcode
    }
    fn name(&self) -> String {
        my_name(&self.0)
    }
    fn version(&self) -> String {
        crate::catalog::version_label()
    }
    fn tailscale_ips(&self) -> Vec<String> {
        crate::phone::tailscale_ips(&self.0)
    }
    fn home(&self) -> Vec<HomeIp> {
        mesh::home_ips(&self.0)
    }
    fn own_ips(&self) -> Vec<String> {
        mesh::own_ipv4s(&self.0).into_iter().map(|m| m.address).collect()
    }
    fn peers(&self) -> Option<Vec<Peer>> {
        let exe = crate::phone::tailscale_exe(&self.0.machine.platform, &|p| p.is_file());
        let out = self.0.outside.run(&exe, &["status".into(), "--json".into()], Duration::from_secs(4))?;
        serde_json::from_str::<Value>(&out).ok().map(|j| peers_from_status(&j))
    }
    fn now(&self) -> i64 {
        js::now_ms() as i64
    }
    fn broadcast(&self, ev: Value) {
        crate::chat_writes::broadcast(&self.0, ev);
    }
    fn log(&self, kind: &str, text: &str) {
        crate::logbook::log(&self.0.cfg(), kind, text);
    }
    fn change_share(&self, patch: Value) -> Result<(), String> {
        mesh::save_share_patch(&self.0, &patch).map(|_| ())
    }
    fn save_bob_home(&self, address: &str, home: &str) -> bool {
        mesh::save_bob_home(&self.0, address, home).is_ok()
    }
    fn save_link_key(&self, address: &str, key: &str) -> bool {
        crate::mesh_seal::save_link_key(&self.0, address, key)
    }
}

/// myName: this computer's name on the Mesh ("desk", "handheld"), as Tailscale shows it too.
pub fn my_name(b: &Brain) -> String {
    let env = |k: &str| b.machine.env.get(k).cloned().unwrap_or_default();
    let mut n = env("COMPUTERNAME");
    if n.is_empty() {
        n = env("HOSTNAME");
    }
    if n.is_empty() {
        n = b.outside.run("hostname", &[], Duration::from_secs(2)).unwrap_or_default();
    }
    let n = clean(n.trim().split('.').next().unwrap_or(""), 40);
    if n.is_empty() {
        "Lightsmith".into()
    } else {
        n
    }
}

fn here(b: &Brain) -> Arc<dyn Here> {
    Arc::new(BrainHere(b.twin()))
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn only_here(c: &Call) -> Option<Reply> {
    (!c.local).then(|| Reply::err(403, "Pairing can only be done on this computer itself."))
}

// ---------------------------------------------------------------- routes

/// GET /api/pair/hello (through the door, before the passcode).
pub fn get_hello(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(b.pairing.hello(here(b).as_ref()))
}

/// POST /api/pair/ask.
pub fn post_ask(b: &Brain, c: &Call) -> Reply {
    let (st, v) = b.pairing.ask(here(b).as_ref(), &body(c), &c.from);
    Reply { status: st, ..Reply::ok(v) }
}

/// POST /api/pair/status.
pub fn post_status(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(b.pairing.status(here(b).as_ref(), &js::string_or_empty(get(&bd, "id")), &c.from, get(&bd, "pub")))
}

/// POST /api/pair/finish.
pub fn post_finish(b: &Brain, c: &Call) -> Reply {
    Reply::ok(b.pairing.finish(here(b).as_ref(), &body(c), &c.from))
}

/// GET /api/bob-net/find: Find devices, with the door's state for the page.
pub fn get_find(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = only_here(c) {
        return r;
    }
    let h = here(b);
    let mut v = b.pairing.find(h.as_ref());
    let d = crate::phone::door_conf(b);
    let cfg = h.cfg();
    let home_net = crate::phone::home_net_on(get(&cfg, "remote"));
    v["door"] = json!(d.on);
    v["live"] = json!(b.door.get().is_some_and(|x| x.live()));
    v["here"] = json!(!h.tailscale_ips().is_empty() || (home_net && !h.home().is_empty()));
    v["homeNet"] = json!(home_net);
    Reply::ok(v)
}

/// GET /api/bob-net/pair: the pairings this computer started, and the cards still waiting here.
pub fn get_pair(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = only_here(c) {
        return r;
    }
    Reply::ok(json!({ "pairing": b.pairing.outgoing_view(), "cards": b.pairing.waiting(here(b).as_ref()) }))
}

/// POST /api/bob-net/pair { address }: ask one device.
pub fn post_pair(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = only_here(c) {
        return r;
    }
    let address = js::string_or_empty(get(&body(c), "address"));
    match b.pairing.pair_with(here(b), &address, None, "") {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

/// POST /api/bob-net/answer { id, yes }: the card's Yes or No.
pub fn post_answer(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = only_here(c) {
        return r;
    }
    let bd = body(c);
    Reply::ok(b.pairing.answer(here(b).as_ref(), &js::string_or_empty(get(&bd, "id")), get(&bd, "yes") == Some(&Value::Bool(true))))
}

/// GET /api/bob-net/tailnet: your Tailscale devices, for a phone or another device signed in through the door.
pub fn get_tailnet(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, "only from your phone or another of your devices");
    }
    Reply::ok(b.pairing.tailnet(here(b).as_ref()))
}

#[cfg(test)]
mod tests;
