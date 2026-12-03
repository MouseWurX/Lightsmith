// Pair Bobs (bob-net-pair.js): Find my other Bobs, Pair, the Yes card, and the pairing door other Bobs knock on
// (/api/pair/hello, ask, status, finish). Sealed pairing (pair v2: both Bobs say seal: 1) agrees a key with X25519 and
// seals the passcodes with AES-256-GCM, so they never cross a plain home network as words; the four-digit number both
// screens show comes from both one-time keys. The asks, cards and pairings under way are Node's memory, kept here in
// `PairMem` while the brain runs. Every call goes through the brain's `Wire`, so tests pair two Bobs on 127.0.0.1.
//
// Node behaviour kept: a pairing collects its answer every two seconds (POLL_MS) for three minutes and ten seconds;
// asks are limited to three a minute and one waiting card per caller; the passcode goes out once, only to the address
// that asked. Tailscale's device list is read from `tailscale status --json` through `Outside`, its names ordered as
// localeCompare orders plain names (letters, digits, space, _ - .; any other character falls back to code-point
// order, unproven in our lab, as we have yet to test it against ICU).

use crate::bob_net::{clean_address, home_on, is_tailscale_ip};
use crate::crypto::{gcm_open, gcm_seal, random_bytes, random_hex, x25519, x25519_public};
use crate::js::{self, get, truthy};
use crate::lenders::{self, door_open, net_cfg, passcode_of};
use crate::net_here::{door_ips, is_link_local, same_net, scan_list, Nic};
use crate::{Brain, Reply};
use serde_json::{json, Map, Value};
use std::time::Duration;

pub const PAIR: f64 = 1.0;
pub const ASK_FOR_MS: f64 = 180000.0;
const ASKS_A_MINUTE: usize = 3;
const HELLO_MS: u64 = 2000;
pub const SCAN_NETS: usize = 2;
pub const SCAN_AT_ONCE: usize = 64;
pub const SCAN_HELLO_MS: u64 = 700;
const OLD_OR_SHUT: &str = "That Bob won't pair over the home network. If it's older than 1.5.213, update it first: home-network pairing is new in 1.5.213. If it's up to date, its door is shut: turn on \"Bob-Net access\" and \"Home network access\" there, then press Pair again.";

/// One pairing ask shown (or about to be shown) on this Bob.
#[derive(Clone)]
pub struct Ask {
    pub id: String,
    pub name: String,
    pub address: String,
    pub ip: String,
    pub code: String,
    pub at: f64,
    pub state: String,
    pub home: bool,
    pub commit: String,
    key: Option<([u8; 32], String)>,
    /// Sealed asks are shown only once the asker's key is in.
    pub shown: Option<bool>,
    seal: Option<[u8; 32]>,
    revealed: bool,
    handed: bool,
    finished: bool,
    pub by: String,
}

/// One pairing this Bob started.
#[derive(Clone)]
pub struct Job {
    pub state: String,
    pub code: String,
    pub since: f64,
    pub by: String,
    pub name: Option<String>,
    pub both: Option<bool>,
    pub why: Option<String>,
    seal: Option<[u8; 32]>,
}

#[derive(Default)]
pub struct PairMem {
    pub asks: Vec<Ask>,
    pub ask_times: Vec<f64>,
    pub outgoing: Vec<(String, Job)>,
}

fn mem(b: &Brain) -> std::sync::MutexGuard<'_, PairMem> {
    b.net.pairing.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sends an event to the window, while the chat desk (the agent group) runs.
pub fn broadcast(b: &Brain, ev: Value) {
    if let Some(d) = b.agent.get() {
        d.broadcast(ev);
    }
}

fn log(b: &Brain, text: &str) {
    crate::logbook::log(&b.cfg(), "bob-net", text);
}

/// bob-net-pair.js clean: no control characters or quotes, trimmed, cut to n.
pub fn clean(s: &str, n: usize) -> String {
    let c: String = s.chars().filter(|c| !(('\u{0}'..='\u{1f}').contains(c) || "<>\"'`".contains(*c))).collect();
    js::slice(js::trim(&c), n)
}

fn clean_v(v: Option<&Value>, n: usize) -> String {
    clean(&passcode_of(v), n)
}

fn plain_ip(a: &str) -> String {
    a.strip_prefix("::ffff:").unwrap_or(a).to_string()
}

// ---------------------------------------------------------------- sealed pairing

fn b64(b: &[u8]) -> String {
    crate::storybook::base64(b)
}

/// oneTimeKey: a fresh X25519 key; its public half as base64 of the 32 raw bytes.
fn one_time_key() -> ([u8; 32], String) {
    let p: [u8; 32] = random_bytes(32).try_into().unwrap_or([0u8; 32]);
    let pubk = b64(&x25519_public(&p));
    (p, pubk)
}

fn raw_pub(p: &str) -> Option<[u8; 32]> {
    let shape = p.len() == 44 && p.ends_with('=') && p[..43].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/');
    if !shape {
        return None;
    }
    crate::crypto::base64_decode(p).try_into().ok()
}

/// commitOf: what an asker commits to before he sees the other key.
pub fn commit_of(pubk: &str) -> String {
    crate::hash::sha256_hex(format!("bob-pair-commit:{pubk}").as_bytes())
}

/// sealKey: the key to seal with and the four-digit number to compare. a = the asker's key, b = the asked Bob's.
pub fn seal_key(private: &[u8; 32], their_pub: &str, a_pub: &str, b_pub: &str) -> Option<([u8; 32], String)> {
    let raw = raw_pub(their_pub)?;
    let shared = x25519(private, &raw)?;
    let salt = format!("{a_pub}|{b_pub}");
    let key: [u8; 32] = crate::crypto::hkdf_sha256(&shared, salt.as_bytes(), b"bob-pair-v2 seal", 32).try_into().ok()?;
    let h = crate::hash::sha256(format!("bob-pair-v2 number|{salt}").as_bytes());
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 9000 + 1000;
    Some((key, n.to_string()))
}

/// seal: JSON sealed as base64(iv | tag | AES-256-GCM).
pub fn seal(key: &[u8; 32], obj: &Value) -> String {
    let iv: [u8; 12] = random_bytes(12).try_into().unwrap_or([0u8; 12]);
    let (ct, tag) = gcm_seal(key, &iv, &[], crate::saving::compact(obj).as_bytes());
    let mut all = iv.to_vec();
    all.extend_from_slice(&tag);
    all.extend_from_slice(&ct);
    b64(&all)
}

/// unseal: the JSON inside, or None.
pub fn unseal(key: &[u8; 32], sealed: Option<&Value>) -> Option<Value> {
    let r = crate::crypto::base64_decode(&passcode_of(sealed));
    if r.len() < 29 {
        return None;
    }
    let iv: [u8; 12] = r[..12].try_into().ok()?;
    let p = gcm_open(key, &iv, &[], &r[28..], &r[12..28])?;
    serde_json::from_slice(&p).ok()
}

// ---------------------------------------------------------------- what this computer is

/// share-card.js readNicDescs: the Windows cards' descriptions by name, read once (nothing elsewhere).
fn descs(b: &Brain) -> Vec<(String, String)> {
    b.net
        .descs
        .get_or_init(|| {
            if b.machine.platform != "win32" {
                return vec![];
            }
            let ps = "@(Get-NetAdapter -IncludeHidden -ErrorAction SilentlyContinue | ForEach-Object { @{ n = [string]$_.Name; d = [string]$_.InterfaceDescription } }) | ConvertTo-Json -Compress";
            let args: Vec<String> = ["-NoProfile", "-NonInteractive", "-Command", ps].iter().map(|s| s.to_string()).collect();
            let out = b.outside.run("powershell.exe", &args, Duration::from_secs(15)).unwrap_or_default();
            let v: Value = serde_json::from_str(out.trim()).unwrap_or(json!([]));
            js::concat_list(Some(&v)).iter().filter(|a| truthy(get(a, "n"))).map(|a| (js::string(get(a, "n")), passcode_of(get(a, "d")))).collect()
        })
        .clone()
}

/// share-card.js doorIps for this computer.
pub fn door_ips_now(b: &Brain) -> Vec<Nic> {
    door_ips(&(b.machine.nics)(), &descs(b))
}

/// server.js remoteHome: the door is open and Home network access is on.
pub fn remote_home(cfg: &Value) -> bool {
    door_open(cfg) && home_on(cfg)
}

/// The home addresses pairing uses: this computer's door addresses while Home network access is on (server.js's
/// `home` for Pairing), else none.
pub fn pair_home(b: &Brain, cfg: &Value) -> Vec<Nic> {
    if remote_home(cfg) {
        door_ips_now(b)
    } else {
        vec![]
    }
}

fn port_of(cfg: &Value) -> String {
    match get(cfg, "port") {
        x if truthy(x) => js::string(x),
        _ => "7777".into(),
    }
}

/// server.js ownAddresses: this computer's Tailscale addresses with Bob's port.
pub fn own_addresses(b: &Brain, cfg: &Value) -> Vec<String> {
    crate::net_here::tailscale_ips(&b.machine).into_iter().map(|ip| format!("{ip}:{}", js::string(get(cfg, "port")))).collect()
}

/// phone-access.js tailscaleExe.
pub fn tailscale_exe(b: &Brain) -> String {
    match b.machine.platform.as_str() {
        "win32" => "C:\\Program Files\\Tailscale\\tailscale.exe".into(),
        "darwin" => ["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"].iter().find(|f| (b.machine.outside_exists)(std::path::Path::new(f))).map_or("tailscale".into(), |f| f.to_string()),
        _ => "tailscale".into(),
    }
}

/// bob-net-pair.js peersFromStatus: the devices Tailscale knows, online first, then by name.
pub fn peers_from_status(j: &Value) -> Vec<Value> {
    let mut out = vec![];
    if let Some(Value::Object(peers)) = get(j, "Peer") {
        for p in peers.values() {
            let Some(ip) = js::concat_list(get(p, "TailscaleIPs")).into_iter().map(|x| js::string(Some(&x))).find(|x| is_tailscale_ip(x)) else { continue };
            let host = passcode_of(get(p, "HostName"));
            let dns = passcode_of(get(p, "DNSName"));
            let raw = if !host.is_empty() { host } else if !dns.split('.').next().unwrap_or("").is_empty() { dns.split('.').next().unwrap_or("").to_string() } else { ip.clone() };
            out.push(json!({ "name": clean(&raw, 40), "ip": ip, "os": clean_v(get(p, "OS"), 20), "online": js::is_true(get(p, "Online")) }));
        }
    }
    let key = |v: &Value| crate::agent::run_tools::locale_key(v["name"].as_str().unwrap_or(""));
    out.sort_by(|a, c| {
        let on = |v: &Value| v["online"].as_bool().unwrap_or(false) as i32;
        (on(c) - on(a)).cmp(&0).then_with(|| match (key(a), key(c)) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => a["name"].as_str().cmp(&c["name"].as_str()),
        })
    });
    out
}

/// tailnetPeers: None when there is no Tailscale program here (or it isn't running).
pub fn tailnet_peers(b: &Brain) -> Option<Vec<Value>> {
    let args: Vec<String> = vec!["status".into(), "--json".into()];
    let out = b.outside.run(&tailscale_exe(b), &args, Duration::from_secs(4))?;
    serde_json::from_str::<Value>(&out).ok().map(|j| peers_from_status(&j))
}

// ---------------------------------------------------------------- the Bob being asked

/// GET /api/pair/hello (Pairing.hello).
pub fn hello_view(b: &Brain) -> Value {
    let cfg = net_cfg(b);
    json!({ "bob": true, "pair": 1, "seal": 1, "id": b.net.self_id, "name": crate::net_here::my_name(&b.machine), "device": "computer", "version": crate::catalog::version_label(), "door": door_open(&cfg), "ts": own_addresses(b, &cfg).into_iter().next().unwrap_or_default() })
}

/// GET /api/bob-net/tailnet (Pairing.tailnet): your devices on Tailscale that are online, for a phone signed in here.
pub fn tailnet(b: &Brain) -> Value {
    match tailnet_peers(b) {
        None => json!({ "tailscale": false, "peers": [] }),
        Some(p) => json!({ "tailscale": true, "peers": p.into_iter().filter(|x| x["online"] == json!(true)).take(40).map(|x| json!({ "name": x["name"], "ip": x["ip"], "os": x["os"] })).collect::<Vec<_>>() }),
    }
}

fn home_caller(b: &Brain, cfg: &Value, ip: &str) -> bool {
    home_on(cfg) && lenders::clean_home_address(ip, &pair_home(b, cfg)).is_some()
}

fn home_mine(b: &Brain, cfg: &Value, ip: &str) -> String {
    if !home_on(cfg) {
        return String::new();
    }
    pair_home(b, cfg).into_iter().find(|q| same_net(&q.address, ip, &q.netmask)).map(|m| format!("{}:{}", m.address, port_of(cfg))).unwrap_or_default()
}

fn tidy(b: &Brain) {
    let now = js::now_ms();
    let mut gone = vec![];
    {
        let mut m = mem(b);
        m.asks.retain(|a| {
            let keep = now - a.at <= ASK_FOR_MS;
            if !keep && a.state == "waiting" {
                gone.push(a.id.clone());
            }
            keep
        });
    }
    for id in gone {
        broadcast(b, json!({ "type": "pair-gone", "id": id }));
    }
}

fn known(cfg: &Value, address: &str) -> bool {
    js::at(cfg, &["share", "borrow", "bobs"]).and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| get(x, "address") == Some(&json!(address))))
}

fn card(cfg: &Value, a: &Ask) -> Value {
    json!({ "type": "pair-ask", "id": a.id, "name": a.name, "address": a.address, "number": a.code, "already": known(cfg, &a.address) })
}

/// Pairing.waiting: the cards still waiting, for a window that opens after the ask came in.
pub fn waiting(b: &Brain) -> Vec<Value> {
    tidy(b);
    let cfg = net_cfg(b);
    mem(b).asks.iter().filter(|a| a.state == "waiting" && a.shown != Some(false)).map(|a| card(&cfg, a)).collect()
}

/// POST /api/pair/ask (Pairing.ask): another Bob asks to pair. `ip` is the address he called from.
pub fn ask(b: &Brain, body: &Value, remote_ip: &str) -> (u16, Value) {
    tidy(b);
    let cfg = net_cfg(b);
    let ip = plain_ip(remote_ip);
    let home = !is_tailscale_ip(&ip) && home_caller(b, &cfg, &ip);
    let err = |c: u16, e: &str| (c, json!({ "error": e }));
    if !is_tailscale_ip(&ip) && !home {
        return err(403, "Tailscale or this home network only");
    }
    if js::number(get(body, "pair")) != PAIR {
        return err(400, "Different Bob-Net pairing. Update both Bobs.");
    }
    let c = passcode_of(get(body, "commit"));
    let commit = if c.len() == 64 && c.bytes().all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x)) { c } else { String::new() };
    if home && commit.is_empty() {
        return err(400, "Pairing over the home network needs Bob 1.5.213 or newer on both. Update the other Bob.");
    }
    let address = lenders::clean_bob_address(&cfg, &passcode_of(get(body, "address")), &pair_home(b, &cfg));
    let Some(address) = address.filter(|a| a.split(':').next() == Some(ip.as_str())) else { return err(400, "That address isn't the one you called from.") };
    let code = passcode_of(get(body, "code"));
    if !(code.len() == 4 && code.bytes().all(|x| x.is_ascii_digit())) {
        return err(400, "no number");
    }
    let now = js::now_ms();
    let mut gone = vec![];
    {
        let mut m = mem(b);
        m.ask_times.retain(|t| now - t <= 60000.0);
        if m.ask_times.len() >= ASKS_A_MINUTE {
            return err(429, "Too many pairing asks. Wait a minute.");
        }
        m.asks.retain(|a| {
            let drop = a.ip == ip && a.state == "waiting";
            if drop {
                gone.push(a.id.clone());
            }
            !drop
        });
        m.ask_times.push(now);
    }
    for id in gone {
        broadcast(b, json!({ "type": "pair-gone", "id": id }));
    }
    let name = clean_v(get(body, "name"), 40);
    let mut a = Ask { id: random_hex(16), name: if name.is_empty() { ip.clone() } else { name }, address: address.clone(), ip: ip.clone(), code, at: now, state: "waiting".into(), home, commit: commit.clone(), key: None, shown: None, seal: None, revealed: false, handed: false, finished: false, by: String::new() };
    if !commit.is_empty() {
        a.key = Some(one_time_key());
        a.shown = Some(false);
    }
    let answer = |a: &Ask| {
        let mut o = json!({ "id": a.id });
        if let Some((_, p)) = &a.key {
            o["pub"] = json!(p);
        }
        o
    };
    if let Some(token) = get(body, "token") {
        // Pass my Bob-Net along: an ask that carries a token one of your Bobs gave for this address is a yes at once.
        let by = crate::bob_net_talk::vouched(b, &address, token);
        if by.is_empty() {
            return err(403, "Nobody here is expecting that introduction.");
        }
        a.state = "yes".into();
        a.by = by.clone();
        let out = answer(&a);
        log(b, &format!("{by} introduced {} ({ip}): pairing without a card", a.name));
        mem(b).asks.push(a);
        return (200, out);
    }
    let out = answer(&a);
    if commit.is_empty() {
        broadcast(b, card(&cfg, &a));
    }
    log(b, &format!("{} ({ip}) asked to pair{}", a.name, if home { " over the home network" } else { "" }));
    mem(b).asks.push(a);
    (200, out)
}

/// Pairing.reveal: the asker's key, once, matching what he committed to; then the number is known and the card shows.
fn reveal(b: &Brain, cfg: &Value, a: &mut Ask, pubv: &Value) -> Option<Value> {
    if a.seal.is_some() || a.commit.is_empty() || a.revealed {
        return None;
    }
    a.revealed = true;
    let p = js::string(Some(pubv));
    let p = if pubv.is_null() { "null".to_string() } else { p };
    let k = if commit_of(&p) == a.commit { a.key.as_ref().and_then(|(private, mine)| seal_key(private, &p, &p, mine)) } else { None };
    let Some((key, number)) = k else {
        a.state = "no".into();
        log(b, &format!("pairing with {}: its key didn't match, so no", a.name));
        return None;
    };
    a.seal = Some(key);
    a.code = number;
    a.shown = Some(true);
    (a.state == "waiting").then(|| card(cfg, a))
}

/// POST /api/pair/status (Pairing.status).
pub fn status(b: &Brain, id: Option<&Value>, remote_ip: &str, pubv: Option<&Value>) -> Value {
    tidy(b);
    let cfg = net_cfg(b);
    let id = passcode_of(id);
    let ip = plain_ip(remote_ip);
    let mut m = mem(b);
    let Some(a) = m.asks.iter_mut().find(|a| a.id == id) else { return json!({ "state": "gone" }) };
    if a.ip != ip {
        return json!({ "state": "gone" });
    }
    if !a.commit.is_empty() && a.seal.is_none() {
        let mut show = None;
        if let Some(p) = pubv {
            show = reveal(b, &cfg, a, p);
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
        drop(m);
        if let Some(c) = show {
            broadcast(b, c);
        }
        return json!({ "state": st });
    }
    if a.state != "yes" {
        return json!({ "state": a.state });
    }
    if a.handed {
        return json!({ "state": "gone" });
    }
    a.handed = true;
    let (home, aip, seal_with) = (a.home, a.ip.clone(), a.seal);
    drop(m);
    let mine = if home { home_mine(b, &cfg, &aip) } else { own_addresses(b, &cfg).into_iter().next().unwrap_or_default() };
    let link = random_hex(32);
    let kept = save_link_key(b, &aip, &link);
    let mut secret = json!({ "passcode": passcode_of(js::at(&cfg, &["remote", "passcode"])) });
    if kept {
        secret["linkKey"] = json!(link);
    }
    let name = crate::net_here::my_name(&b.machine);
    match seal_with {
        Some(k) => json!({ "state": "yes", "name": name, "address": mine, "sealed": seal(&k, &secret) }),
        None => {
            let mut o = json!({ "state": "yes" });
            for (k, v) in secret.as_object().cloned().unwrap_or_default() {
                o[k] = v;
            }
            o["name"] = json!(name);
            o["address"] = json!(mine);
            o
        }
    }
}

/// POST /api/pair/finish (Pairing.finish): the asker's own passcode after our yes; he goes on My other Bobs here.
pub fn finish(b: &Brain, body: &Value, remote_ip: &str) -> Value {
    let id = passcode_of(get(body, "id"));
    let ip = plain_ip(remote_ip);
    let a = {
        let mut m = mem(b);
        let Some(a) = m.asks.iter_mut().find(|a| a.id == id) else { return json!({ "ok": false }) };
        if a.ip != ip || a.state != "yes" || a.finished {
            return json!({ "ok": false });
        }
        a.finished = true;
        a.clone()
    };
    let cfg = net_cfg(b);
    let pass = match a.seal {
        Some(k) => unseal(&k, get(body, "sealed")).map(|v| passcode_of(get(&v, "passcode"))).unwrap_or_default(),
        None => passcode_of(get(body, "passcode")),
    };
    let pass = js::trim(&pass).to_string();
    let both = js::len16(&pass) >= 6;
    if both {
        let patch = json!({ "addBob": { "name": a.name, "address": a.address, "passcode": pass } });
        match crate::bob_net_talk::clean_share_patch(&cfg, &patch, &pair_home(b, &cfg)) {
            Err(e) => {
                log(b, &format!("couldn't add {}: {e}", a.name));
                return json!({ "ok": false, "why": e });
            }
            Ok(share) => {
                if let Err(e) = lenders::save_share(b, &share) {
                    return json!({ "ok": false, "why": e });
                }
            }
        }
    }
    mem(b).asks.retain(|x| x.id != a.id);
    let mut ev = json!({ "type": "pair-done", "name": a.name, "both": both });
    if !a.by.is_empty() {
        ev["by"] = json!(a.by);
    }
    broadcast(b, ev);
    json!({ "ok": true, "added": both })
}

/// POST /api/bob-net/answer (Pairing.answer): Yes or No on a card, here.
pub fn answer(b: &Brain, id: Option<&Value>, yes: bool) -> Value {
    tidy(b);
    let cfg = net_cfg(b);
    let id = passcode_of(id);
    let name = {
        let mut m = mem(b);
        let Some(a) = m.asks.iter_mut().find(|a| a.id == id && a.state == "waiting" && a.shown != Some(false)) else {
            return json!({ "ok": false, "why": "That pairing card is too old now. Press Pair again on the other Bob." });
        };
        if yes && !door_open(&cfg) {
            return json!({ "ok": false, "why": "Turn on \"Bob-Net access\" here first." });
        }
        a.state = if yes { "yes" } else { "no" }.into();
        a.at = js::now_ms();
        a.name.clone()
    };
    broadcast(b, json!({ "type": "pair-gone", "id": id }));
    log(b, &format!("pairing with {name}: {} (your click)", if yes { "yes" } else { "no" }));
    json!({ "ok": true, "name": name })
}

// ---------------------------------------------------------------- SCUT link keys (scut-seal.js)

const KEYS_FILE: &str = "bob-net-link-keys.json";

fn key_ok(k: &str) -> bool {
    k.len() == 64 && k.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// scut-seal.js saveLinkKey: the pair's key for sealed SCUT packets, in bob-net-link-keys.json, locked like Bob's
/// other secrets (every value), one space; the key it replaces stays under its own id, 64 kept at most.
pub fn save_link_key(b: &Brain, address: &str, key: &str) -> bool {
    let cfg = b.cfg();
    let data = js::string_or_empty(get(&cfg, "dataDir"));
    if data.is_empty() {
        return false;
    }
    let addr = address.strip_prefix("::ffff:").unwrap_or(address);
    let addr = match addr.rfind(':') {
        Some(i) if i + 1 < addr.len() && addr[i + 1..].bytes().all(|c| c.is_ascii_digit()) => &addr[..i],
        _ => addr,
    };
    let name = js::slice(&addr.to_lowercase(), 120);
    if name.is_empty() || !key_ok(key) {
        return false;
    }
    let file = std::path::Path::new(&data).join(KEYS_FILE);
    let bx = b.locked_box();
    let mut all: Map<String, Value> = js::read_json(&file)
        .filter(|v| v.is_object() || v.is_array())
        .map(|v| crate::secret_box::open_copy(&v, &bx, true))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    all.retain(|k, v| !k.is_empty() && key_ok(&js::string(Some(v))));
    let was = all.shift_remove(&name).map(|v| js::string(Some(&v)));
    if let Some(w) = was.filter(|w| key_ok(w) && w != key) {
        let id = crate::hash::sha256_hex(&crate::crypto::hex_decode(&w))[..16].to_string();
        all.insert(format!("{name}#{id}"), json!(w));
    }
    all.insert(name, json!(key));
    while all.len() > 64 {
        if let Some(k) = all.keys().next().cloned() {
                all.shift_remove(&k);
            }
    }
    let all = Value::Object(all);
    let out = if get(&cfg, "lockSecrets") != Some(&Value::Bool(false)) {
        if bx.ready() {
            crate::secret_box::seal_copy(&all, &bx, true)
        } else if crate::secret_box::plain_count(&all, true) > 0 {
            return false;
        } else {
            all
        }
    } else {
        all
    };
    let part = std::path::PathBuf::from(format!("{}.part", js::ps(&file)));
    let ok = std::fs::create_dir_all(&data).is_ok() && std::fs::write(&part, crate::saving::spaced(&out, 1)).is_ok() && std::fs::rename(&part, &file).is_ok();
    #[cfg(unix)]
    if ok {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    }
    ok
}

// ---------------------------------------------------------------- the Bob asking

/// Pairing.knock: is there a Bob at ip:port, and what does he say of himself?
pub fn knock(b: &Brain, ip: &str, port: &str, ms: u64) -> Map<String, Value> {
    let cut = crate::outside::Cut::new();
    let mut o = Map::new();
    let r = b.wire.send(&format!("{ip}:{port}"), "GET", "/api/pair/hello", &[], &[], Duration::from_millis(ms), &cut);
    let Ok(mut r) = r else {
        o.insert("bob".into(), json!(false));
        o.insert("why".into(), json!("quiet"));
        return o;
    };
    let status = r.status;
    let j = if (200..300).contains(&status) { crate::wire::json(&mut r) } else { json!({}) };
    if get(&j, "bob") == Some(&json!(true)) {
        let n = |k: &str| {
            let v = js::number(get(&j, k));
            if v.is_nan() || v == 0.0 {
                json!(0)
            } else {
                js::num(v)
            }
        };
        let id = clean_v(get(&j, "id"), 24);
        o.insert("bob".into(), json!(true));
        o.insert("pair".into(), n("pair"));
        o.insert("seal".into(), n("seal"));
        o.insert("self".into(), json!(truthy(get(&j, "id")) && get(&j, "id") == Some(&json!(b.net.self_id))));
        o.insert("id".into(), json!(id));
        o.insert("version".into(), json!(clean_v(get(&j, "version"), 20)));
        o.insert("kind".into(), json!(clean_v(get(&j, "device"), 20)));
        o.insert("name".into(), json!(clean_v(get(&j, "name"), 40)));
        return o;
    }
    if status == 403 {
        let e = crate::wire::json(&mut r);
        o.insert("bob".into(), json!(false));
        o.insert("why".into(), json!("door"));
        o.insert("old".into(), json!(passcode_of(get(&e, "error")).starts_with("Pairing goes over")));
        return o;
    }
    o.insert("bob".into(), json!(false));
    o.insert("why".into(), json!("other"));
    o
}

fn scan_home(b: &Brain, cfg: &Value, port: &str) -> Vec<Map<String, Value>> {
    let home = pair_home(b, cfg);
    let nets: Vec<&Nic> = home.iter().filter(|m| !is_link_local(&m.address)).take(SCAN_NETS).collect();
    let mut own: Vec<String> = home.iter().map(|m| m.address.clone()).collect();
    own.extend((b.machine.nics)().into_iter().map(|n| n.address));
    let mut list: Vec<String> = vec![];
    for n in nets {
        for ip in scan_list(&n.address, &n.netmask) {
            if !list.contains(&ip) && !own.contains(&ip) {
                list.push(ip);
            }
        }
    }
    let mut ports = vec![port.to_string()];
    if port != "7777" {
        ports.push("7777".into());
    }
    let tries: Vec<(String, String)> = list.iter().flat_map(|ip| ports.iter().map(move |p| (ip.clone(), p.clone()))).collect();
    let mut out = vec![];
    for part in tries.chunks(SCAN_AT_ONCE) {
        let seen: Vec<Map<String, Value>> = std::thread::scope(|sc| {
            let hs: Vec<_> = part.iter().map(|(ip, p)| sc.spawn(move || knock(b, ip, p, SCAN_HELLO_MS))).collect();
            hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        for ((ip, p), h) in part.iter().zip(seen) {
            let bob = h.get("bob") == Some(&json!(true));
            let old = truthy(h.get("old"));
            if (bob && !truthy(h.get("self"))) || old {
                let mut row = Map::new();
                row.insert("address".into(), json!(format!("{ip}:{p}")));
                row.extend(h.clone());
                if old || (bob && !truthy(h.get("seal"))) {
                    row.insert("needsUpdate".into(), json!(true));
                }
                out.push(row);
            }
        }
    }
    out
}

fn host_word(x: &str) -> String {
    x.split('.').next().unwrap_or("").to_lowercase()
}

/// Pairing.group: one row per Bob, however many addresses he answered on; a Bob already paired by his Tailscale
/// address gets his home address saved too.
fn group(b: &Brain, cfg: &Value, rows: Vec<Map<String, Value>>) -> Vec<Value> {
    let s = |r: &Map<String, Value>, k: &str| passcode_of(r.get(k));
    let mut groups: Vec<(String, Vec<Map<String, Value>>)> = vec![];
    let mut later = vec![];
    for r in rows {
        let bob = r.get("bob") == Some(&json!(true));
        if !truthy(r.get("id")) && !bob && s(&r, "via") == "tailscale" {
            later.push(r);
            continue;
        }
        let key = if truthy(r.get("id")) {
            format!("id:{}", s(&r, "id"))
        } else if bob && truthy(r.get("name")) {
            format!("name:{}", host_word(&s(&r, "name")))
        } else {
            format!("at:{}", s(&r, "address"))
        };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, l)) => l.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    for r in later {
        let dev = host_word(&s(&r, "device"));
        match groups.iter_mut().find(|(_, l)| l.iter().any(|x| truthy(x.get("name")) && host_word(&s(x, "name")) == dev)) {
            Some((_, l)) => l.push(r),
            None => {
                let key = format!("at:{}", s(&r, "address"));
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, l)) => *l = vec![r],
                    None => groups.push((key, vec![r])),
                }
            }
        }
    }
    let home_first = home_on(cfg);
    let rank = |r: &Map<String, Value>| {
        let good = r.get("bob") == Some(&json!(true)) && !truthy(r.get("needsUpdate")) && js::number(r.get("pair")) >= 1.0;
        let home = s(r, "via") == "home";
        (if good { 0 } else { 2 }) + if home_first { if home { 0 } else { 1 } } else if home { 1 } else { 0 }
    };
    let mut share = js::at(cfg, &["share"]).cloned().unwrap_or(json!({}));
    let saved: Vec<Value> = js::at(cfg, &["share", "borrow", "bobs"]).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut changed = false;
    let mut out = vec![];
    let outgoing = mem(b).outgoing.clone();
    for (_, list) in groups {
        let mut all = list.clone();
        all.sort_by_key(|r| rank(r));
        let top = all[0].clone();
        let mut addrs: Vec<String> = vec![];
        for r in &all {
            let a = s(r, "address");
            if !addrs.contains(&a) {
                addrs.push(a);
            }
        }
        let home_at = all.iter().find(|r| s(r, "via") == "home" && r.get("bob") == Some(&json!(true)) && !truthy(r.get("needsUpdate"))).map(|r| s(r, "address")).unwrap_or_default();
        let ts_row = all.iter().find(|r| s(r, "via") == "tailscale");
        let top_bob = top.get("bob") == Some(&json!(true));
        let entry_i = saved.iter().position(|x| addrs.contains(&passcode_of(get(x, "address")))).or_else(|| {
            if top_bob && truthy(top.get("name")) {
                saved.iter().position(|x| get(x, "name") == top.get("name") && is_tailscale_ip(js::string(get(x, "address")).split(':').next().unwrap_or("")))
            } else {
                None
            }
        });
        if let Some(i) = entry_i {
            let entry = &saved[i];
            if !home_at.is_empty() && home_at != passcode_of(get(entry, "address")) && passcode_of(get(entry, "home")) != home_at {
                if let Some(e) = share.pointer_mut(&format!("/borrow/bobs/{i}")) {
                    e["home"] = json!(home_at);
                    changed = true;
                }
            }
        }
        let mut row = top.clone();
        let device = ts_row.map(|r| s(r, "device")).filter(|d| !d.is_empty()).or_else(|| Some(s(&top, "name")).filter(|d| !d.is_empty())).unwrap_or_else(|| s(&top, "device"));
        row.insert("device".into(), json!(device));
        let os = ts_row.map(|r| s(r, "os")).filter(|d| !d.is_empty()).or_else(|| Some(s(&top, "os")).filter(|d| !d.is_empty())).unwrap_or_default();
        row.insert("os".into(), json!(os));
        let top_addr = s(&top, "address");
        row.insert("also".into(), json!(addrs.iter().filter(|a| **a != top_addr).collect::<Vec<_>>()));
        row.insert("paired".into(), json!(entry_i.is_some()));
        row.insert("pairing".into(), outgoing.iter().find(|(a, _)| *a == top_addr).map(|(_, j)| job_view(j)).unwrap_or(Value::Null));
        out.push(Value::Object(row));
    }
    if changed && lenders::save_share(b, &share).is_ok() {
        crate::logbook::log(&b.cfg(), "settings", "Bob-Net: saved the home-network address of an already paired Bob, so he works without Tailscale");
    }
    out
}

/// Pairing.find: your devices on Tailscale (each knocked on), and with Home network access on, the Bobs answering on
/// this computer's own home networks.
pub fn find(b: &Brain) -> Value {
    let cfg = net_cfg(b);
    let peers = tailnet_peers(b);
    let port = port_of(&cfg);
    let mut rows: Vec<Map<String, Value>> = vec![];
    if let Some(peers) = &peers {
        let online: Vec<&Value> = peers.iter().filter(|p| p["online"] == json!(true)).take(20).collect();
        let seen: Vec<(Map<String, Value>, String)> = std::thread::scope(|sc| {
            let hs: Vec<_> = online
                .iter()
                .map(|p| {
                    let port = port.clone();
                    sc.spawn(move || {
                        let ip = p["ip"].as_str().unwrap_or("");
                        let mut h = knock(b, ip, &port, HELLO_MS);
                        let mut at = port.clone();
                        if h.get("bob") != Some(&json!(true)) && port != "7777" {
                            let h2 = knock(b, ip, "7777", HELLO_MS);
                            if h2.get("bob") == Some(&json!(true)) || (h2.get("why") == Some(&json!("door")) && h.get("why") != Some(&json!("door"))) {
                                h = h2;
                                at = "7777".into();
                            }
                        }
                        (h, at)
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        for (p, (h, at)) in online.iter().zip(seen) {
            if truthy(h.get("self")) {
                continue;
            }
            let mut row = h.clone();
            let name = if truthy(h.get("name")) { h["name"].clone() } else { p["name"].clone() };
            row.insert("name".into(), name);
            row.insert("device".into(), p["name"].clone());
            row.insert("os".into(), p["os"].clone());
            row.insert("address".into(), json!(format!("{}:{at}", p["ip"].as_str().unwrap_or(""))));
            row.insert("via".into(), json!("tailscale"));
            rows.push(row);
        }
    }
    let home = if home_on(&cfg) { Some(scan_home(b, &cfg, &port)) } else { None };
    for h in home.clone().unwrap_or_default() {
        let mut row = h.clone();
        let dev = if truthy(h.get("name")) { h["name"].clone() } else { json!(passcode_of(h.get("address")).split(':').next().unwrap_or("")) };
        row.insert("device".into(), dev);
        row.insert("os".into(), json!(""));
        row.insert("via".into(), json!("home"));
        rows.push(row);
    }
    if peers.is_none() && home.is_none() {
        return json!({ "tailscale": false, "home": false, "bobs": [] });
    }
    let bobs = group(b, &cfg, rows);
    let tailscale = peers.is_some();
    let offline: Vec<Value> = peers.unwrap_or_default().into_iter().filter(|p| p["online"] != json!(true)).map(|p| p["name"].clone()).collect();
    json!({ "tailscale": tailscale, "home": home.is_some(), "bobs": bobs, "offline": offline })
}

fn job_view(j: &Job) -> Value {
    let mut o = json!({ "state": j.state, "code": j.code });
    if let Some(n) = &j.name {
        o["name"] = json!(n);
    }
    if let Some(x) = j.both {
        o["both"] = json!(x);
    }
    if let Some(w) = &j.why {
        o["why"] = json!(w);
    }
    if !j.by.is_empty() {
        o["by"] = json!(j.by);
    }
    o
}

/// Pairing.outgoingView: the pairings this Bob started, by address (never their seal keys).
pub fn outgoing_view(b: &Brain) -> Value {
    Value::Object(mem(b).outgoing.iter().map(|(a, j)| (a.clone(), job_view(j))).collect())
}

fn view(address: &str, j: &Job) -> Value {
    let mut o = json!({ "address": address, "state": j.state, "code": j.code, "since": js::num(j.since) });
    if !j.by.is_empty() {
        o["by"] = json!(j.by);
    }
    o
}

fn post_json(b: &Brain, address: &str, path: &str, body: &Value) -> Result<crate::outside::Opened, String> {
    let cut = crate::outside::Cut::new();
    let h = vec![("content-type".to_string(), "application/json".to_string()), ("x-bob".to_string(), "1".to_string())];
    b.wire.send(address, "POST", path, &h, crate::saving::compact(body).as_bytes(), Duration::from_millis(4000), &cut)
}

/// Pairing.pairWith: ask one Bob. Answers at once with the number to match; the answer is collected in the background.
pub fn pair_with(b: &Brain, address_in: &str, token: Option<&str>, by: &str) -> Value {
    let cfg = net_cfg(b);
    let ts = clean_address(address_in);
    let address = ts.clone().or_else(|| if home_on(&cfg) { lenders::clean_home_address(address_in, &pair_home(b, &cfg)) } else { None });
    let Some(address) = address else { return json!({ "error": crate::bob_net_writes::bad_address(&cfg).replace(":7777", "") }) };
    let home = ts.is_none();
    if let Some((_, cur)) = mem(b).outgoing.iter().find(|(a, _)| *a == address) {
        if cur.state == "waiting" {
            return view(&address, cur);
        }
    }
    let mine = if home { home_mine(b, &cfg, address.split(':').next().unwrap_or("")) } else { own_addresses(b, &cfg).into_iter().next().unwrap_or_default() };
    if mine.is_empty() {
        return json!({ "error": "This replicant matrix isn't on Tailscale right now. Open Tailscale and sign in, then try again." });
    }
    let mut code = format!("{}", 1000 + u16::from_be_bytes(random_bytes(2).try_into().unwrap_or([0, 0])) as u32 % 9000);
    let (private, mine_pub) = one_time_key();
    let mut ask = json!({ "pair": 1, "name": crate::net_here::my_name(&b.machine), "address": mine, "code": code, "commit": commit_of(&mine_pub) });
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        ask["token"] = json!(t);
    }
    let (status, j) = match post_json(b, &address, "/api/pair/ask", &ask) {
        Ok(mut r) => (r.status, crate::wire::json(&mut r)),
        Err(_) => return json!({ "error": "No Bob answered there. Is Bob open on it, with \"Bob-Net access\" on?" }),
    };
    if status == 403 {
        return json!({ "error": if home { OLD_OR_SHUT } else { "That Bob's door is shut. Turn on \"Bob-Net access\" there, then press Pair again." } });
    }
    if status == 404 {
        return json!({ "error": "That Bob is too old to pair. Update him, or add him by hand under More." });
    }
    if !(200..300).contains(&status) || !truthy(get(&j, "id")) {
        let e = get(&j, "error").filter(|e| truthy(Some(e))).cloned().unwrap_or_else(|| json!(format!("That Bob said no ({status}).")));
        return json!({ "error": e });
    }
    let id = js::string(get(&j, "id"));
    let mut seal_with = None;
    if truthy(get(&j, "pub")) {
        let their = js::string(get(&j, "pub"));
        let Some((key, number)) = seal_key(&private, &their, &mine_pub, &their) else { return json!({ "error": "That Bob sent a broken pairing key. Press Pair again." }) };
        seal_with = Some(key);
        code = number;
        let _ = post_json(b, &address, "/api/pair/status", &json!({ "id": get(&j, "id"), "pub": mine_pub })).map(|mut r| crate::wire::text(&mut r));
    } else if home {
        return json!({ "error": "That Bob is too old to pair over the home network. Update him to 1.5.213 or newer." });
    }
    let job = Job { state: "waiting".into(), code, since: js::now_ms(), by: by.to_string(), name: None, both: None, why: None, seal: seal_with };
    {
        let mut m = mem(b);
        m.outgoing.retain(|(a, _)| *a != address);
        m.outgoing.push((address.clone(), job.clone()));
    }
    let twin = b.twin();
    let (a2, id2) = (address.clone(), id);
    let _ = std::thread::Builder::new().name("bob-net-pair".into()).spawn(move || collect(&twin, &a2, &id2));
    view(&address, &job)
}

fn set_job(b: &Brain, address: &str, f: impl FnOnce(&mut Job)) {
    if let Some((_, j)) = mem(b).outgoing.iter_mut().find(|(a, _)| a == address) {
        f(j);
    }
}

/// Pairing.collect: asks for the answer every POLL_MS until yes, no or three minutes.
fn collect(b: &Brain, address: &str, id: &str) {
    let Some(job) = mem(b).outgoing.iter().find(|(a, _)| a == address).map(|(_, j)| j.clone()) else { return };
    let post = |path: &str, body: &Value| -> Value {
        match post_json(b, address, path, body) {
            Ok(mut r) => crate::wire::text(&mut r).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({ "state": "quiet" })),
            Err(_) => json!({ "state": "quiet" }),
        }
    };
    let mut quiet = 0;
    while js::now_ms() - job.since < ASK_FOR_MS + 10000.0 {
        std::thread::sleep(Duration::from_millis(b.net.poll_ms.load(std::sync::atomic::Ordering::Relaxed)));
        let s = post("/api/pair/status", &json!({ "id": id }));
        let st = passcode_of(get(&s, "state"));
        if st == "quiet" {
            quiet += 1;
            if quiet >= 10 {
                break;
            }
            continue;
        }
        quiet = 0;
        if st == "waiting" {
            continue;
        }
        if st == "no" {
            set_job(b, address, |j| j.state = "no".into());
            return;
        }
        if st != "yes" {
            break;
        }
        let bx = match job.seal {
            Some(k) => unseal(&k, get(&s, "sealed")),
            None => Some(s.clone()),
        };
        let Some(bx) = bx else {
            set_job(b, address, |j| {
                j.state = "failed".into();
                j.why = Some("The passcode didn't arrive safely. Press Pair again.".into());
            });
            return;
        };
        let them = passcode_of(get(&bx, "passcode"));
        let n = clean_v(get(&s, "name"), 40);
        let name = if n.is_empty() { address.split(':').next().unwrap_or("").to_string() } else { n };
        let cfg = net_cfg(b);
        let patch = json!({ "addBob": { "name": name, "address": address, "passcode": them } });
        let saved = crate::bob_net_talk::clean_share_patch(&cfg, &patch, &pair_home(b, &cfg)).and_then(|share| lenders::save_share(b, &share));
        if let Err(e) = saved {
            set_job(b, address, |j| {
                j.state = "failed".into();
                j.why = Some(e);
            });
            post("/api/pair/finish", &json!({ "id": id }));
            return;
        }
        let lk = passcode_of(get(&bx, "linkKey"));
        if key_ok(&lk) {
            save_link_key(b, address, &lk);
        }
        let cfg = net_cfg(b);
        let ours = if door_open(&cfg) { passcode_of(js::at(&cfg, &["remote", "passcode"])) } else { String::new() };
        let fin = match job.seal {
            Some(k) => json!({ "id": id, "sealed": seal(&k, &json!({ "passcode": ours })) }),
            None => json!({ "id": id, "passcode": ours }),
        };
        post("/api/pair/finish", &fin);
        let both = !ours.is_empty();
        set_job(b, address, |j| {
            j.state = "paired".into();
            j.name = Some(name.clone());
            j.both = Some(both);
        });
        let by = if job.by.is_empty() { String::new() } else { format!(", introduced by {}", job.by) };
        log(b, &format!("paired with {name}{}{by}", if both { " (both ways)" } else { " (one way: this door is off)" }));
        let mut ev = json!({ "type": "pair-done", "name": name, "both": both, "asker": true });
        if !job.by.is_empty() {
            ev["by"] = json!(job.by);
        }
        broadcast(b, ev);
        return;
    }
    set_job(b, address, |j| j.state = "timeout".into());
}

/// The pairing door (/api/pair/*): only for a caller through the door; anything else is Node's 404.
pub fn door(b: &Brain, c: &crate::Call) -> Reply {
    if !c.remote {
        return Reply::err(404, "not found");
    }
    let cfg = net_cfg(b);
    if !crate::bob_net_talk::from_allowed(b, &cfg, &c.peer) {
        return Reply::err(403, "Pairing goes over Tailscale or this home network only.");
    }
    if c.method == "GET" && c.path == "/api/pair/hello" {
        return Reply::ok(hello_view(b));
    }
    if c.method == "POST" && c.x_bob && !c.foreign {
        let bd = c.body.clone().unwrap_or(json!({}));
        let bd = if bd.is_null() { json!({}) } else { bd };
        match c.path.as_str() {
            "/api/pair/ask" => {
                let (code, v) = ask(b, &bd, &c.peer);
                return Reply::json(code, v);
            }
            "/api/pair/status" => return Reply::ok(status(b, get(&bd, "id"), &c.peer, get(&bd, "pub"))),
            "/api/pair/finish" => return Reply::ok(finish(b, &bd, &c.peer)),
            _ => {}
        }
    }
    Reply::err(404, "not found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_work_out_the_same_seal_and_number() {
        let (pa, a) = one_time_key();
        let (pb, bk) = one_time_key();
        let ka = seal_key(&pa, &bk, &a, &bk).unwrap();
        let kb = seal_key(&pb, &a, &a, &bk).unwrap();
        assert_eq!(ka.0, kb.0);
        assert_eq!(ka.1, kb.1);
        assert!((1000..10000).contains(&ka.1.parse::<u32>().unwrap()));
        let sealed = seal(&ka.0, &json!({ "passcode": "made-up-123" }));
        assert_eq!(unseal(&kb.0, Some(&json!(sealed))), Some(json!({ "passcode": "made-up-123" })));
        assert_eq!(unseal(&kb.0, Some(&json!("AAAA"))), None);
        assert!(seal_key(&pa, "not a key", &a, &bk).is_none());
        assert_eq!(commit_of("x").len(), 64);
    }

    #[test]
    fn tailscale_devices_are_read_from_its_status() {
        let j = json!({ "Peer": {
            "a": { "HostName": "zeta", "TailscaleIPs": ["fd7a::1", "100.64.0.9"], "OS": "linux", "Online": true },
            "b": { "DNSName": "alpha.tail.ts.net.", "TailscaleIPs": ["100.64.0.8"], "OS": "windows", "Online": false },
            "c": { "HostName": "beta", "TailscaleIPs": ["fd7a::2"] },
            "d": { "HostName": "Beta", "TailscaleIPs": ["100.64.0.7"], "Online": true } } });
        let p = peers_from_status(&j);
        let names: Vec<&str> = p.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Beta", "zeta", "alpha"]);
        assert_eq!(p[0], json!({ "name": "Beta", "ip": "100.64.0.7", "os": "", "online": true }));
    }
}
