// Talking to your other Bobs (share-brains.js Lenders): hellos, the home and Tailscale roads to each Bob, and signing in
// through his door with the passcode he gave. What Node keeps in memory about them while it runs (their last hellos,
// the cookies his door gave, which of his home addresses answer quickest) is kept here in `Net`, one per brain, for as
// long as the brain runs. Every call goes through the brain's `Wire` (wire.rs), so tests talk to a fake Bob on
// 127.0.0.1 only.
//
// Not ported: borrowing a reply (Lenders.chat and pick), whole jobs and checks sent to another Bob (pickForJob,
// pickForReview): those are the agent's, and stay Node's until the agent borrows.

use crate::bob_net::{clean_address, home_on, is_home_ip, is_tailscale_ip};
use crate::js::{self, get, truthy};
use crate::net_here::{home_ips, same_net, Nic};
use crate::outside::{Cut, Opened};
use crate::Brain;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// share-brains.js HELLO_MS: "are you there?" gets this long.
pub const HELLO_MS: u64 = 2500;
const GOOD_FOR: f64 = 30000.0;
const DOWN_FOR: f64 = 60000.0;
pub const SKIP_AFTER: f64 = 2.0;
pub const SKIP_MS: f64 = 3600000.0;
/// share-brains.js MAX_BOBS.
pub const MAX_BOBS: usize = 16;

/// One shared home network between this Bob and another: his door there, and this computer's own address on it.
#[derive(Debug, Clone, PartialEq)]
pub struct NearPath {
    pub at: String,
    pub host: String,
    pub port: u16,
    pub mine: String,
}

/// What Node's Lenders, Pairing, Introductions and NetCards hold in memory while Bob runs.
pub struct Net {
    pub lenders: Mutex<LenderMem>,
    pub pairing: Mutex<crate::pairing::PairMem>,
    pub intros: Mutex<crate::bob_net_talk::IntroMem>,
    pub cards: Mutex<crate::bob_net_talk::CardMem>,
    pub links: Mutex<crate::bob_net_reads::LinksMem>,
    /// The Windows cards' descriptions by name (share-card.js readNicDescs), read once.
    pub descs: std::sync::OnceLock<Vec<(String, String)>>,
    /// How often an asking Bob collects the answer to a pairing (bob-net-pair.js POLL_MS); tests make it short.
    pub poll_ms: std::sync::atomic::AtomicU64,
    /// This running Bob, so Find never lists him to himself (bob-net-pair.js selfId).
    pub self_id: String,
    /// Whether the front door listens beyond this computer right now (server.js remoteLive's startedWide and
    /// netServers): bob-core says so when it opens a listener on the network. Off until it does.
    pub live: std::sync::atomic::AtomicBool,
}

impl Default for Net {
    fn default() -> Self {
        Net {
            lenders: Default::default(),
            pairing: Default::default(),
            intros: Default::default(),
            cards: Default::default(),
            links: Default::default(),
            descs: Default::default(),
            poll_ms: std::sync::atomic::AtomicU64::new(2000),
            self_id: crate::crypto::random_hex(8),
            live: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

#[derive(Default)]
pub struct LenderMem {
    /// address -> his door on our home network (from his hello), and until when it is skipped after failing.
    pub near: HashMap<String, String>,
    pub near_down: HashMap<String, f64>,
    pub near_timed: HashMap<String, (String, f64, Vec<String>)>,
    /// address -> every shared path, quickest first, for Check links.
    pub near_all: HashMap<String, Vec<NearPath>>,
    pub near_mine: HashMap<String, Vec<String>>,
    /// address -> the bob_auth cookie his door gave (memory only).
    pub cookies: HashMap<String, String>,
    /// address -> his last hello and what we timed (Node's state map).
    pub state: BTreeMap<String, Map<String, Value>>,
    /// When "look for him at home" last ran (lookHome, at most every ten minutes).
    pub looked_at: f64,
}

fn mem(b: &Brain) -> std::sync::MutexGuard<'_, LenderMem> {
    b.net.lenders.lock().unwrap_or_else(|e| e.into_inner())
}

/// His remembered hello, if any.
pub fn state_of(b: &Brain, address: &str) -> Option<Map<String, Value>> {
    mem(b).state.get(address).cloned()
}

/// Bob-Net's settings with their secrets: Bob's settings (cfg) with config.json's share and remote laid over them,
/// opened with the locked box (Lightsmith's settings leave secrets out; Node's cfg has them in memory).
pub fn net_cfg(b: &Brain) -> Value {
    let mut cfg = b.cfg();
    let file = std::path::PathBuf::from(js::string_or_empty(get(&cfg, "configFile")));
    if let Some(raw) = js::read_json(&file) {
        let raw = crate::secret_box::open_copy(&raw, &b.locked_box(), false);
        for k in ["share", "remote"] {
            if let (Some(v), Some(o)) = (get(&raw, k), cfg.as_object_mut()) {
                {
                    let mut v = v.clone();
                    // config.js shareDefaults may have dropped keys from cfg.share: keep cfg's view, with the Bobs'
                    // passcodes and the door's passcode from the file.
                    if let (Some(Value::Object(mine)), Value::Object(theirs)) = (o.get(k), &mut v) {
                        if k == "share" {
                            let bobs = theirs.get("borrow").and_then(|x| x.get("bobs")).cloned();
                            let mut m = mine.clone();
                            if let (Some(bobs), Some(Value::Object(bw))) = (bobs, m.get_mut("borrow")) {
                                bw.insert("bobs".into(), bobs);
                            }
                            v = Value::Object(m);
                        }
                    }
                    o.insert(k.into(), v);
                }
            }
        }
    }
    cfg
}

/// share-brains.js doorOpen: the door is on with a passcode of six or more characters.
pub fn door_open(cfg: &Value) -> bool {
    js::truthy(js::at(cfg, &["remote", "enabled"])) && js::len16(&passcode_of(js::at(cfg, &["remote", "passcode"]))) >= 6
}

/// `String(x || '')`.
pub fn passcode_of(v: Option<&Value>) -> String {
    if truthy(v) {
        js::string(v)
    } else {
        String::new()
    }
}

/// This computer's home-network addresses now (share-card.js homeIps).
pub fn home_now(b: &Brain) -> Vec<Nic> {
    home_ips(&(b.machine.nics)())
}

/// share-brains.js cleanHomeAddress: a plain home address on one of `mine`'s networks (never this computer itself).
pub fn clean_home_address(a: &str, mine: &[Nic]) -> Option<String> {
    let low = js::trim(a).to_lowercase();
    let s = low.strip_prefix("http://").or_else(|| low.strip_prefix("https://")).unwrap_or(&low).trim_end_matches('/');
    let has_port = s.rfind(':').is_some_and(|i| (1..=5).contains(&s[i + 1..].len()) && s[i + 1..].bytes().all(|c| c.is_ascii_digit()));
    let s = if has_port { s.to_string() } else { format!("{s}:7777") };
    let (ip, port) = s.split_once(':')?;
    if port.contains(':') || !(1..=5).contains(&port.len()) || !port.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() != 4 || parts.iter().any(|p| !(1..=3).contains(&p.len()) || !p.bytes().all(|c| c.is_ascii_digit())) || !is_home_ip(ip) {
        return None;
    }
    let ip = parts.iter().map(|p| js::num_text(js::str_number(p))).collect::<Vec<_>>().join(".");
    let port = js::str_number(port);
    if !(1.0..=65535.0).contains(&port) {
        return None;
    }
    if mine.iter().any(|q| q.address == ip) {
        return None;
    }
    mine.iter().any(|q| same_net(&q.address, &ip, &q.netmask)).then(|| format!("{ip}:{}", js::num_text(port)))
}

/// share-brains.js cleanBobAddress: Tailscale always; a home address too while Home network access is on.
pub fn clean_bob_address(cfg: &Value, a: &str, home: &[Nic]) -> Option<String> {
    clean_address(a).or_else(|| if home_on(cfg) { clean_home_address(a, home) } else { None })
}

/// `String(a || '')` for an address field.
pub fn addr_text(v: Option<&Value>) -> String {
    passcode_of(v)
}

/// Lenders.bobs: the Bobs under Borrow a brain whose addresses Bob can use, as they're saved (passcodes and all when
/// `cfg` is `net_cfg`). Err when Node fails on the list: one that isn't a list, or an empty entry in it.
pub fn bobs(cfg: &Value, home: &[Nic]) -> Result<Vec<Value>, &'static str> {
    let raw = js::at(cfg, &["share", "borrow", "bobs"]);
    let list = match raw {
        Some(v) if truthy(Some(v)) => match v.as_array() {
            Some(a) => a,
            None => return Err("not ported: a Bob-Net list that isn't a list (Node fails on it)"),
        },
        _ => return Ok(vec![]),
    };
    let mut out = vec![];
    for x in list {
        if x.is_null() {
            return Err("not ported: an empty entry in the Bob-Net list (Node fails on it)");
        }
        if clean_bob_address(cfg, &addr_text(get(x, "address")), home).is_some() {
            out.push(x.clone());
        }
    }
    Ok(out)
}

fn s_of(bob: &Value, k: &str) -> String {
    addr_text(get(bob, k))
}

/// Lenders.nearOf: his door on our home network when he said he has one and it hasn't failed lately; else his saved
/// home address (when it is one of ours); else ''.
pub fn near_of(b: &Brain, bob: &Value) -> String {
    let address = s_of(bob, "address");
    let home = s_of(bob, "home");
    let m = mem(b);
    let a = match m.near.get(&address) {
        Some(n) if !n.is_empty() => n.clone(),
        _ => {
            if !home.is_empty() && home != address && clean_home_address(&home, &home_now(b)).as_deref() == Some(home.as_str()) {
                home
            } else {
                String::new()
            }
        }
    };
    if !a.is_empty() && !(m.near_down.get(&address).is_some_and(|t| *t > js::now_ms())) {
        a
    } else {
        String::new()
    }
}

/// Lenders.homeDoor: his door on our home network, or his own address when that is a home one; '' when he's only
/// on Tailscale.
pub fn home_door(b: &Brain, bob: &Value) -> String {
    let n = near_of(b, bob);
    if !n.is_empty() {
        return n;
    }
    let a = s_of(bob, "address");
    if is_home_ip(a.split(':').next().unwrap_or("")) {
        a
    } else {
        String::new()
    }
}

/// Lenders.learnNear: from his hello, his doors on our own home networks only, the quickest first when there are
/// several (each timed a few times, kept five minutes).
pub fn learn_near(b: &Brain, bob: &Value, list: Option<&Value>) {
    let address = s_of(bob, "address");
    let mine = home_now(b);
    let mut found: Vec<NearPath> = vec![];
    for x in list.and_then(Value::as_array).cloned().unwrap_or_default() {
        let x = js::string(Some(&x));
        let Some((host, port)) = x.split_once(':') else { continue };
        let digits_dots = !host.is_empty() && host.bytes().all(|c| c.is_ascii_digit() || c == b'.');
        if !digits_dots || !(1..=5).contains(&port.len()) || !port.bytes().all(|c| c.is_ascii_digit()) || !is_home_ip(host) {
            continue;
        }
        if let Some(h) = mine.iter().find(|q| same_net(&q.address, host, &q.netmask)) {
            found.push(NearPath { at: x.clone(), host: host.into(), port: port.parse().unwrap_or(0), mine: h.address.clone() });
        }
    }
    if found.is_empty() {
        let mut m = mem(b);
        m.near.remove(&address);
        m.near_mine.remove(&address);
        m.near_all.remove(&address);
        return;
    }
    if found.len() > 1 {
        let key = found.iter().map(|f| f.at.clone()).collect::<Vec<_>>().join(" ");
        let was = mem(b).near_timed.get(&address).cloned();
        let order = match was {
            Some((k, at, order)) if k == key && js::now_ms() - at < 300000.0 => order,
            _ => {
                let ms: Vec<f64> = found
                    .iter()
                    .map(|f| {
                        let mut best = f64::INFINITY;
                        for _ in 0..3 {
                            match b.wire.trip(&f.host, f.port, Duration::from_millis(400)) {
                                Some(t) => best = best.min(t),
                                None => break,
                            }
                        }
                        best
                    })
                    .collect();
                let mut idx: Vec<usize> = (0..found.len()).collect();
                idx.sort_by(|a, c| ms[*a].partial_cmp(&ms[*c]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(c)));
                let order: Vec<String> = idx.iter().map(|i| found[*i].at.clone()).collect();
                mem(b).near_timed.insert(address.clone(), (key, js::now_ms(), order.clone()));
                order
            }
        };
        found = order.iter().filter_map(|at| found.iter().find(|f| &f.at == at).cloned()).collect();
    }
    let mut m = mem(b);
    m.near.insert(address.clone(), found[0].at.clone());
    let mut mine_list: Vec<String> = vec![];
    for f in &found {
        if !mine_list.contains(&f.mine) {
            mine_list.push(f.mine.clone());
        }
    }
    m.near_all.insert(address.clone(), found);
    m.near_mine.insert(address, mine_list);
}

/// An answer from another Bob.
pub struct Answer {
    pub opened: Opened,
}

impl Answer {
    pub fn status(&self) -> u16 {
        self.opened.status
    }
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.opened.status)
    }
    /// `await r.json().catch(() => ({}))`.
    pub fn json(mut self) -> Value {
        crate::wire::json(&mut self.opened)
    }
}

/// application/x-www-form-urlencoded, as URLSearchParams writes it.
pub fn form_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Lenders.login: the door's passcode form, and the cookie it gives back.
fn login(b: &Brain, bob: &Value, at: &str, cut: &Arc<Cut>) -> Result<(), String> {
    let body = format!("code={}", form_encode(&passcode_of(get(bob, "passcode"))));
    let h = vec![("content-type".to_string(), "application/x-www-form-urlencoded".to_string())];
    let mut r = b.wire.send(at, "POST", "/login", &h, body.as_bytes(), Duration::from_millis(HELLO_MS), cut)?;
    let set = r.header("set-cookie").unwrap_or("").to_string();
    let _ = crate::wire::text(&mut r);
    let cookie = set.find("bob_auth=").map(|i| {
        let rest = &set[i + 9..];
        let n = rest.bytes().take_while(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()).count();
        (n > 0).then(|| format!("bob_auth={}", &rest[..n]))
    });
    match cookie.flatten() {
        Some(c) if r.status == 303 => {
            mem(b).cookies.insert(s_of(bob, "address"), c);
            Ok(())
        }
        _ => Err(if r.status == 429 { "too many tries" } else { "passcode not accepted" }.into()),
    }
}

/// Lenders.callAt: one call to his door at `at`, signed in with his cookie (and signing in again on a 401).
#[allow(clippy::too_many_arguments)]
pub fn call_at(b: &Brain, bob: &Value, at: &str, path: &str, method: &str, body: Option<&Value>, timeout: u64, cut: &Arc<Cut>) -> Result<Answer, String> {
    let address = s_of(bob, "address");
    let go = || {
        let mut h: Vec<(String, String)> = vec![];
        if body.is_some() {
            h.push(("content-type".into(), "application/json".into()));
            h.push(("x-bob".into(), "1".into()));
        }
        if let Some(c) = mem(b).cookies.get(&address) {
            h.push(("cookie".into(), c.clone()));
        }
        let bytes = body.map(|v| crate::saving::compact(v).into_bytes()).unwrap_or_default();
        b.wire.send(at, method, path, &h, &bytes, Duration::from_millis(timeout), cut)
    };
    let mut r = go()?;
    if r.status == 401 {
        let _ = crate::wire::text(&mut r);
        login(b, bob, at, cut)?;
        r = go()?;
    }
    Ok(Answer { opened: r })
}

fn timed_out(e: &str) -> bool {
    let l = e.to_lowercase();
    l.contains("timeout") || l.contains("abort") || l.contains("stopped")
}

/// Lenders.call: over his home-network door first when he has one (then not again for ten minutes if it fails), over
/// his saved address, then over his Tailscale address when he gave one. A call that isn't a GET and timed out is never
/// sent twice (it may have got there).
pub fn call(b: &Brain, bob: &Value, path: &str, method: &str, body: Option<&Value>, timeout: u64) -> Result<Answer, String> {
    let cut = Cut::new();
    let address = s_of(bob, "address");
    let near = near_of(b, bob);
    if !near.is_empty() {
        match call_at(b, bob, &near, path, method, body, timeout.min(4000), &cut) {
            Ok(r) => return Ok(r),
            Err(e) => {
                mem(b).near_down.insert(address.clone(), js::now_ms() + 600000.0);
                if method != "GET" && timed_out(&e) {
                    return Err(e);
                }
            }
        }
    }
    if truthy(get(bob, "homeOnly")) {
        if home_door(b, bob) == address && address != near {
            return call_at(b, bob, &address, path, method, body, timeout, &cut);
        }
        return Err("not reachable on the home network".into());
    }
    let ts = s_of(bob, "ts");
    let ts = if !ts.is_empty() && ts != address && clean_address(&ts).as_deref() == Some(ts.as_str()) { ts } else { String::new() };
    if ts.is_empty() {
        return call_at(b, bob, &address, path, method, body, timeout, &cut);
    }
    match call_at(b, bob, &address, path, method, body, timeout.min(4000), &cut) {
        Ok(r) => Ok(r),
        Err(e) if method != "GET" && timed_out(&e) => Err(e),
        Err(_) => call_at(b, bob, &ts, path, method, body, timeout, &cut),
    }
}

/// share-brains.js remember: keep his other road (home address, or Tailscale address) on his entry, saved.
fn remember(b: &Brain, bob: &Value, j: &Value) {
    let address = s_of(bob, "address");
    let home = mem(b).near.get(&address).cloned().unwrap_or_default();
    let ts = get(j, "ts").and_then(Value::as_array).and_then(|l| l.iter().find_map(|x| clean_address(&js::string(Some(x))))).unwrap_or_default();
    let cfg = net_cfg(b);
    let mut share = js::at(&cfg, &["share"]).cloned().unwrap_or(json!({}));
    let Some(entry) = share.pointer_mut("/borrow/bobs").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|x| s_of(x, "address") == address)) else { return };
    let mut changed = false;
    if !home.is_empty() && home != address && s_of(entry, "home") != home {
        entry["home"] = json!(home);
        changed = true;
    }
    if !ts.is_empty() && ts != address && s_of(entry, "ts") != ts {
        entry["ts"] = json!(ts);
        changed = true;
    }
    if changed && truthy(get(&cfg, "configFile")) {
        let _ = save_share(b, &share);
    }
}

/// share-brains.js saveShare: config.json read with its secrets opened, its share replaced, and written back with
/// its secrets locked (config.js writeConfigFile, secret-box.js writeSecretJson, two spaces).
pub fn save_share(b: &Brain, share: &Value) -> Result<(), String> {
    let cfg = b.cfg();
    let file = std::path::PathBuf::from(js::string_or_empty(get(&cfg, "configFile")));
    let bx = b.locked_box();
    let raw = std::fs::read(&file).map_err(|e| format!("ENOENT: no such file or directory, open '{}' ({})", js::ps(&file), e.kind()))?;
    let text = String::from_utf8_lossy(&raw);
    let mut raw: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(|e| e.to_string())?;
    js::normalize(&mut raw);
    let mut raw = crate::secret_box::open_copy(&raw, &bx, false);
    match raw.as_object_mut() {
        Some(o) => {
            o.insert("share".into(), share.clone());
        }
        None => return Err("Cannot create property 'share' on a config.json that isn't an object".into()),
    }
    let out = if get(&cfg, "lockSecrets") != Some(&Value::Bool(false)) {
        if bx.ready() {
            crate::secret_box::seal_copy(&raw, &bx, false)
        } else if crate::secret_box::plain_count(&raw, false) > 0 {
            return Err(crate::secret_box::box_stuck(&bx));
        } else {
            raw
        }
    } else {
        raw
    };
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = std::path::PathBuf::from(format!("{}.part", js::ps(&file)));
    std::fs::write(&part, crate::saving::spaced(&out, 2)).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &file).map_err(|e| e.to_string())
}

/// share-brains.js cleanAbilities: what a Bob says he can do, from his hello.
pub fn clean_abilities(j: &Value) -> Map<String, Value> {
    let n = |x: Option<&Value>, max: f64| {
        let v = js::number(x);
        if v.is_finite() && v > 0.0 {
            js::num(v.min(max))
        } else {
            json!(0)
        }
    };
    let mut out = Map::new();
    out.insert("ctx".into(), n(get(j, "ctx"), 1048576.0));
    out.insert("speed".into(), n(get(j, "speed"), 1000.0));
    let takes = js::is_true(get(j, "takesJobs"));
    out.insert("takesJobs".into(), json!(takes));
    let jobs: Vec<Value> = if takes {
        js::concat_list(get(j, "jobs")).into_iter().filter(|x| matches!(x.as_str(), Some("pictures" | "video" | "music" | "sfx" | "model3d" | "web" | "think" | "room" | "chat"))).collect()
    } else {
        vec![]
    };
    out.insert("jobs".into(), Value::Array(jobs));
    out.insert("jobsBusy".into(), json!(match get(j, "jobsBusy") {
        Some(Value::String(s)) => js::slice(s, 40),
        _ => String::new(),
    }));
    out.insert("queue".into(), n(get(j, "queue"), 999.0));
    for k in ["passAlong", "lendCard", "scut"] {
        out.insert(k.into(), json!(js::is_true(get(j, k))));
    }
    if let Some(r) = get(j, "room").filter(|r| r.is_object() || r.is_array()) {
        let (v, ram) = (n(get(r, "vramGB"), 4096.0), n(get(r, "ramGB"), 16384.0));
        if v != json!(0) || ram != json!(0) {
            out.insert("room".into(), json!({ "vramGB": v, "ramGB": ram }));
        }
    }
    if let Some(r) = get(j, "review").filter(|r| (r.is_object() || r.is_array()) && truthy(get(r, "brain"))) {
        out.insert("review".into(), json!({ "brain": js::slice(&js::string(get(r, "brain")), 60), "ctx": n(get(r, "ctx"), 1048576.0), "gb": n(get(r, "gb"), 1024.0) }));
    }
    // bob-net-check.js cleanCheck.
    if js::is_true(get(j, "checks")) || matches!(get(j, "checkBusy"), Some(Value::String(_))) {
        let busy = match get(j, "checkBusy") {
            Some(Value::String(s)) => js::slice(s, 20),
            _ => String::new(),
        };
        let brain = if truthy(get(j, "checkBrain")) { js::slice(&js::string(get(j, "checkBrain")), 60) } else { String::new() };
        out.insert("check".into(), json!({ "free": js::is_true(get(j, "checks")), "busy": busy, "brain": brain, "params": n(get(j, "checkParams"), 10000.0), "ctx": n(get(j, "checkCtx"), 1048576.0) }));
    }
    if let Some(Value::String(l)) = get(j, "look") {
        if look_id_ok(l) {
            out.insert("look".into(), json!(l));
        }
    }
    if let Some(Value::String(name)) = get(j, "name") {
        if !js::trim(name).is_empty() {
            let c: String = name.chars().filter(|c| !(('\u{0}'..='\u{1f}').contains(c) || *c == '<' || *c == '>')).collect();
            out.insert("hisName".into(), json!(js::slice(js::trim(&c), 40)));
        }
    }
    out
}

/// look.js LOOK_ID_RE: /^(?:[a-z]{1,20}(?:-\d{1,2})?|c:[a-z0-9.]{1,80})$/.
pub fn look_id_ok(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("c:") {
        if (1..=80).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.') {
            return true;
        }
    }
    let (word, num) = match s.split_once('-') {
        Some((w, n)) => (w, Some(n)),
        None => (s, None),
    };
    (1..=20).contains(&word.len()) && word.bytes().all(|c| c.is_ascii_lowercase()) && num.is_none_or(|n| (1..=2).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
}

/// links.js cleanLinks.
pub fn clean_links(j: Option<&Value>) -> Value {
    match j {
        Some(v) if v.is_object() || v.is_array() => json!({ "usb4": js::is_true(get(v, "usb4")), "port": js::is_true(get(v, "port")), "dongle": js::is_true(get(v, "dongle")), "wifi": js::is_true(get(v, "wifi")) }),
        _ => Value::Null,
    }
}

/// Lenders.strike: a failure; two in a row and he is skipped for an hour.
fn strike(b: &Brain, bob: &Value, why: &str) {
    let address = s_of(bob, "address");
    let skipped = {
        let mut m = mem(b);
        let s = m.state.entry(address).or_insert_with(|| {
            let mut s = Map::new();
            s.insert("ok".into(), json!(false));
            s.insert("at".into(), js::num(js::now_ms()));
            s
        });
        let n = if truthy(s.get("strikes")) { js::number(s.get("strikes")) } else { 0.0 } + 1.0;
        s.insert("strikes".into(), js::num(n));
        if n >= SKIP_AFTER {
            s.insert("strikes".into(), json!(0));
            s.insert("skipUntil".into(), js::num(js::now_ms() + SKIP_MS));
            true
        } else {
            false
        }
    };
    if skipped {
        crate::logbook::log(&b.cfg(), "borrow", &format!("{} failed twice ({why}); not asked again for an hour", js::string_or_empty(get(bob, "name"))));
    }
}

/// Lenders.hello: is this Bob there and willing? Remembered for 30 seconds when he is, a minute when he isn't.
pub fn hello(b: &Brain, bob: &Value, force: bool) -> Map<String, Value> {
    let address = s_of(bob, "address");
    if let Some(s) = state_of(b, &address) {
        let ok = js::truthy(s.get("ok"));
        if !force && js::now_ms() - js::number(s.get("at")) < if ok { GOOD_FOR } else { DOWN_FOR } {
            return s;
        }
    }
    let t0 = std::time::Instant::now();
    let mut out = Map::new();
    match call(b, bob, "/api/lend/hello", "GET", None, HELLO_MS) {
        Ok(r) => {
            let ms = t0.elapsed().as_millis() as f64;
            let (status, ok) = (r.status(), r.ok());
            let j = r.json();
            if ok && js::is_true(get(&j, "lend")) && !truthy(get(&j, "busy")) {
                out.insert("ok".into(), json!(true));
                out.insert("brain".into(), json!(js::slice(&passcode_of(get(&j, "brain")), 60)));
                out.insert("device".into(), json!(js::slice(&passcode_of(get(&j, "device")), 20)));
            } else {
                out.insert("ok".into(), json!(false));
                let why = match get(&j, "busy") {
                    x if truthy(x) => x.cloned().unwrap_or(Value::Null),
                    _ => json!(match status {
                        401 => "passcode not accepted".to_string(),
                        403 => "door closed".to_string(),
                        s => format!("answered {s}"),
                    }),
                };
                out.insert("why".into(), why);
            }
            if ok {
                out.extend(clean_abilities(&j));
                out.insert("ms".into(), js::num(ms));
                out.insert("up".into(), json!(true));
                out.insert("links".into(), clean_links(get(&j, "links")));
                learn_near(b, bob, get(&j, "home"));
                remember(b, bob, &j);
            }
        }
        Err(e) => {
            out.insert("ok".into(), json!(false));
            let why = if e.contains("passcode") || e.contains("tries") { e } else { "not reachable".to_string() };
            out.insert("why".into(), json!(why));
        }
    }
    // 1.5.214: a paired Bob we can't reach and whose home address we don't know: look for him on the home network
    // (Find, at most every ten minutes), which saves his home address.
    let not_reachable = out.get("why") == Some(&json!("not reachable"));
    if not_reachable && !truthy(get(bob, "home")) {
        let cfg = net_cfg(b);
        let remote_home = door_open(&cfg) && home_on(&cfg);
        let mut m = mem(b);
        if remote_home && m.looked_at <= js::now_ms() - 600000.0 {
            m.looked_at = js::now_ms();
            drop(m);
            let twin = b.twin();
            let _ = std::thread::Builder::new().name("bob-net-look-home".into()).spawn(move || {
                let _ = crate::pairing::find(&twin);
            });
        }
    }
    {
        let mut m = mem(b);
        if let Some(seen) = m.state.get(&address) {
            for k in ["measured", "reviewDownUntil", "strikes", "skipUntil"] {
                if let Some(v) = seen.get(k).filter(|v| truthy(Some(v))) {
                    out.insert(k.into(), v.clone());
                }
            }
            if !truthy(out.get("look")) {
                if let Some(v) = seen.get("look").filter(|v| truthy(Some(v))) {
                    out.insert("look".into(), v.clone());
                }
            }
        }
        out.insert("at".into(), js::num(js::now_ms()));
        m.state.insert(address, out.clone());
    }
    if not_reachable {
        strike(b, bob, "not reachable");
        if let Some(s) = state_of(b, &s_of(bob, "address")) {
            return s;
        }
    }
    out
}

/// Every Bob's hello at once (Promise.all), each on its own thread.
pub fn hello_all(b: &Brain, list: &[Value], force: bool) {
    std::thread::scope(|sc| {
        for bob in list {
            sc.spawn(move || hello(b, bob, force));
        }
    });
}

/// brain.js lenderStatus: each Bob on the list and his last hello, for Settings.
pub fn lender_status(b: &Brain, list: &[Value]) -> Vec<Value> {
    list.iter()
        .map(|x| {
            let address = s_of(x, "address");
            let s = state_of(b, &address);
            let g = |k: &str| s.as_ref().and_then(|s| s.get(k));
            let or = |k: &str, d: Value| g(k).filter(|v| truthy(Some(v))).cloned().unwrap_or(d);
            let ok = s.as_ref().map(|s| s.get("ok").cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null);
            let mut o = Map::new();
            o.insert("address".into(), get(x, "address").cloned().unwrap_or(Value::Null));
            if let Some(n) = get(x, "name") {
                o.insert("name".into(), n.clone());
            }
            o.insert("ok".into(), ok);
            o.insert("why".into(), or("why", json!("")));
            o.insert("brain".into(), or("brain", json!("")));
            o.insert("device".into(), or("device", json!("")));
            o.insert("ctx".into(), or("ctx", json!(0)));
            let speed = g("measured").and_then(|m| get(m, "tokPerSec")).filter(|v| truthy(Some(v))).cloned().unwrap_or_else(|| or("speed", json!(0)));
            o.insert("speed".into(), speed);
            o.insert("jobs".into(), or("jobs", json!([])));
            o.insert("jobsBusy".into(), or("jobsBusy", json!("")));
            o.insert("ms".into(), if truthy(g("ok")) { or("ms", json!(0)) } else { json!(0) });
            o.insert("lendCard".into(), json!(js::is_true(g("lendCard"))));
            o.insert("scut".into(), json!(js::is_true(g("scut"))));
            Value::Object(o)
        })
        .collect()
}

/// `brain.lenders.state.clear()`.
pub fn forget_hellos(b: &Brain) {
    mem(b).state.clear();
}

/// Lenders.nearAll for one Bob (Check links).
pub fn near_all(b: &Brain, address: &str) -> Vec<NearPath> {
    mem(b).near_all.get(address).cloned().unwrap_or_default()
}

/// What `addr` (a socket's address) is, as a Bob on the list: by his saved addresses or a shared home path, else by
/// the name he gave (net-cards.js bobFrom).
pub fn bob_from(b: &Brain, list: &[Value], ip: &str, name: &str) -> Option<Value> {
    let host_of = |a: &str| -> String {
        let a = a.strip_prefix("::ffff:").unwrap_or(a);
        let a = a.trim_start_matches('[');
        let a = match a.find(']') {
            Some(i) if a[i + 1..].is_empty() || (a[i + 1..].starts_with(':') && a[i + 2..].bytes().all(|c| c.is_ascii_digit()) && a.len() > i + 2) => &a[..i],
            _ => a,
        };
        match a.rfind(':') {
            Some(i) if i + 1 < a.len() && a[i + 1..].bytes().all(|c| c.is_ascii_digit()) => a[..i].to_string(),
            _ => a.to_string(),
        }
    };
    let h = host_of(ip);
    let m = mem(b);
    list.iter()
        .find(|x| ["address", "home", "ts"].iter().any(|k| { let a = s_of(x, k); !a.is_empty() && host_of(&a) == h }) || m.near_all.get(&s_of(x, "address")).is_some_and(|l| l.iter().any(|f| f.host == h)))
        .or_else(|| if name.is_empty() { None } else { list.iter().find(|x| get(x, "name") == Some(&json!(name))) })
        .cloned()
}

/// A Bob-Net address's host part is a Tailscale address (for an entry's other road).
pub fn is_ts_host(a: &str) -> bool {
    is_tailscale_ip(a.split(':').next().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_addresses_are_ones_on_our_own_networks() {
        let mine = vec![Nic::new("eth0", "192.168.1.20", "255.255.255.0")];
        assert_eq!(clean_home_address("http://192.168.1.030:7777/", &mine).as_deref(), Some("192.168.1.30:7777"));
        assert_eq!(clean_home_address("192.168.1.30", &mine).as_deref(), Some("192.168.1.30:7777"));
        assert_eq!(clean_home_address("192.168.1.20:7777", &mine), None, "this computer itself");
        assert_eq!(clean_home_address("192.168.2.30:7777", &mine), None, "another network");
        assert_eq!(clean_home_address("192.168.1.30:0", &mine), None);
        assert_eq!(clean_home_address("100.64.0.2:7777", &mine), None);
        assert_eq!(form_encode("a b+c/é"), "a+b%2Bc%2F%C3%A9");
        assert!(look_id_ok("bob") && look_id_ok("bob-12") && look_id_ok("c:ab.1") && !look_id_ok("Bob") && !look_id_ok("bob-123"));
    }

    #[test]
    fn abilities_are_cleaned_as_node_cleans_them() {
        let a = clean_abilities(&json!({ "ctx": 2e6, "speed": "12", "takesJobs": true, "jobs": ["think", "nope", "chat"], "queue": -1, "room": { "vramGB": 8 }, "checks": true, "look": "bob-2", "name": " Den<> " }));
        assert_eq!(Value::Object(a), json!({ "ctx": 1048576, "speed": 12, "takesJobs": true, "jobs": ["think", "chat"], "jobsBusy": "", "queue": 0, "passAlong": false, "lendCard": false, "scut": false, "room": { "vramGB": 8, "ramGB": 0 }, "check": { "free": true, "busy": "", "brain": "", "params": 0, "ctx": 0 }, "look": "bob-2", "hisName": "Den" }));
    }
}
