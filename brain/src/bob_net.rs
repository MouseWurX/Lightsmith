// Bob-Net's reads (server.js, share-brains.js, link-log.js, carry.js, glance.js, bob-net-pair.js, share-card.js).
//
// Groups: "bob-net" answers from files alone (the link log, the Bobs a chat can be carried to), so it can switch on
// now. "bob-net-live" is cut-over: the other Bobs' last hellos (brain.lenders.state), the introductions this Bob made,
// the pairings under way and the card lent right now are Node's memory, and Rust holds none of them (it never says
// hello to another Bob, pairs or lends). It answers as a Node that has done none of that since it started, and 501
// where the answer needs another computer or this one's network: Settings' Bob-Net page while other Bobs are listed,
// a lent card's powers while Lend my GPU is on, and the phone's glance while Share status with my phone is on.

use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;

/// link-log.js LINK_LOG: the link log's file in the data folder (with one older part, ".1").
pub const LINK_LOG: &str = "bob-net-link.log";

/// link-log.js tailLinkLog: the last `lines` lines of the link log, newest last, '' when there is none yet. The older
/// part comes first; lines are cut to between 1 and 500 (120 when the number isn't one), as `slice(-n)` cuts them.
pub fn tail_link_log(cfg: &Value, lines: f64) -> String {
    let data = js::string_or_empty(get(cfg, "dataDir"));
    if data.is_empty() {
        return String::new();
    }
    let file = Path::new(&data).join(LINK_LOG);
    let mut text = String::new();
    for f in [js::ps(&file) + ".1", js::ps(&file)] {
        if let Ok(b) = std::fs::read(&f) {
            text.push_str(&String::from_utf8_lossy(&b));
        }
    }
    let text = text.replace("\r\n", "\n");
    let all: Vec<&str> = js::trim(&text).split('\n').filter(|l| !l.is_empty()).collect();
    let n = if lines.is_nan() || lines == 0.0 { 120.0 } else { lines };
    // slice(-n) takes the integer part of n, which is at least 1 here.
    let n = n.clamp(1.0, 500.0).trunc() as usize;
    all[all.len().saturating_sub(n)..].join("\n")
}

/// GET /api/share-brains/link-log: "Link log" in Settings. This computer only.
pub fn get_link_log(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The link log can only be read on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    // Number(url.searchParams.get('lines')) || 120: a missing one is Number(null), 0.
    let asked = c.q("lines").map_or(0.0, js::str_number);
    let lines = if asked.is_nan() || asked == 0.0 { 120.0 } else { asked };
    Reply::ok(json!({ "text": tail_link_log(&cfg, lines), "live": js::is_true(js::at(&cfg, &["share", "linkDebug"])) }))
}

// ---------------------------------------------------------------- addresses (share-brains.js, share-card.js)

/// phone-access.js isTailscaleIp: 100.64.0.0 to 100.127.255.255.
pub fn is_tailscale_ip(a: &str) -> bool {
    let p: Vec<&str> = a.split('.').collect();
    let n = |s: &str| if (1..=3).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit()) { s.parse::<u32>().ok() } else { None };
    p.len() == 4 && p[0] == "100" && matches!((n(p[1]), n(p[2]), n(p[3])), (Some(x), Some(y), Some(z)) if (64..=127).contains(&x) && y <= 255 && z <= 255)
}

/// share-brains.js TS_NAME: a Tailscale machine name, "name.something.ts.net".
fn ts_name(s: &str) -> bool {
    let Some(head) = s.strip_suffix(".ts.net") else { return false };
    let label = |l: &str| {
        let b = l.as_bytes();
        !b.is_empty() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') && b[0] != b'-' && b[b.len() - 1] != b'-'
    };
    head.split('.').all(label)
}

/// `.replace(/^https?:\/\//, '')`.
fn strip_scheme(s: &str) -> &str {
    s.strip_prefix("http://").or_else(|| s.strip_prefix("https://")).unwrap_or(s)
}

/// Whether `s` ends in ":" and one to five digits (`/:\d{1,5}$/`).
fn has_port(s: &str) -> bool {
    let Some(i) = s.rfind(':') else { return false };
    let d = &s[i + 1..];
    (1..=5).contains(&d.len()) && d.bytes().all(|c| c.is_ascii_digit())
}

/// share-brains.js cleanAddress: a Tailscale address with its port ("100.101.102.103:7777"), or None.
pub fn clean_address(a: &str) -> Option<String> {
    let low = js::trim(a).to_lowercase();
    let s = strip_scheme(&low).trim_end_matches('/');
    let s = s.strip_suffix('.').unwrap_or(s);
    let s = if has_port(s) { s.to_string() } else { format!("{s}:7777") };
    let i = s.rfind(':').unwrap_or(0);
    let name = &s[..i];
    let name = name.strip_suffix('.').unwrap_or(name);
    let port = js::str_number(&s[i + 1..]);
    if !(1.0..=65535.0).contains(&port) {
        return None;
    }
    (is_tailscale_ip(name) || (js::len16(name) <= 253 && ts_name(name))).then(|| format!("{name}:{}", js::num_text(port)))
}

/// share-card.js quad: the four numbers of a dotted address, each 255 or less.
fn quad(a: &str) -> Option<[u32; 4]> {
    let p: Vec<&str> = a.split('.').collect();
    if p.len() != 4 {
        return None;
    }
    let mut q = [0u32; 4];
    for (i, s) in p.iter().enumerate() {
        if !(1..=3).contains(&s.len()) || !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        q[i] = s.parse().ok().filter(|n| *n <= 255)?;
    }
    Some(q)
}

/// share-card.js isHomeIp: 10.x, 172.16-31.x, 192.168.x or 169.254.x (an "::ffff:" prefix dropped).
pub fn is_home_ip(a: &str) -> bool {
    let a = if a.len() >= 7 && a[..7].eq_ignore_ascii_case("::ffff:") { &a[7..] } else { a };
    quad(a).is_some_and(|q| q[0] == 10 || (q[0] == 172 && (16..=31).contains(&q[1])) || (q[0] == 192 && q[1] == 168) || (q[0] == 169 && q[1] == 254))
}

/// phone-access.js homeNetOn (share-brains.js homeOn): Home network access is on unless switched off by a choice.
pub fn home_on(cfg: &Value) -> bool {
    let r = get(cfg, "remote");
    let at = |k: &str| r.and_then(|r| get(r, k));
    at("homeNet") != Some(&Value::Bool(false)) || at("homeNetChosen") != Some(&Value::Bool(true))
}

/// What share-brains.js cleanBobAddress says of an address: Some(true) a Bob's address, Some(false) not one, None
/// when only this computer's own home networks can tell (a home address while Home network access is on, which
/// cleanHomeAddress checks against os.networkInterfaces, never read here).
pub fn bob_address_ok(cfg: &Value, a: &str) -> Option<bool> {
    if clean_address(a).is_some() {
        return Some(true);
    }
    if !home_on(cfg) {
        return Some(false);
    }
    let low = js::trim(a).to_lowercase();
    let s = strip_scheme(&low).trim_end_matches('/');
    let s = if has_port(s) { s.to_string() } else { format!("{s}:7777") };
    let (ip, port) = s.rsplit_once(':').unwrap_or((&s, ""));
    if quad(ip).is_some() && is_home_ip(ip) && (1.0..=65535.0).contains(&js::str_number(port)) {
        None
    } else {
        Some(false)
    }
}

/// share-brains.js Lenders.bobs: the Bobs listed under Borrow a brain whose addresses Bob can use, as they're saved.
/// Err(why) when Node's answer can't be given here: a list that isn't one, or an entry with no fields (Node throws on
/// both), or a home address (this computer's networks decide it).
pub fn listed_bobs(cfg: &Value) -> Result<Vec<Value>, &'static str> {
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
        let a = get(x, "address");
        let text = if truthy(a) { js::string(a) } else { String::new() };
        match bob_address_ok(cfg, &text) {
            Some(true) => out.push(x.clone()),
            Some(false) => {}
            None => return Err("not ported: a Bob at a home-network address (this computer's own networks decide whether it is one)"),
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- Carry on on another Bob (carry.js)

/// GET /api/bob-net/carry-out: the Bobs a chat can be sent to, and whether this Bob accepts chats. This computer only.
pub fn get_carry_out(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Chats can only be sent from this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let bobs = match listed_bobs(&cfg) {
        Ok(l) => l,
        Err(why) => return Reply::err(501, why),
    };
    let bobs: Vec<Value> = bobs
        .iter()
        .map(|x| {
            let mut o = Map::new();
            for k in ["name", "address"] {
                if let Some(v) = get(x, k) {
                    o.insert(k.into(), v.clone());
                }
            }
            Value::Object(o)
        })
        .collect();
    Reply::ok(json!({ "bobs": bobs, "carryIn": js::is_true(get(&cfg, "carryIn")) }))
}

// ---------------------------------------------------------------- Settings' Bob-Net page (share-brains.js shareView)

const WHEN: &[&str] = &["gaming", "busy", "always"];
const SCUT_MBPS: &[f64] = &[50.0, 100.0, 300.0, 400.0, 1000.0];
const SCUT_AUTO: f64 = 400.0;
const SCUT_OLD_AUTO: f64 = 100.0;
const JOB_RULES: &[&str] = &["leastBusy", "fastest", "biggest", "closest", "computers"];
const JOB_KINDS: &[&str] = &["pictures", "video", "music", "sfx", "model3d", "web", "think", "room"];
const JOB_MAX_QUEUE: &[f64] = &[0.0, 1.0, 2.0, 3.0, 5.0];

/// job-pick.js cleanJobPick, for a Bob-Net list with no Bobs on it (so every first pick that is text stays).
fn clean_job_pick(p: Option<&Value>) -> Value {
    let empty = json!({});
    let x = p.filter(|v| v.is_object()).unwrap_or(&empty);
    let rules: Vec<String> = match get(x, "rules").and_then(Value::as_array) {
        Some(a) => {
            let mut seen: Vec<String> = vec![];
            for r in a.iter().map(|r| js::string(Some(r))).filter(|r| JOB_RULES.contains(&r.as_str())) {
                if !seen.contains(&r) {
                    seen.push(r);
                }
            }
            seen
        }
        None => vec!["leastBusy".into()],
    };
    let mut first = Map::new();
    if let Some(f) = get(x, "first").filter(|f| f.is_object()) {
        for k in JOB_KINDS {
            if let Some(Value::String(a)) = get(f, k) {
                first.insert((*k).into(), json!(js::slice(a, 120)));
            }
        }
    }
    let mq = js::number(get(x, "maxQueue"));
    json!({
        "rules": rules,
        "homeOnly": js::is_true(get(x, "homeOnly")),
        "computersOnly": js::is_true(get(x, "computersOnly")),
        "maxQueue": if JOB_MAX_QUEUE.contains(&mq) { js::num(mq) } else { json!(0) },
        "first": first,
    })
}

/// The phone door's passcode as config.json holds it, opened (Lightsmith's settings leave secrets out).
fn door_passcode(b: &Brain, cfg: &Value) -> String {
    let raw = js::read_json(Path::new(&js::string_or_empty(get(cfg, "configFile")))).unwrap_or(Value::Null);
    let p = js::at(&raw, &["remote", "passcode"]);
    match p {
        Some(Value::String(s)) if !s.is_empty() => b.locked_box().open(s),
        x if truthy(x) => js::string(x),
        _ => String::new(),
    }
}

/// share-brains.js shareView for a Bob-Net list with no Bobs on it.
pub fn share_view(cfg: &Value, passcode: &str) -> Value {
    let empty = json!({});
    let s = get(cfg, "share").filter(|s| truthy(Some(s))).unwrap_or(&empty);
    let bw = get(s, "borrow").filter(|b| truthy(Some(b))).unwrap_or(&empty);
    let t = |v: &Value, k: &str| js::is_true(get(v, k));
    let spread = js::str_in(get(s, "spread"), &["toobig", "big"]);
    let mbps = js::number(get(s, "scutMbps"));
    let chosen = t(s, "scutMbpsChosen") || (SCUT_MBPS.contains(&mbps) && mbps != SCUT_AUTO && mbps != SCUT_OLD_AUTO);
    let w = get(s, "wifiWas");
    let wifi_was = w.is_some_and(|w| truthy(Some(w)) && (w.is_object() || w.is_array()) && truthy(get(w, "adapter")) && truthy(get(w, "setting")));
    let remote = get(cfg, "remote");
    let door_open = remote.is_some_and(|r| truthy(get(r, "enabled"))) && js::len16(passcode) >= 6;
    json!({
        "lend": t(s, "lend"),
        "takeJobs": t(s, "takeJobs"),
        "passAlong": t(s, "passAlong"),
        "lendCard": t(s, "lendCard"),
        "lendFreesOwn": t(s, "lendFreesOwn"),
        "lendChecks": t(s, "lendChecks"),
        "cardsEverywhere": t(s, "cardsEverywhere"),
        "spread": spread.unwrap_or("off"),
        "homeNet": js::not_false(get(s, "homeNet")),
        "scut": t(s, "scut"),
        "scutMbps": if chosen { js::num(mbps) } else { json!("auto") },
        "scutSeal": js::not_false(get(s, "scutSeal")),
        "wifiWas": wifi_was,
        "linkDebug": t(s, "linkDebug"),
        "mode": if t(s, "lendCard") || spread.is_some() { "bigger" } else { "more" },
        "doorOpen": door_open,
        "borrow": {
            "on": t(bw, "on"),
            "jobs": t(bw, "jobs"),
            "checks": t(bw, "checks"),
            "when": js::str_in(get(bw, "when"), WHEN).unwrap_or("gaming"),
            "bobs": [],
            "pick": clean_job_pick(get(bw, "pick")),
        },
    })
}

/// GET /api/share-brains: Settings' Bob-Net page. This computer only. The other Bobs' status (lenderStatus) is their
/// last hello, Node's memory; with Bobs listed it answers 501, as Rust says hello to none of them.
pub fn get_share_brains(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Sharing brains can only be changed on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let listed = js::at(&cfg, &["share", "borrow", "bobs"]);
    if truthy(listed) && listed.and_then(Value::as_array).is_none_or(|a| !a.is_empty()) {
        return Reply::err(501, "not ported yet: Bob-Net with other Bobs listed (their status is their last hello, which Node keeps)");
    }
    let mut v = share_view(&cfg, &door_passcode(b, &cfg));
    v["lenders"] = json!([]);
    v["introductions"] = json!([]);
    Reply::ok(v)
}

/// GET /api/lend/powers: what the brain this card helps run has on over there. This computer only. Nothing is lent
/// while Lend my GPU is off; with it on, the borrower is Node's memory (501).
pub fn get_lend_powers(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "this replicant matrix only");
    }
    if js::is_true(js::at(&b.cfg(), &["share", "lendCard"])) {
        return Reply::err(501, "not ported yet: a lent graphics card (Lend my GPU is on)");
    }
    Reply::ok(json!({ "powers": null, "to": "" }))
}

/// GET /api/bob-net/pair: the pairings this Bob started, by address. This computer only. Rust starts none.
pub fn get_pair(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Pairing can only be done on this replicant matrix itself.");
    }
    Reply::ok(json!({ "pairing": {} }))
}

/// glance.js GLANCE_OFF.
pub const GLANCE_OFF: &str = "This Bob isn't sharing how he's doing. On that replicant matrix: Settings, Bob-Net, Share status with my phone.";

/// GET /api/bob-net/glance: how this Bob is doing, for the phone. 409 while Share status with my phone is off; with it
/// on, the answer needs the engine, the graphics card and the chat desk's state (501).
pub fn get_glance(b: &Brain, _c: &Call) -> Reply {
    if !js::is_true(get(&b.cfg(), "phoneGlance")) {
        return Reply::json(409, json!({ "error": GLANCE_OFF, "off": true }));
    }
    Reply::err(501, "not ported yet: the phone's glance (the engine, the card and the chat's state)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_as_bob_net_reads_them() {
        assert_eq!(clean_address(" HTTP://100.101.102.103:7777/ ").as_deref(), Some("100.101.102.103:7777"));
        assert_eq!(clean_address("phone.tail1234.ts.net.").as_deref(), Some("phone.tail1234.ts.net:7777"));
        assert_eq!(clean_address("100.64.0.1:0"), None);
        assert_eq!(clean_address("100.64.0.1:99999"), None);
        assert_eq!(clean_address("100.63.0.1"), None);
        assert_eq!(clean_address("-a.ts.net"), None);
        assert_eq!(clean_address(""), None);
        let on = json!({});
        let off = json!({ "remote": { "homeNet": false, "homeNetChosen": true } });
        assert_eq!(bob_address_ok(&on, "192.168.1.5:7777"), None, "a home address needs this computer's networks");
        assert_eq!(bob_address_ok(&off, "192.168.1.5:7777"), Some(false));
        assert_eq!(bob_address_ok(&on, "8.8.8.8:7777"), Some(false));
        assert_eq!(bob_address_ok(&on, "100.64.0.9"), Some(true));
        assert!(home_on(&json!({ "remote": { "homeNet": false } })), "off only when switched off by a choice");
        assert_eq!(listed_bobs(&json!({ "share": { "borrow": { "bobs": [{ "address": "10.0.0.2" }] } } })).map(|l| l.len()), Err("not ported: a Bob at a home-network address (this computer's own networks decide whether it is one)"));
        assert!(listed_bobs(&json!({ "share": { "borrow": { "bobs": [null] } } })).is_err());
        assert!(listed_bobs(&json!({ "share": { "borrow": { "bobs": { "a": 1 } } } })).is_err());
    }

    #[test]
    fn the_link_log_keeps_its_last_lines() {
        let dir = std::env::temp_dir().join(format!("ls-linklog-{}-{}", std::process::id(), js::now_ms() as u64));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{LINK_LOG}.1")), "one\r\ntwo\n").unwrap();
        std::fs::write(dir.join(LINK_LOG), "\nthree\n\nfour\n").unwrap();
        let cfg = json!({ "dataDir": js::ps(&dir) });
        assert_eq!(tail_link_log(&cfg, 120.0), "one\ntwo\nthree\nfour");
        assert_eq!(tail_link_log(&cfg, 2.7), "three\nfour");
        assert_eq!(tail_link_log(&cfg, -4.0), "four");
        assert_eq!(tail_link_log(&json!({}), 5.0), "");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
