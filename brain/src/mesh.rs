// Mesh (Bob's Bob-Net): its settings and the reads that need no other device: GET and POST /api/share-brains (share-brains.js shareView
// and cleanSharePatch, job-pick.js cleanJobPick), GET /api/share-brains/link-log (link-log.js tailLinkLog), GET
// /api/bob-net/carry-out (who a chat can be sent to), GET /api/bob-net/pair (pairings this computer started) and GET
// /api/lend/powers (what a lent card's borrower has switched on). Settings, Devices reads and writes the first two.
//
// Cut-over group "mesh": what Node keeps in memory while it runs starts empty here, as it does in a Node that has
// just started. Every linked device's last hello reads as not asked yet (ok null), no introduction has been made, no
// pairing is under way and no card is lent. The POST doesn't do Node's follow-ups that talk to the other devices (a
// fresh hello to each when `check` is sent or Split large models is switched on, introductions when Introduce linked
// devices is on) and has no lent card to close; those come with the routes that talk to other devices.
//
// Not here: every route that talks to another device (pairing, lending a model or a card, sending chats and files, the
// approval cards, introductions) and the reads made from those (the party, the icons, the phone's glance, the file
// lists). They stay Node's until they are ported; after the switch-over they answer 501.
//
// Passcodes. A linked device's passcode lives in config.json only, locked with Bob's box (secret_box.rs), and never
// goes back to the page: the view says only whether one is set. The POST keeps every locked passcode as it is on disk
// and locks a new one before it is written. Node opens every secret and locks them all again; with a locked box that
// doesn't open (stuck), Node writes the ones it couldn't open as empty, which loses them. Here they stay as they were,
// and a new passcode that can't be locked is refused rather than written in plain words.

use crate::js::{self, get, is_true, not_false, string, truthy};
use crate::secret_box::{self, LockedBox};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::time::Duration;

/// share-brains.js WHEN: when Remote inference: use asks another device.
pub const WHEN: &[&str] = &["gaming", "busy", "always"];
/// share-brains.js MAX_BOBS.
pub const MAX_BOBS: usize = 16;
/// share-card.js SCUT_MBPS, SCUT_AUTO and SCUT_OLD_AUTO: the low-latency link's speed caps.
pub const SCUT_MBPS: &[f64] = &[50.0, 100.0, 300.0, 400.0, 1000.0];
pub const SCUT_AUTO: f64 = 400.0;
const SCUT_OLD_AUTO: f64 = 100.0;
/// job-pick.js JOB_RULES, JOB_KINDS and JOB_MAX_QUEUE.
pub const JOB_RULES: &[&str] = &["leastBusy", "fastest", "biggest", "closest", "computers"];
pub const JOB_KINDS: &[&str] = &["pictures", "video", "music", "sfx", "model3d", "web", "think", "room"];
const JOB_MAX_QUEUE: &[f64] = &[0.0, 1.0, 2.0, 3.0, 5.0];
/// link-log.js LINK_LOG.
pub const LINK_LOG: &str = "bob-net-link.log";

fn not_here(msg: &str) -> Reply {
    Reply::err(403, msg)
}

// ---------------------------------------------------------------- addresses

/// phone-access.js isTailscaleIp: 100.64.0.0/10.
pub fn is_tailscale_ip(a: &str) -> bool {
    let p: Vec<&str> = a.split('.').collect();
    if p.len() != 4 || p[0] != "100" || !p[1..].iter().all(|x| (1..=3).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let n: Vec<u32> = p[1..].iter().map(|x| x.parse().unwrap_or(999)).collect();
    (64..=127).contains(&n[0]) && n[1] <= 255 && n[2] <= 255
}

/// share-brains.js TS_NAME: a Tailscale machine name (name.tailnet.ts.net).
fn ts_name(s: &str) -> bool {
    let Some(rest) = s.strip_suffix(".ts.net") else { return false };
    let label = |l: &str| {
        let b = l.as_bytes();
        !b.is_empty() && b[0].is_ascii_lowercase() | b[0].is_ascii_digit() && {
            let last = b[b.len() - 1];
            last.is_ascii_lowercase() || last.is_ascii_digit()
        } && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
    };
    rest.split('.').all(label)
}

/// "host:port" ends in a port of 1 to 5 digits (/:\d{1,5}$/).
fn has_port(s: &str) -> bool {
    match s.rfind(':') {
        Some(i) => {
            let d = &s[i + 1..];
            (1..=5).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

fn strip_scheme_and_slashes(a: &str) -> String {
    let s = js::trim(a).to_lowercase();
    let s = s.strip_prefix("http://").or_else(|| s.strip_prefix("https://")).map(str::to_string).unwrap_or(s);
    s.trim_end_matches('/').to_string()
}

/// share-brains.js cleanAddress: "100.101.102.103:7777" or "name.tailnet.ts.net:7777"; Tailscale only.
pub fn clean_address(a: &str) -> Option<String> {
    let mut s = strip_scheme_and_slashes(a);
    if let Some(x) = s.strip_suffix('.') {
        s = x.to_string();
    }
    if !has_port(&s) {
        s = format!("{s}:7777");
    }
    let i = s.rfind(':')?;
    let name = s[..i].strip_suffix('.').unwrap_or(&s[..i]);
    let port: u32 = s[i + 1..].parse().ok()?;
    if !(1..=65535).contains(&port) {
        return None;
    }
    (is_tailscale_ip(name) || (js::len16(name) <= 253 && ts_name(name))).then(|| format!("{name}:{port}"))
}

/// share-card.js quad: an IPv4 address's four numbers, each at most 255.
fn quad(a: &str) -> Option<[u32; 4]> {
    let p: Vec<&str> = a.split('.').collect();
    if p.len() != 4 || !p.iter().all(|x| (1..=3).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let n: Vec<u32> = p.iter().map(|x| x.parse().unwrap()).collect();
    n.iter().all(|x| *x <= 255).then(|| [n[0], n[1], n[2], n[3]])
}

fn plain_ip(a: &str) -> &str {
    if a.len() >= 7 && a[..7].eq_ignore_ascii_case("::ffff:") {
        &a[7..]
    } else {
        a
    }
}

/// share-card.js isHomeIp: 10.x, 172.16-31.x, 192.168.x and 169.254.x (a cable straight between two computers).
pub fn is_home_ip(a: &str) -> bool {
    quad(plain_ip(a)).is_some_and(|q| q[0] == 10 || (q[0] == 172 && (16..=31).contains(&q[1])) || (q[0] == 192 && q[1] == 168) || (q[0] == 169 && q[1] == 254))
}

fn num4(q: [u32; 4]) -> u32 {
    (q[0] << 24) | (q[1] << 16) | (q[2] << 8) | q[3]
}

/// share-card.js sameNet.
pub fn same_net(a: &str, b: &str, mask: &str) -> bool {
    match (quad(plain_ip(a)), quad(plain_ip(b)), quad(mask)) {
        (Some(x), Some(y), Some(m)) => num4(x) & num4(m) == num4(y) & num4(m),
        _ => false,
    }
}

/// One of this computer's home-network addresses with its netmask (share-card.js homeIps).
#[derive(Debug, Clone, PartialEq)]
pub struct HomeIp {
    pub address: String,
    pub netmask: String,
}

/// share-brains.js cleanHomeAddress: a plain home address on a network this computer is on itself, never itself.
pub fn clean_home_address(a: &str, mine: &[HomeIp]) -> Option<String> {
    let mut s = strip_scheme_and_slashes(a);
    if !has_port(&s) {
        s = format!("{s}:7777");
    }
    let (ip, port) = s.rsplit_once(':')?;
    if !(1..=5).contains(&port.len()) || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // A part above 255 fits Node's pattern but is no home address (isHomeIp says no), so quad's None is the same.
    let q = quad(ip).filter(|_| is_home_ip(ip))?;
    let ip = format!("{}.{}.{}.{}", q[0], q[1], q[2], q[3]);
    let port: u32 = port.parse().ok()?;
    if !(1..=65535).contains(&port) {
        return None;
    }
    if mine.iter().any(|m| m.address == ip) {
        return None;
    }
    mine.iter().any(|m| same_net(&m.address, &ip, &m.netmask)).then(|| format!("{ip}:{port}"))
}

/// share-brains.js homeOn (phone-access.js homeNetOn): on unless switched off by hand.
pub fn home_on(cfg: &Value) -> bool {
    let r = get(cfg, "remote");
    not_false(r.and_then(|r| get(r, "homeNet"))) || !is_true(r.and_then(|r| get(r, "homeNetChosen")))
}

/// share-brains.js cleanBobAddress: Tailscale always; a home address too while home network access is on. `home` is
/// asked only when it is needed (reading the computer's networks runs a program).
pub fn clean_bob_address(cfg: &Value, a: &str, home: &dyn Fn() -> Vec<HomeIp>) -> Option<String> {
    clean_address(a).or_else(|| if home_on(cfg) && could_be_home(a) { clean_home_address(a, &home()) } else { None })
}

/// Whether `a` is a home address at all, before the computer's own networks are read for it.
fn could_be_home(a: &str) -> bool {
    let s = strip_scheme_and_slashes(a);
    let ip = if has_port(&s) { s.rsplit_once(':').map_or("", |x| x.0) } else { s.as_str() };
    quad(ip).is_some() && is_home_ip(ip)
}

fn bad_address(cfg: &Value) -> &'static str {
    if home_on(cfg) {
        "That isn't an address I can use. It looks like 192.168.x.y:7777 (on this home network), 100.x.y.z:7777 or name.something.ts.net:7777."
    } else {
        "That isn't a Tailscale address. It looks like 100.x.y.z:7777 or name.something.ts.net:7777. For a plain home network, turn on \"Home network access\" first."
    }
}

/// This computer's own home-network addresses (share-card.js homeIps), asked of the system's own tool: `ip` on Linux,
/// `ifconfig` on a Mac, PowerShell on Windows. None when the tool isn't there.
pub fn home_ips(b: &Brain) -> Vec<HomeIp> {
    own_ipv4s(b).into_iter().filter(|m| is_home_ip(&m.address)).collect()
}

/// Every IPv4 address of this computer, with its mask, asked of the system's own tool as `home_ips` does.
pub fn own_ipv4s(b: &Brain) -> Vec<HomeIp> {
    let t = Duration::from_secs(5);
    let out = match b.machine.platform.as_str() {
        "win32" => {
            let cmd = "Get-NetIPAddress -AddressFamily IPv4 | ForEach-Object { $_.IPAddress + '/' + $_.PrefixLength }";
            b.outside.run("powershell.exe", &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), cmd.into()], t)
        }
        "darwin" => b.outside.run("/sbin/ifconfig", &[], t),
        _ => b.outside.run("ip", &["-4".into(), "-o".into(), "addr".into(), "show".into()], t),
    };
    parse_ipv4s(&out.unwrap_or_default())
}

fn mask_of_prefix(n: u32) -> String {
    let m: u32 = if n == 0 { 0 } else { u32::MAX << (32 - n.min(32)) };
    format!("{}.{}.{}.{}", m >> 24, (m >> 16) & 255, (m >> 8) & 255, m & 255)
}

/// Reads "inet 192.168.1.5/24", "192.168.1.5/24" and "inet 192.168.1.5 netmask 0xffffff00" lines; keeps the home ones.
pub fn parse_home_ips(text: &str) -> Vec<HomeIp> {
    parse_ipv4s(text).into_iter().filter(|m| is_home_ip(&m.address)).collect()
}

/// The same lines, every address kept (Tailscale's too).
pub fn parse_ipv4s(text: &str) -> Vec<HomeIp> {
    let mut out: Vec<HomeIp> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let mut found: Option<(String, String)> = None;
        for (i, w) in words.iter().enumerate() {
            let cand = if *w == "inet" { words.get(i + 1).copied() } else if words.len() == 1 { Some(*w) } else { None };
            let Some(c) = cand else { continue };
            if let Some((ip, pre)) = c.split_once('/') {
                if let Ok(n) = pre.parse::<u32>() {
                    found = Some((ip.to_string(), mask_of_prefix(n)));
                }
            } else if *w == "inet" {
                let mask = words.iter().position(|x| *x == "netmask").and_then(|j| words.get(j + 1)).map(|m| match m.strip_prefix("0x") {
                    Some(h) => u32::from_str_radix(h, 16).map(|v| format!("{}.{}.{}.{}", v >> 24, (v >> 16) & 255, (v >> 8) & 255, v & 255)).unwrap_or_default(),
                    None => m.to_string(),
                });
                found = Some((c.to_string(), mask.unwrap_or_else(|| "255.255.255.0".into())));
            }
            if found.is_some() {
                break;
            }
        }
        if let Some((address, netmask)) = found {
            if !address.is_empty() && !out.iter().any(|x| x.address == address) {
                out.push(HomeIp { address, netmask });
            }
        }
    }
    out
}

// ---------------------------------------------------------------- the settings

/// share-brains.js cleanName: no control characters or angle brackets, trimmed, at most 40 UTF-16 units.
fn clean_name(v: Option<&Value>) -> String {
    let s: String = js::string_or_empty(v).chars().filter(|c| (*c as u32) > 0x1f && *c != '<' && *c != '>').collect();
    js::slice(js::trim(&s), 40)
}

/// wifi-tune.js cleanWifiWas: what Calibrate Wi-Fi changed, so Put it back can restore it.
fn clean_wifi_was(w: Option<&Value>) -> Option<Value> {
    let w = w.filter(|w| w.is_object())?;
    if !truthy(get(w, "adapter")) || !truthy(get(w, "setting")) {
        return None;
    }
    Some(json!({
        "adapter": js::slice(&string(get(w, "adapter")), 120),
        "setting": js::slice(&string(get(w, "setting")), 120),
        "value": js::slice(&js::string_or_empty(get(w, "value")), 120),
    }))
}

/// job-pick.js cleanJobPick: how Send tasks picks a device for a whole task. `bobs` limits "first" to listed devices.
pub fn clean_job_pick(p: Option<&Value>, bobs: &[Value]) -> Value {
    let x = p.filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({}));
    let rules: Vec<Value> = match get(&x, "rules") {
        Some(Value::Array(a)) => {
            let mut seen: Vec<String> = Vec::new();
            for r in a.iter().map(|r| string(Some(r))) {
                if JOB_RULES.contains(&r.as_str()) && !seen.contains(&r) {
                    seen.push(r);
                }
            }
            seen.into_iter().map(Value::String).collect()
        }
        _ => vec![json!("leastBusy")],
    };
    let known: Vec<String> = bobs.iter().map(|b| string(get(b, "address"))).collect();
    let mut first = Map::new();
    if let Some(f) = get(&x, "first").filter(|f| f.is_object()) {
        for k in JOB_KINDS {
            if let Some(Value::String(a)) = get(f, k) {
                if bobs.is_empty() || known.iter().any(|x| x == a) {
                    first.insert((*k).into(), Value::String(js::slice(a, 120)));
                }
            }
        }
    }
    let mq = js::number(get(&x, "maxQueue"));
    json!({
        "rules": rules,
        "homeOnly": is_true(get(&x, "homeOnly")),
        "computersOnly": is_true(get(&x, "computersOnly")),
        "maxQueue": if JOB_MAX_QUEUE.contains(&mq) { js::num(mq) } else { json!(0) },
        "first": first,
    })
}

/// job-pick.js isDefaultPick: nothing differs from how the pick always worked.
pub fn is_default_pick(p: Option<&Value>) -> bool {
    let c = clean_job_pick(p, &[]);
    c["rules"] == json!(["leastBusy"]) && c["homeOnly"] == json!(false) && c["computersOnly"] == json!(false) && c["maxQueue"] == json!(0) && c["first"].as_object().is_some_and(Map::is_empty)
}

/// share-card.js scutChosen: a speed cap picked by hand (not Auto).
fn scut_chosen(s: &Value) -> bool {
    let n = js::number(get(s, "scutMbps"));
    is_true(get(s, "scutMbpsChosen")) || (SCUT_MBPS.contains(&n) && n != SCUT_AUTO && n != SCUT_OLD_AUTO)
}

fn spread_of(s: &Value) -> &'static str {
    match get(s, "spread").and_then(Value::as_str) {
        Some("toobig") => "toobig",
        Some("big") => "big",
        _ => "off",
    }
}

fn when_of(v: Option<&Value>) -> &'static str {
    v.and_then(Value::as_str).and_then(|w| WHEN.iter().find(|x| **x == w).copied()).unwrap_or("gaming")
}

fn list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// share-brains.js doorOpen: the door for linked devices is on and has a passcode. `passcode` is the opened one.
fn door_open(cfg: &Value, passcode: &str) -> bool {
    truthy(js::at(cfg, &["remote", "enabled"])) && js::len16(passcode) >= 6
}

/// share-brains.js shareView, with each device's opened passcode looked up by `passcode_of(address)`.
pub fn share_view(cfg: &Value, door_passcode: &str, passcode_of: &dyn Fn(&Value) -> String) -> Value {
    let empty = json!({});
    let s = get(cfg, "share").filter(|s| truthy(Some(s))).unwrap_or(&empty);
    let b = get(s, "borrow").filter(|b| truthy(Some(b))).unwrap_or(&empty);
    let bobs = list(get(b, "bobs"));
    let spread = spread_of(s);
    let view_bobs: Vec<Value> = bobs
        .iter()
        .map(|x| {
            let mut o = Map::new();
            if let Some(n) = get(x, "name") {
                o.insert("name".into(), n.clone());
            }
            if let Some(a) = get(x, "address") {
                o.insert("address".into(), a.clone());
            }
            o.insert("passcodeSet".into(), json!(js::len16(&passcode_of(x)) >= 6));
            Value::Object(o)
        })
        .collect();
    json!({
        "lend": is_true(get(s, "lend")),
        "takeJobs": is_true(get(s, "takeJobs")),
        "passAlong": is_true(get(s, "passAlong")),
        "lendCard": is_true(get(s, "lendCard")),
        "lendFreesOwn": is_true(get(s, "lendFreesOwn")),
        "lendChecks": is_true(get(s, "lendChecks")),
        "cardsEverywhere": is_true(get(s, "cardsEverywhere")),
        "spread": spread,
        "homeNet": not_false(get(s, "homeNet")),
        "scut": is_true(get(s, "scut")),
        "scutMbps": if scut_chosen(s) { js::num(js::number(get(s, "scutMbps"))) } else { json!("auto") },
        "scutSeal": not_false(get(s, "scutSeal")),
        "wifiWas": clean_wifi_was(get(s, "wifiWas")).is_some(),
        "linkDebug": is_true(get(s, "linkDebug")),
        "mode": if is_true(get(s, "lendCard")) || spread != "off" { "bigger" } else { "more" },
        "doorOpen": door_open(cfg, door_passcode),
        "borrow": {
            "on": is_true(get(b, "on")),
            "jobs": is_true(get(b, "jobs")),
            "checks": is_true(get(b, "checks")),
            "when": when_of(get(b, "when")),
            "bobs": view_bobs,
            "pick": clean_job_pick(get(b, "pick"), &bobs),
        },
    })
}

/// share-brains.js cleanSharePatch: a change from Settings, checked. Ok(share to save) or Err(why). `cur` is the share
/// as saved (each passcode as it is on disk, locked or not); a device added without a new passcode keeps its old one.
pub fn clean_share_patch(cfg: &Value, cur: &Value, b: &Value, home: &dyn Fn() -> Vec<HomeIp>) -> Result<Value, String> {
    let empty = json!({});
    let cur = Some(cur).filter(|c| truthy(Some(c))).unwrap_or(&empty);
    let cb = get(cur, "borrow").filter(|x| truthy(Some(x))).unwrap_or(&empty);
    let has = |k: &str| get(b, k).is_some();
    let cur_bobs = list(get(cb, "bobs"));
    let mbps = js::number(get(cur, "scutMbps"));
    let mut next = Map::new();
    for k in ["lend", "takeJobs", "passAlong", "lendCard", "lendFreesOwn", "lendChecks", "cardsEverywhere"] {
        next.insert(k.into(), json!(is_true(get(cur, k))));
    }
    next.insert("homeNet".into(), json!(not_false(get(cur, "homeNet"))));
    next.insert("scut".into(), json!(is_true(get(cur, "scut"))));
    next.insert("scutMbps".into(), js::num(if SCUT_MBPS.contains(&mbps) { mbps } else { SCUT_AUTO }));
    if is_true(get(cur, "scutMbpsChosen")) {
        next.insert("scutMbpsChosen".into(), json!(true));
    }
    next.insert("scutSeal".into(), json!(not_false(get(cur, "scutSeal"))));
    next.insert("linkDebug".into(), json!(is_true(get(cur, "linkDebug"))));
    if let Some(w) = clean_wifi_was(get(cur, "wifiWas")) {
        next.insert("wifiWas".into(), w);
    }
    next.insert("spread".into(), json!(spread_of(cur)));
    // Its place, after spread: a key added below (scutMbpsChosen) lands after it, as in Node.
    next.insert("borrow".into(), Value::Null);
    let mut borrow = Map::new();
    borrow.insert("on".into(), json!(is_true(get(cb, "on"))));
    borrow.insert("jobs".into(), json!(is_true(get(cb, "jobs"))));
    borrow.insert("checks".into(), json!(is_true(get(cb, "checks"))));
    borrow.insert("when".into(), json!(when_of(get(cb, "when"))));
    borrow.insert("bobs".into(), Value::Array(cur_bobs.clone()));
    if truthy(get(cb, "pick")) && !is_default_pick(get(cb, "pick")) {
        borrow.insert("pick".into(), clean_job_pick(get(cb, "pick"), &cur_bobs));
    }

    for (key, to) in [("lend", "lend"), ("takeJobs", "takeJobs"), ("passAlong", "passAlong"), ("lendChecks", "lendChecks"), ("cardsEverywhere", "cardsEverywhere")] {
        if has(key) {
            next.insert(to.into(), json!(is_true(get(b, key))));
        }
    }
    if has("askChecks") {
        borrow.insert("checks".into(), json!(is_true(get(b, "askChecks"))));
    }
    let bobs_len = |borrow: &Map<String, Value>| borrow["bobs"].as_array().map_or(0, Vec::len);
    if has("mode") {
        match get(b, "mode").and_then(Value::as_str) {
            Some("more") => {
                next.insert("lendCard".into(), json!(false));
                next.insert("spread".into(), json!("off"));
            }
            Some("bigger") => {
                next.insert("lendCard".into(), json!(true));
                if next["spread"] == json!("off") {
                    next.insert("spread".into(), json!("toobig"));
                }
                if bobs_len(&borrow) == 0 {
                    return Err("Bigger Bobs needs another Bob to pool with. Add one of your other Bobs first.".into());
                }
            }
            _ => return Err("Pick More Bobs or Bigger Bobs.".into()),
        }
    }
    if has("lendCard") {
        next.insert("lendCard".into(), json!(is_true(get(b, "lendCard"))));
    }
    if has("lendFreesOwn") {
        next.insert("lendFreesOwn".into(), json!(is_true(get(b, "lendFreesOwn"))));
    }
    if has("homeNet") {
        next.insert("homeNet".into(), json!(not_false(get(b, "homeNet"))));
    }
    if has("scut") {
        next.insert("scut".into(), json!(is_true(get(b, "scut"))));
    }
    if has("scutSeal") {
        next.insert("scutSeal".into(), json!(not_false(get(b, "scutSeal"))));
    }
    if has("linkDebug") {
        next.insert("linkDebug".into(), json!(is_true(get(b, "linkDebug"))));
    }
    if has("scutMbps") {
        if get(b, "scutMbps") == Some(&json!("auto")) {
            next.insert("scutMbps".into(), js::num(SCUT_AUTO));
            next.insert("scutMbpsChosen".into(), json!(false));
        } else {
            let n = js::number(get(b, "scutMbps"));
            if !SCUT_MBPS.contains(&n) {
                return Err("Pick a speed cap for SCUT.".into());
            }
            next.insert("scutMbps".into(), js::num(n));
            next.insert("scutMbpsChosen".into(), json!(true));
        }
    }
    if has("spread") {
        match get(b, "spread").and_then(Value::as_str) {
            Some(s @ ("off" | "toobig" | "big")) => {
                next.insert("spread".into(), json!(s));
            }
            _ => return Err("Pick when to spread a brain.".into()),
        }
    }
    if has("sendJobs") {
        borrow.insert("jobs".into(), json!(is_true(get(b, "sendJobs"))));
    }
    if has("when") {
        match get(b, "when").and_then(Value::as_str).filter(|w| WHEN.contains(w)) {
            Some(w) => {
                borrow.insert("when".into(), json!(w));
            }
            None => return Err("Pick when to borrow.".into()),
        }
    }
    if has("jobPick") {
        let mut merged = clean_job_pick(borrow.get("pick"), &[]).as_object().cloned().unwrap_or_default();
        if let Some(Value::Object(o)) = get(b, "jobPick") {
            for (k, v) in o {
                merged.insert(k.clone(), v.clone());
            }
        }
        let bobs = list(borrow.get("bobs"));
        let pk = clean_job_pick(Some(&Value::Object(merged)), &bobs);
        if is_default_pick(Some(&pk)) {
            borrow.shift_remove("pick");
        } else {
            borrow.insert("pick".into(), pk);
        }
    }
    if let Some(add) = get(b, "addBob").filter(|a| truthy(Some(a))) {
        let Some(address) = clean_bob_address(cfg, &js::string_or_empty(get(add, "address")), home) else { return Err(bad_address(cfg).into()) };
        let passcode = js::trim(&js::string_or_empty(get(add, "passcode"))).to_string();
        let bobs = list(borrow.get("bobs"));
        let at = |x: &Value, k: &str| get(x, k).and_then(Value::as_str) == Some(address.as_str());
        let old = bobs.iter().position(|x| at(x, "address")).or_else(|| bobs.iter().position(|x| at(x, "home") || at(x, "ts")));
        if old.is_none() && js::len16(&passcode) < 6 {
            return Err("Type that Bob's passcode (at least 6 characters).".into());
        }
        if !passcode.is_empty() && js::len16(&passcode) > 64 {
            return Err("That passcode is too long.".into());
        }
        let name = match clean_name(get(add, "name")) {
            n if !n.is_empty() => n,
            _ => address.split(':').next().unwrap_or("").split('.').next().unwrap_or("").to_string(),
        };
        let mut entry = Map::new();
        entry.insert("name".into(), json!(name));
        entry.insert("address".into(), json!(address));
        entry.insert("passcode".into(), if passcode.is_empty() { old.and_then(|i| get(&bobs[i], "passcode")).cloned().unwrap_or(Value::Null) } else { json!(passcode) });
        if let Some(i) = old {
            for k in ["address", "home", "ts"] {
                if let Some(a) = get(&bobs[i], k).filter(|a| truthy(Some(a))) {
                    let a = string(Some(a));
                    if a != address {
                        let key = if is_tailscale_ip(a.split(':').next().unwrap_or("")) { "ts" } else { "home" };
                        entry.insert(key.into(), json!(a));
                    }
                }
            }
        }
        let mut kept: Vec<Value> = bobs.iter().enumerate().filter(|(i, x)| Some(*i) != old && !at(x, "address")).map(|(_, x)| x.clone()).collect();
        kept.push(Value::Object(entry));
        if kept.len() > MAX_BOBS {
            return Err(format!("Up to {MAX_BOBS} Bobs."));
        }
        borrow.insert("bobs".into(), Value::Array(kept));
    }
    if let Some(rm) = get(b, "removeBob").filter(|r| truthy(Some(r))) {
        let r = string(Some(rm));
        let gone = clean_bob_address(cfg, &r, home).or_else(|| clean_address(&r)).unwrap_or(r);
        let bobs: Vec<Value> = list(borrow.get("bobs")).into_iter().filter(|x| get(x, "address").and_then(Value::as_str) != Some(gone.as_str())).collect();
        borrow.insert("bobs".into(), Value::Array(bobs));
    }
    if let Some(Value::Array(order)) = get(b, "order") {
        let cleaned: Vec<Option<String>> = order.iter().map(|x| clean_bob_address(cfg, &js::string_or_empty(Some(x)), home)).collect();
        let at = |x: &Value| {
            let a = get(x, "address").and_then(Value::as_str).map(str::to_string);
            cleaned.iter().position(|c| c.is_some() && *c == a).unwrap_or(99)
        };
        let mut bobs = list(borrow.get("bobs"));
        bobs.sort_by_key(|x| at(x));
        borrow.insert("bobs".into(), Value::Array(bobs));
    }
    if has("borrow") {
        borrow.insert("on".into(), json!(is_true(get(b, "borrow"))));
    }
    let wants = is_true(borrow.get("on")) || is_true(borrow.get("jobs")) || (has("askChecks") && is_true(borrow.get("checks"))) || (has("spread") && next["spread"] != json!("off"));
    if wants && bobs_len(&borrow) == 0 {
        return Err("Add one of your other Bobs first.".into());
    }
    next.insert("borrow".into(), Value::Object(borrow));
    Ok(Value::Object(next))
}

// ---------------------------------------------------------------- reading and writing config.json

pub(crate) fn raw_config(b: &Brain) -> Value {
    js::read_json(&b.home.config_file).filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// Bob's settings with `share` as config.json holds it. Node keeps the share it last saved in memory; read from the
/// file each time, the same share comes back (the settings view leaves out secrets and drops a speed cap that a newer
/// default replaced, so it isn't used for share).
fn with_saved_share(b: &Brain, raw: &Value) -> Value {
    let mut cfg = b.cfg();
    if let Value::Object(o) = &mut cfg {
        match get(raw, "share") {
            Some(s) => {
                o.insert("share".into(), s.clone());
            }
            None => {
                o.shift_remove("share");
            }
        }
    }
    cfg
}

/// The opened passcode of each device on the list, by address, and the door's own passcode.
pub(crate) fn passcodes(raw: &Value, bx: &LockedBox) -> (Vec<(String, String)>, String) {
    let opened = |v: Option<&Value>| match v {
        Some(Value::String(s)) if !s.is_empty() => bx.open(s),
        Some(v) if truthy(Some(v)) => string(Some(v)),
        _ => String::new(),
    };
    let bobs = list(js::at(raw, &["share", "borrow", "bobs"])).iter().map(|x| (string(get(x, "address")), opened(get(x, "passcode")))).collect();
    (bobs, opened(js::at(raw, &["remote", "passcode"])))
}

/// secret-box.js lockOn: Locked secrets is on unless switched off.
pub(crate) fn lock_secrets(cfg: &Value) -> bool {
    not_false(get(cfg, "lockSecrets"))
}

/// Every secret field still in plain words (secret-box.js mapSecrets), as JSON pointers.
fn plain_secrets(v: &Value, at: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 10 {
        return;
    }
    let mut one = |k: &str, x: &Value| {
        let here = format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
        match x {
            Value::String(s) if !s.is_empty() && crate::config::SECRET_FIELDS.contains(&k) && !secret_box::is_locked(s) => out.push(here),
            Value::Object(_) | Value::Array(_) => plain_secrets(x, &here, depth + 1, out),
            _ => {}
        }
    };
    match v {
        Value::Object(o) => o.iter().for_each(|(k, x)| one(k, x)),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| one(&i.to_string(), x)),
        _ => {}
    }
}

/// share-brains.js saveShare: config.json with `share` put in. With Locked secrets on, every secret still in plain
/// words is locked first; a box that doesn't open refuses the write rather than leave one in plain words. Locked ones
/// are written as they were read.
pub fn with_share(raw: &Value, share: &Value, lock_on: bool, bx: &LockedBox) -> Result<Value, String> {
    with_key(raw, "share", share, lock_on, bx)
}

/// config.json with `key` set to `v`, secrets locked as `with_share` does.
pub(crate) fn with_key(raw: &Value, key: &str, v: &Value, lock_on: bool, bx: &LockedBox) -> Result<Value, String> {
    let mut out = raw.clone();
    if let Value::Object(o) = &mut out {
        o.insert(key.into(), v.clone());
    }
    if lock_on {
        let mut plain = Vec::new();
        plain_secrets(&out, "", 0, &mut plain);
        if !plain.is_empty() && !bx.ready() {
            return Err("The locked box for saved passcodes didn't open, so the passcode wasn't saved. Nothing was changed.".into());
        }
        for p in plain {
            let iv: [u8; 12] = crate::agent::live::random_bytes(12).try_into().unwrap_or([0; 12]);
            if let Some(x) = out.pointer_mut(&p) {
                let sealed = bx.seal_with_iv(x.as_str().unwrap_or(""), iv).ok_or("The passcode couldn't be locked. Nothing was changed.")?;
                *x = Value::String(sealed);
            }
        }
    }
    Ok(out)
}

/// writeSecretJson's write: beside, then renamed over, two-space JSON as JSON.stringify writes it.
pub(crate) fn write_config(file: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut v = v.clone();
    js::normalize(&mut v);
    let part = std::path::PathBuf::from(format!("{}.part", file.display()));
    std::fs::write(&part, serde_json::to_string_pretty(&v).unwrap_or_default())?;
    std::fs::rename(&part, file)
}

// ---------------------------------------------------------------- routes

/// brain.js lenderStatus with no hello asked yet: each listed device that has an address this computer can use.
fn lender_status(cfg: &Value, home: &dyn Fn() -> Vec<HomeIp>) -> Vec<Value> {
    listed_bobs(cfg, home)
        .iter()
        .map(|x| {
            let mut o = Map::new();
            if let Some(a) = get(x, "address") {
                o.insert("address".into(), a.clone());
            }
            if let Some(n) = get(x, "name") {
                o.insert("name".into(), n.clone());
            }
            for (k, v) in [("ok", Value::Null), ("why", json!("")), ("brain", json!("")), ("device", json!("")), ("ctx", json!(0)), ("speed", json!(0)), ("jobs", json!([])), ("jobsBusy", json!("")), ("ms", json!(0)), ("lendCard", json!(false)), ("scut", json!(false))] {
                o.insert(k.into(), v);
            }
            Value::Object(o)
        })
        .collect()
}

/// share-brains.js Lenders.bobs: the listed devices whose address this computer can use.
fn listed_bobs(cfg: &Value, home: &dyn Fn() -> Vec<HomeIp>) -> Vec<Value> {
    let home_cache = std::cell::OnceCell::new();
    let cached = || home_cache.get_or_init(home).clone();
    list(js::at(cfg, &["share", "borrow", "bobs"])).into_iter().filter(|x| clean_bob_address(cfg, &js::string_or_empty(get(x, "address")), &cached).is_some()).collect()
}

fn view_reply(cfg: &Value, raw: &Value, bx: &LockedBox, home: &dyn Fn() -> Vec<HomeIp>) -> Value {
    let (bobs, door) = passcodes(raw, bx);
    let passcode_of = |x: &Value| {
        let a = string(get(x, "address"));
        bobs.iter().find(|(at, _)| *at == a).map(|(_, p)| p.clone()).unwrap_or_default()
    };
    let mut v = share_view(cfg, &door, &passcode_of);
    v["lenders"] = Value::Array(lender_status(cfg, home));
    v["introductions"] = json!([]);
    v
}

/// GET /api/share-brains: Bob-Net's settings (never a passcode), each device's last hello and the introductions made.
/// The settings with `share` as config.json holds it (for Mesh pairing).
pub(crate) fn cfg_with_saved_share(b: &Brain) -> Value {
    with_saved_share(b, &raw_config(b))
}

/// A share change as Settings makes it (cleanSharePatch, then saveShare), without the page's view: pairing's addBob.
pub(crate) fn save_share_patch(b: &Brain, patch: &Value) -> Result<Value, String> {
    let raw = raw_config(b);
    let cfg = with_saved_share(b, &raw);
    let cur = get(&raw, "share").cloned().unwrap_or(Value::Null);
    let home = || home_ips(b);
    let share = clean_share_patch(&cfg, &cur, patch, &home)?;
    let out = with_share(&raw, &share, lock_secrets(&cfg), &b.locked_box())?;
    write_config(&b.home.config_file, &out).map_err(|e| format!("config.json couldn't be saved ({e})."))?;
    Ok(share)
}

/// Pairing's group(): a paired device's home-network address saved beside its entry, so it works without Tailscale.
pub(crate) fn save_bob_home(b: &Brain, address: &str, home: &str) -> Result<(), String> {
    let raw = raw_config(b);
    let mut share = get(&raw, "share").cloned().unwrap_or(Value::Null);
    let Some(e) = share.pointer_mut("/borrow/bobs").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|x| string(get(x, "address")) == address)) else {
        return Err("not on the list".into());
    };
    e["home"] = json!(home);
    let cfg = with_saved_share(b, &raw);
    let out = with_share(&raw, &share, lock_secrets(&cfg), &b.locked_box())?;
    write_config(&b.home.config_file, &out).map_err(|e| e.to_string())
}

/// scut-seal.js KEYS_FILE and MAX_KEYS: the link keys for sealed packets, one per paired device.
pub const LINK_KEYS: &str = "bob-net-link-keys.json";
const MAX_LINK_KEYS: usize = 64;

/// scut-seal.js keyName: whose key it is, the other device's address without the port.
pub fn link_key_name(address: &str) -> String {
    let a = address.strip_prefix("::ffff:").unwrap_or(address);
    let a = match a.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => h,
        _ => a,
    };
    js::slice(&a.to_lowercase(), 120)
}

fn link_key_ok(k: &str) -> bool {
    k.len() == 64 && k.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// scut-seal.js readAll: every link key kept, opened.
pub fn link_keys(data_dir: &Path, bx: &LockedBox) -> Map<String, Value> {
    let raw = js::read_json(&data_dir.join(LINK_KEYS)).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let open = secret_box::open_copy(&raw, bx, true);
    open.as_object().cloned().unwrap_or_default().into_iter().filter(|(k, v)| !k.is_empty() && link_key_ok(&string(Some(v)))).collect()
}

/// scut-seal.js keyId: a link key's public name (the first 8 bytes of its SHA-256, in hex).
pub fn link_key_id(key: &str) -> String {
    if !link_key_ok(key) {
        return String::new();
    }
    crate::hash::sha256_hex(&crate::crypto::hex_decode(key))[..16].to_string()
}

/// scut-seal.js saveLinkKey: the pair's key kept under the other device's address; one it replaces stays under its
/// own id until 64 keys push the oldest out. Sealed with the locked box while Locked secrets is on.
pub fn save_link_key(b: &Brain, address: &str, key: &str) -> bool {
    let name = link_key_name(address);
    if name.is_empty() || !link_key_ok(key) {
        return false;
    }
    let bx = b.locked_box();
    let data = &b.home.data_dir;
    let mut all = link_keys(data, &bx);
    if let Some(was) = all.shift_remove(&name).map(|v| string(Some(&v))) {
        if link_key_ok(&was) && was != key {
            all.insert(format!("{name}#{}", link_key_id(&was)), json!(was));
        }
    }
    all.insert(name, json!(key));
    while all.len() > MAX_LINK_KEYS {
        let Some(first) = all.keys().next().cloned() else { break };
        all.shift_remove(&first);
    }
    let mut out = Value::Object(all);
    if lock_secrets(&b.cfg()) {
        if !bx.ready() || !secret_box::seal_all(&mut out, &bx, 0) {
            return false;
        }
    }
    crate::saving::save_json(&data.join(LINK_KEYS), &out, 1).is_ok()
}

pub fn get_share(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Sharing brains can only be changed on this replicant matrix itself.");
    }
    let raw = raw_config(b);
    let cfg = with_saved_share(b, &raw);
    let home = || home_ips(b);
    Reply::ok(view_reply(&cfg, &raw, &b.locked_box(), &home))
}

/// POST /api/share-brains: a change from Settings, checked, saved in config.json, and the new view.
pub fn post_share(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Sharing brains can only be changed on this replicant matrix itself.");
    }
    let body = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let raw = raw_config(b);
    let cfg = with_saved_share(b, &raw);
    // The share as saved, each passcode as it sits in config.json (locked words stay locked).
    let cur = get(&raw, "share").cloned().unwrap_or(Value::Null);
    let home_cache = std::cell::OnceCell::new();
    let home = || home_cache.get_or_init(|| home_ips(b)).clone();
    let share = match clean_share_patch(&cfg, &cur, &body, &home) {
        Ok(s) => s,
        Err(e) => return Reply::err(400, &e),
    };
    let bx = b.locked_box();
    let out = match with_share(&raw, &share, lock_secrets(&cfg), &bx) {
        Ok(v) => v,
        Err(e) => return Reply::err(500, &e),
    };
    if let Err(e) = write_config(&b.home.config_file, &out) {
        return Reply::err(500, &format!("config.json couldn't be saved ({e}); nothing was changed."));
    }
    let was_borrowing = is_true(js::at(&cfg, &["share", "borrow", "on"]));
    let now_borrowing = is_true(js::at(&share, &["borrow", "on"]));
    if was_borrowing != now_borrowing {
        let asked: Vec<&str> = body.as_object().map(|o| o.keys().map(String::as_str).filter(|k| *k != "check").collect()).unwrap_or_default();
        let asked = if asked.is_empty() { "no change asked".to_string() } else { asked.join(", ") };
        crate::logbook::log(&cfg, "borrow", &format!("Borrow a brain switched {} (Settings, {asked})", if now_borrowing { "on" } else { "off" }));
    }
    let on = |v: Option<&Value>| if is_true(v) { "on" } else { "off" };
    let borrow_word = if now_borrowing { string(js::at(&share, &["borrow", "when"])) } else { "off".into() };
    crate::logbook::log(
        &cfg,
        "settings",
        &format!(
            "share brains: lend card {}, spread {}, lend {}, borrow {borrow_word}, pass along {}, {} Bob(s)",
            on(get(&share, "lendCard")),
            string(get(&share, "spread")),
            on(get(&share, "lend")),
            on(get(&share, "passAlong")),
            js::at(&share, &["borrow", "bobs"]).and_then(Value::as_array).map_or(0, Vec::len)
        ),
    );
    // The view as Node gives it after saveShare: cfg.share is the share just saved, the door's passcode unchanged.
    let mut after = cfg.clone();
    after["share"] = share;
    Reply::ok(view_reply(&after, &out, &bx, &home))
}

/// link-log.js tailLinkLog: the link log's last lines (both halves, older first), newest last.
pub fn tail_link_log(data_dir: &Path, lines: f64) -> String {
    let file = data_dir.join(LINK_LOG);
    let mut text = String::new();
    for f in [std::path::PathBuf::from(format!("{}.1", file.display())), file] {
        if let Ok(t) = std::fs::read(&f) {
            text.push_str(&String::from_utf8_lossy(&t));
        }
    }
    let text = text.replace("\r\n", "\n");
    let all: Vec<&str> = js::trim(&text).split('\n').filter(|l| !l.is_empty()).collect();
    let n = if lines.is_nan() || lines == 0.0 { 120.0 } else { lines };
    let n = n.min(500.0).max(1.0).trunc() as usize;
    all[all.len().saturating_sub(n)..].join("\n")
}

/// GET /api/share-brains/link-log?lines=N: what the link to a lent card carried (Settings, Live link monitor).
pub fn get_link_log(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("The link log can only be read on this replicant matrix itself.");
    }
    let cfg = with_saved_share(b, &raw_config(b));
    let lines = c.q("lines").map_or(f64::NAN, js::str_number);
    Reply::ok(json!({ "text": tail_link_log(&b.home.data_dir, lines), "live": is_true(js::at(&cfg, &["share", "linkDebug"])) }))
}

/// GET /api/bob-net/carry-out: the devices a chat can be sent to, and whether Receive chats is on here.
pub fn get_carry_out(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Chats can only be sent from this replicant matrix itself.");
    }
    let cfg = with_saved_share(b, &raw_config(b));
    let home = || home_ips(b);
    let bobs: Vec<Value> = listed_bobs(&cfg, &home)
        .iter()
        .map(|x| {
            let mut o = Map::new();
            if let Some(n) = get(x, "name") {
                o.insert("name".into(), n.clone());
            }
            if let Some(a) = get(x, "address") {
                o.insert("address".into(), a.clone());
            }
            Value::Object(o)
        })
        .collect();
    Reply::ok(json!({ "bobs": bobs, "carryIn": is_true(get(&cfg, "carryIn")) }))
}

/// GET /api/lend/powers: what the model this computer's GPU helps run has switched on over there. Nothing while no
/// card is lent.
pub fn get_lend_powers(_: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("this replicant matrix only");
    }
    Reply::ok(json!({ "powers": null, "to": "" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Vec<HomeIp> {
        Vec::new()
    }
    fn lan() -> Vec<HomeIp> {
        vec![HomeIp { address: "192.168.1.10".into(), netmask: "255.255.255.0".into() }]
    }

    #[test]
    fn addresses_are_tailscale_or_this_home_network() {
        assert_eq!(clean_address("100.101.102.103").as_deref(), Some("100.101.102.103:7777"));
        assert_eq!(clean_address(" HTTP://Phone.tail1234.ts.net:8080/ ").as_deref(), Some("phone.tail1234.ts.net:8080"));
        assert_eq!(clean_address("phone.tail1234.ts.net.").as_deref(), Some("phone.tail1234.ts.net:7777"));
        assert_eq!(clean_address("100.63.0.1"), None);
        assert_eq!(clean_address("100.64.0.1:0"), None);
        assert_eq!(clean_address("192.168.1.20"), None);
        assert_eq!(clean_address("-bad.ts.net"), None);
        assert_eq!(clean_home_address("192.168.1.20", &lan()).as_deref(), Some("192.168.1.20:7777"));
        assert_eq!(clean_home_address("192.168.001.020:80", &lan()).as_deref(), Some("192.168.1.20:80"));
        assert_eq!(clean_home_address("192.168.1.10", &lan()), None, "that is this computer");
        assert_eq!(clean_home_address("192.168.2.20", &lan()), None, "another network");
        assert_eq!(clean_home_address("8.8.8.8", &lan()), None);
        let on = json!({});
        let off = json!({ "remote": { "homeNet": false, "homeNetChosen": true } });
        assert_eq!(clean_bob_address(&on, "192.168.1.20", &lan).as_deref(), Some("192.168.1.20:7777"));
        assert_eq!(clean_bob_address(&off, "192.168.1.20", &lan), None);
        assert!(bad_address(&off).contains("Tailscale"));
    }

    #[test]
    fn home_networks_read_from_each_systems_tool() {
        let linux = "1: lo    inet 127.0.0.1/8 scope host lo\n2: eth0    inet 192.168.1.10/24 brd 192.168.1.255 scope global eth0\n3: tailscale0    inet 100.90.1.2/32 scope global tailscale0";
        assert_eq!(parse_home_ips(linux), lan());
        let mac = "en0: flags=8863\n\tinet 10.0.0.5 netmask 0xffff0000 broadcast 10.0.255.255";
        assert_eq!(parse_home_ips(mac), vec![HomeIp { address: "10.0.0.5".into(), netmask: "255.255.0.0".into() }]);
        let win = "127.0.0.1/8\r\n172.20.3.4/20\r\n";
        assert_eq!(parse_home_ips(win), vec![HomeIp { address: "172.20.3.4".into(), netmask: "255.255.240.0".into() }]);
    }

    #[test]
    fn the_view_never_shows_a_passcode() {
        let cfg = json!({ "remote": { "enabled": true }, "share": { "lend": true, "spread": "big", "scutMbps": 300, "borrow": { "on": true, "when": "nope", "bobs": [{ "name": "Den", "address": "100.64.0.2:7777", "passcode": "x" }, { "address": "100.64.0.3:7777" }] } } });
        let v = share_view(&cfg, "secret1", &|x| if x["name"] == "Den" { "abcdef".into() } else { String::new() });
        assert_eq!(v["borrow"]["bobs"], json!([{ "name": "Den", "address": "100.64.0.2:7777", "passcodeSet": true }, { "address": "100.64.0.3:7777", "passcodeSet": false }]));
        assert_eq!(v["borrow"]["when"], "gaming");
        assert_eq!((v["mode"].as_str(), v["scutMbps"].as_i64(), v["doorOpen"].as_bool()), (Some("bigger"), Some(300), Some(true)));
        assert!(!v.to_string().contains("abcdef"));
        let v = share_view(&json!({}), "", &|_| String::new());
        assert_eq!((v["scutMbps"].as_str(), v["homeNet"].as_bool(), v["scutSeal"].as_bool()), (Some("auto"), Some(true), Some(true)));
        assert_eq!(v["borrow"]["pick"], json!({ "rules": ["leastBusy"], "homeOnly": false, "computersOnly": false, "maxQueue": 0, "first": {} }));
    }

    #[test]
    fn job_picks_keep_known_rules_once() {
        let bobs = [json!({ "address": "100.64.0.2:7777" })];
        let p = clean_job_pick(Some(&json!({ "rules": ["fastest", "nope", "fastest", "closest"], "maxQueue": "2", "first": { "web": "100.64.0.2:7777", "video": "100.64.0.9:7777" } })), &bobs);
        assert_eq!(p, json!({ "rules": ["fastest", "closest"], "homeOnly": false, "computersOnly": false, "maxQueue": 2, "first": { "web": "100.64.0.2:7777" } }));
        assert!(is_default_pick(None) && is_default_pick(Some(&json!({ "maxQueue": 4 }))));
        assert!(!is_default_pick(Some(&json!({ "rules": [] }))));
    }

    #[test]
    fn patches_are_checked_as_bob_checks_them() {
        let cfg = json!({});
        let cur = json!({ "borrow": { "bobs": [{ "name": "Den", "address": "100.64.0.2:7777", "passcode": "bobsecret1:AAAA" }] } });
        // Switches, then a new device with its passcode.
        let s = clean_share_patch(&cfg, &cur, &json!({ "lend": true, "when": "busy", "addBob": { "name": " Office<> ", "address": "100.64.0.3", "passcode": " abcdefg " } }), &none).unwrap();
        assert_eq!(s["lend"], true);
        assert_eq!(s["borrow"]["when"], "busy");
        assert_eq!(s["borrow"]["bobs"][1], json!({ "name": "Office", "address": "100.64.0.3:7777", "passcode": "abcdefg" }));
        // The same device again with no passcode keeps the locked one.
        let s = clean_share_patch(&cfg, &cur, &json!({ "addBob": { "name": "Den 2", "address": "100.64.0.2" } }), &none).unwrap();
        assert_eq!(s["borrow"]["bobs"], json!([{ "name": "Den 2", "address": "100.64.0.2:7777", "passcode": "bobsecret1:AAAA" }]));
        // Paired again at home: one entry with both roads.
        let s = clean_share_patch(&cfg, &cur, &json!({ "addBob": { "address": "192.168.1.20", "passcode": "123456" } }), &lan).unwrap();
        assert_eq!(s["borrow"]["bobs"], json!([{ "name": "Den", "address": "100.64.0.2:7777", "passcode": "bobsecret1:AAAA" }, { "name": "192", "address": "192.168.1.20:7777", "passcode": "123456" }]));
        // Refusals.
        let e = |b: Value, c: &Value| clean_share_patch(&cfg, c, &b, &none).unwrap_err();
        assert_eq!(e(json!({ "addBob": { "address": "100.64.0.9", "passcode": "123" } }), &cur), "Type that Bob's passcode (at least 6 characters).");
        assert_eq!(e(json!({ "addBob": { "address": "8.8.8.8", "passcode": "123456" } }), &cur), bad_address(&cfg));
        assert_eq!(e(json!({ "borrow": true }), &json!({})), "Add one of your other Bobs first.");
        assert_eq!(e(json!({ "mode": "bigger" }), &json!({})), "Bigger Bobs needs another Bob to pool with. Add one of your other Bobs first.");
        assert_eq!(e(json!({ "scutMbps": 7 }), &cur), "Pick a speed cap for SCUT.");
        assert_eq!(e(json!({ "when": "never" }), &cur), "Pick when to borrow.");
        // Mode, speed cap, remove, order and the task pick.
        let s = clean_share_patch(&cfg, &cur, &json!({ "mode": "bigger", "scutMbps": "1000" }), &none).unwrap();
        assert_eq!((s["lendCard"].as_bool(), s["spread"].as_str(), s["scutMbps"].as_i64(), s["scutMbpsChosen"].as_bool()), (Some(true), Some("toobig"), Some(1000), Some(true)));
        let two = json!({ "borrow": { "bobs": [{ "address": "100.64.0.2:7777" }, { "address": "100.64.0.3:7777" }] } });
        let s = clean_share_patch(&cfg, &two, &json!({ "order": ["100.64.0.3", "100.64.0.2"] }), &none).unwrap();
        assert_eq!(s["borrow"]["bobs"][0]["address"], "100.64.0.3:7777");
        let s = clean_share_patch(&cfg, &two, &json!({ "removeBob": "100.64.0.2" }), &none).unwrap();
        assert_eq!(s["borrow"]["bobs"], json!([{ "address": "100.64.0.3:7777" }]));
        let s = clean_share_patch(&cfg, &two, &json!({ "jobPick": { "rules": ["fastest"] } }), &none).unwrap();
        assert_eq!(s["borrow"]["pick"]["rules"], json!(["fastest"]));
        let s = clean_share_patch(&cfg, &s, &json!({ "jobPick": { "rules": ["leastBusy"] } }), &none).unwrap();
        assert!(s["borrow"].get("pick").is_none(), "the default pick is not kept");
    }

    #[test]
    fn a_new_passcode_is_locked_before_it_is_written() {
        let raw = json!({ "port": 7777, "remote": { "passcode": "bobsecret1:OLD" } });
        let share = json!({ "borrow": { "bobs": [{ "address": "100.64.0.3:7777", "passcode": "abcdefg" }] } });
        let bx = LockedBox::with_key([7; 32], "test");
        let out = with_share(&raw, &share, true, &bx).unwrap();
        let p = out["share"]["borrow"]["bobs"][0]["passcode"].as_str().unwrap();
        assert!(secret_box::is_locked(p) && bx.open(p) == "abcdefg");
        assert_eq!(out["remote"]["passcode"], "bobsecret1:OLD", "a locked one stays as it was");
        let stuck = LockedBox::closed("test", true);
        assert!(with_share(&raw, &share, true, &stuck).is_err(), "never written in plain words");
        assert_eq!(with_share(&raw, &share, false, &stuck).unwrap()["share"]["borrow"]["bobs"][0]["passcode"], "abcdefg");
    }

    #[test]
    fn the_link_log_tail_reads_both_halves() {
        let dir = std::env::temp_dir().join(format!("ls-mesh-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bob-net-link.log.1"), "a\r\nb\n").unwrap();
        std::fs::write(dir.join("bob-net-link.log"), "c\n\nd\n").unwrap();
        assert_eq!(tail_link_log(&dir, f64::NAN), "a\nb\nc\nd");
        assert_eq!(tail_link_log(&dir, 2.0), "c\nd");
        assert_eq!(tail_link_log(&dir, -4.0), "d");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(tail_link_log(&dir, 5.0), "");
    }
}
