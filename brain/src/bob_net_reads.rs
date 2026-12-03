// Bob-Net's network reads: Check links (links.js), Check Wi-Fi (wifi-tune.js wifiView), Find and the pairings
// (bob-net-pair.js), your Tailscale devices for the phone, and the hello another Bob asks for (share-brains.js
// helloFor). Group "bob-net-net", cut-over: the hellos and the links read are Node's memory. This computer's
// networks are read through Machine (its cards, /sys on Linux) and Outside (powershell, netsh, networksetup,
// tailscale), so tests pass fakes.

use crate::js::{self, get, truthy};
use crate::lenders::{self, door_open, net_cfg, passcode_of};
use crate::net_here::{self, Nic};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::time::Duration;

/// links.js LinksCache: what this computer's links were when last read, kept five minutes.
#[derive(Default)]
pub struct LinksMem {
    pub links: Option<Value>,
    pub at: f64,
}

const LINKS_KEEP_MS: f64 = 5.0 * 60000.0;
const KINDS: &[&str] = &["usb4", "cable", "usbnet", "wifi"];

fn mbps(x: f64) -> f64 {
    if x.is_finite() && x > 0.0 && x < 1e6 {
        x.round()
    } else {
        0.0
    }
}

fn links_done(os: &str, list: Vec<Value>, usb4: bool) -> Value {
    let any = |k: &str| list.iter().any(|l| l["kind"] == json!(k));
    json!({ "os": os, "usb4": usb4 || any("usb4"), "port": any("cable"), "dongle": any("usbnet"), "wifi": any("wifi"), "list": list })
}

fn re_any(text: &str, words: &[&str]) -> bool {
    let t = text.to_lowercase();
    words.iter().any(|w| t.contains(w))
}

/// Whole-word test, as a regex's \b does for plain words.
fn word_in(text: &str, w: &str) -> bool {
    let t = text.to_lowercase();
    let b = t.as_bytes();
    let mut from = 0;
    while let Some(i) = t[from..].find(w) {
        let s = from + i;
        let e = s + w.len();
        let left = s == 0 || !(b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_');
        let right = e >= b.len() || !(b[e].is_ascii_alphanumeric() || b[e] == b'_');
        if left && right {
            return true;
        }
        from = s + 1;
    }
    false
}

/// links.js kindOfAdapter: one Windows adapter's kind, or '' for anything that isn't a real link.
pub fn kind_of_adapter(desc: &str, name: &str, medium: f64, kind: &str) -> &'static str {
    let d = format!("{desc} {name}");
    let dl = d.to_lowercase();
    if (dl.contains("usb4") && dl[dl.find("usb4").unwrap_or(0)..].contains("p2p")) || (dl.contains("thunderbolt") && dl[dl.find("thunderbolt").unwrap_or(0)..].contains("network")) {
        return "usb4";
    }
    let skip = re_any(&d, &["virtual", "hyper-v", "vethernet", "tailscale", "wireguard", "vpn", "tap-", "loopback", "bluetooth", "wi-fi direct", "wsl", "vmware", "miniport", "teredo", "host-only", "docker", "bridge adapter"]) || word_in(&d, "tap");
    if skip {
        return "";
    }
    let td = format!("{kind} {desc}");
    if medium == 9.0 || re_any(&td, &["802.11", "wireless"]) || word_in(&d, "wifi") || word_in(&d, "wi-fi") {
        return "wifi";
    }
    if word_in(desc, "usb") && (medium == 14.0 || re_any(&td, &["802.3", "ethernet", "gbe", "gigabit", "lan"])) {
        return "usbnet";
    }
    if medium == 14.0 || re_any(kind, &["802.3"]) || re_any(desc, &["ethernet", "gbe", "gigabit", "2.5g"]) || word_in(desc, "lan") {
        return "cable";
    }
    ""
}

const WIN_LINKS: &str = "$a = @(Get-NetAdapter -ErrorAction SilentlyContinue | ForEach-Object { @{ name = [string]$_.Name; desc = [string]$_.InterfaceDescription; up = ($_.Status -eq 'Up'); bps = [double]$_.Speed; medium = [int]$_.NdisPhysicalMedium; type = [string]$_.PhysicalMediaType } }); $u = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -match 'USB4|Thunderbolt' } | Select-Object -First 4 | ForEach-Object { [string]$_.FriendlyName }); @{ adapters = $a; usb4 = $u } | ConvertTo-Json -Depth 4 -Compress";

fn list_of(v: Option<&Value>) -> Vec<Value> {
    js::concat_list(v)
}

/// links.js readLinks: what this computer has. Never fails; what can't be read is left out.
pub fn read_links(b: &Brain) -> Value {
    let os = b.machine.os();
    match os {
        "win" => {
            let out = b.outside.run("powershell.exe", &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), WIN_LINKS.into()], Duration::from_secs(30)).unwrap_or_default();
            let t = out.trim();
            let j: Value = match serde_json::from_str(if t.is_empty() { "{}" } else { t }) {
                Ok(j) => j,
                Err(_) => return links_done("win", vec![], false),
            };
            let list: Vec<Value> = list_of(get(&j, "adapters"))
                .iter()
                .map(|a| {
                    let s = |k: &str| match get(a, k) {
                        None | Some(Value::Null) => String::new(),
                        x => js::string(x),
                    };
                    let up = get(a, "up") == Some(&json!(true));
                    let kind = kind_of_adapter(&s("desc"), &s("name"), js::number(get(a, "medium")), &s("type"));
                    json!({ "kind": kind, "name": js::slice(&s("name"), 80), "up": up, "mbps": if up { js::num(mbps(js::number(get(a, "bps")) / 1e6)) } else { json!(0) } })
                })
                .filter(|l| l["kind"] != json!(""))
                .collect();
            let usb4 = !list_of(get(&j, "usb4")).is_empty();
            links_done("win", list, usb4)
        }
        "linux" => {
            let sys = (b.machine.sys_net)();
            let mut list = vec![];
            for l in sys.links.iter() {
                if l.name == "lo" || !l.device {
                    continue;
                }
                let kind = if l.name.starts_with("thunderbolt") || l.subsystem.ends_with("thunderbolt") {
                    "usb4"
                } else if l.wireless || l.name.starts_with("wl") {
                    "wifi"
                } else if l.subsystem.ends_with("usb") {
                    "usbnet"
                } else {
                    "cable"
                };
                let up = l.operstate.trim() == "up";
                let sp = mbps(l.speed.trim().parse::<f64>().unwrap_or(f64::NAN));
                list.push(json!({ "kind": kind, "name": l.name, "up": up, "mbps": if up { js::num(sp) } else { json!(0) } }));
            }
            links_done("linux", list, sys.thunderbolt)
        }
        "mac" => {
            let out = b.outside.run("networksetup", &["-listallhardwareports".into()], Duration::from_secs(30)).unwrap_or_default();
            let nics = (b.machine.nics)();
            let live = |dev: &str| nics.iter().any(|n| n.name == dev && !n.internal);
            let mut list = vec![];
            let mut tb = false;
            let text = out.replace("\r\n", "\n");
            let mut blocks: Vec<String> = vec![];
            let mut cur = String::new();
            for line in text.split('\n') {
                if line.trim().is_empty() {
                    blocks.push(std::mem::take(&mut cur));
                } else {
                    cur.push_str(line);
                    cur.push('\n');
                }
            }
            blocks.push(cur);
            for bl in blocks {
                let field = |label: &str| bl.lines().find_map(|l| l.find(label).map(|i| l[i + label.len()..].trim().to_string())).unwrap_or_default();
                let port = field("Hardware Port:");
                let dev = field("Device:").split_whitespace().next().unwrap_or("").to_string();
                if port.is_empty() || dev.is_empty() {
                    continue;
                }
                let pl = port.to_lowercase();
                if pl.contains("thunderbolt") {
                    tb = true;
                }
                let kind = if pl.contains("thunderbolt bridge") {
                    "usb4"
                } else if pl.contains("wi-fi") || pl.contains("wifi") || pl.contains("airport") {
                    "wifi"
                } else if pl.contains("usb") && (pl.contains("lan") || pl.contains("ethernet")) {
                    "usbnet"
                } else if pl.contains("ethernet") || word_in(&port, "lan") {
                    "cable"
                } else {
                    ""
                };
                if !kind.is_empty() {
                    list.push(json!({ "kind": kind, "name": dev, "up": live(&dev), "mbps": 0 }));
                }
            }
            links_done("mac", list, tb)
        }
        other => links_done(other, vec![], false),
    }
}

/// LinksCache.fresh: read now and keep.
pub fn links_fresh(b: &Brain) -> Value {
    let l = read_links(b);
    let mut m = b.net.links.lock().unwrap_or_else(|e| e.into_inner());
    m.links = Some(l.clone());
    m.at = js::now_ms();
    l
}

/// LinksCache.peek: what was read last (read again in the background when older than five minutes).
pub fn links_peek(b: &Brain) -> Option<Value> {
    let (have, old) = {
        let m = b.net.links.lock().unwrap_or_else(|e| e.into_inner());
        (m.links.clone(), js::now_ms() - m.at > LINKS_KEEP_MS)
    };
    if old {
        let twin = b.twin();
        let _ = std::thread::Builder::new().name("bob-net-links".into()).spawn(move || {
            links_fresh(&twin);
        });
    }
    have
}

/// links.js linksHello: which kinds of link this Bob could use, nothing that names the computer or its network.
pub fn links_hello(l: Option<&Value>) -> Option<Value> {
    let l = l.filter(|l| l.get("list").is_some_and(Value::is_array))?;
    Some(json!({ "usb4": l["usb4"] == json!(true), "port": l["port"] == json!(true), "dongle": l["dongle"] == json!(true), "wifi": l["wifi"] == json!(true) }))
}

/// links.js kindOfAddress: which of this computer's links one of its own addresses sits on.
fn kind_of_address(address: &str, links: &Value, nics: &[Nic]) -> String {
    match nics.iter().find(|n| n.address == address) {
        Some(n) => links["list"].as_array().and_then(|l| l.iter().find(|x| x["name"] == json!(n.name))).map(|x| js::string_or_empty(x.get("kind"))).unwrap_or_default(),
        None => String::new(),
    }
}

fn machine_word(os: &str) -> &'static str {
    match os {
        "mac" => "Mac",
        "linux" => "computer",
        _ => "PC",
    }
}

fn link_word(k: &str) -> &'static str {
    match k {
        "usb4" => "a USB4 cable",
        "cable" => "a network cable",
        "usbnet" => "a network cable (USB dongle)",
        "wifi" => "Wi-Fi",
        _ => "the home network",
    }
}

fn ms1(x: f64) -> String {
    if x < 10.0 {
        crate::everyday::to_fixed(x, 1)
    } else {
        js::num_text(x.round())
    }
}

fn wired(k: &str) -> bool {
    matches!(k, "usb4" | "cable" | "usbnet")
}

/// One Bob for Check links: his name, his links (from his hello, or null), and each path to him as (kind, ms).
pub type BobPaths = (String, Value, Vec<(String, f64)>);

/// links.js linksSay: the Check links button's words. bobs: (name, his links or null, paths as (kind, ms)).
pub fn links_say(me: &Value, machine: &str, bobs: &[BobPaths]) -> String {
    let list = me["list"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return "I couldn't read this machine's network links.".into();
    }
    let mut has = vec![];
    for k in KINDS {
        let up: Vec<&Value> = list.iter().filter(|l| l["kind"] == json!(k) && l["up"] == json!(true)).collect();
        if !list.iter().any(|l| l["kind"] == json!(k)) {
            continue;
        }
        let what = match *k {
            "usb4" => "a USB4 link",
            "cable" => "a network port",
            "usbnet" => "a USB network dongle",
            _ => "Wi-Fi",
        };
        let state = match up.first() {
            Some(u) => {
                let m = js::number(u.get("mbps"));
                let speed = if m != 0.0 && !m.is_nan() { if m >= 1000.0 { format!(", {} Gbit/s", js::num_text(m / 1000.0)) } else { format!(", {} Mbit/s", js::num_text(m)) } } else { String::new() };
                format!("in use{speed}")
            }
            None => "nothing plugged in".into(),
        };
        has.push(format!("{what} ({state})"));
    }
    let usb4 = me["usb4"] == json!(true);
    let mut lines = vec![format!(
        "This {machine} has {}. {}",
        has.join(", "),
        if usb4 { "It has USB4, so a USB4 or Thunderbolt cable straight to another machine with USB4 makes a very fast link.".to_string() } else { "It has no USB4 port, so a USB-C to USB-C cable can't carry Bob-Net here, even from a port that does video or charging.".to_string() }
    )];
    if bobs.is_empty() {
        lines.push("You have no other Bobs paired yet.".into());
    }
    let my_port = me["port"] == json!(true) || me["dongle"] == json!(true);
    for (name, his, paths) in bobs {
        let mut paths: Vec<(String, f64)> = paths.iter().filter(|p| p.1.is_finite()).cloned().collect();
        paths.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal));
        if paths.is_empty() {
            lines.push(format!("{name}: I only reach him over Tailscale, or not at all right now. For the links below, turn on Home network access on both of us."));
        } else {
            let said: Vec<String> = paths.iter().enumerate().map(|(i, p)| format!("{}{}, {} ms a trip", if i > 0 { "also " } else { "" }, link_word(&p.0), ms1(p.1))).collect();
            let quick = if paths.len() > 1 { format!(" I use the quickest, {}.", link_word(&paths[0].0)) } else { String::new() };
            lines.push(format!("{name}: {}.{quick}", said.join("; ")));
        }
        if !paths.is_empty() && wired(&paths[0].0) && paths[0].1 < 3.0 {
            lines.push("That is as good as it gets.".into());
            continue;
        }
        let his_on = !his.is_null();
        let mut tips: Vec<String> = vec![];
        if !his_on {
            tips.push("He's on an older version of me, so I can't see what links he has.".into());
        }
        if usb4 && his_on && his["usb4"] == json!(true) {
            tips.push("Fastest: we both have USB4, so a USB4 or Thunderbolt cable straight between us (one marked 40 Gbps or with the lightning sign; a plain charging cable won't do).".into());
        }
        let his_port = if his_on { his["port"] == json!(true) || his["dongle"] == json!(true) } else { true };
        if !(!paths.is_empty() && wired(&paths[0].0)) {
            let lead = if tips.is_empty() { "Best" } else { "Next" };
            if my_port && his_port {
                tips.push(format!("{lead}: a network cable, straight between us or both into a switch or the router. Nothing to set up; I find it by myself."));
            } else {
                let who = if !my_port { format!("This {machine} has") } else { format!("{name} has") };
                tips.push(format!("{lead}: a network cable. {who} no network port, so that takes a USB-C network dongle or a dock."));
            }
            tips.push("Powerline adapters are steadier than Wi-Fi, though slower than a cable.".into());
            tips.push("On Wi-Fi, Calibrate above picks the best band.".into());
        }
        if !tips.is_empty() {
            lines.push(tips.join(" "));
        }
    }
    lines.join("\n")
}

/// GET /api/share-brains/links: what links this computer has, every path to each Bob with its trip time.
pub fn get_links(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The links can only be checked on this replicant matrix itself.");
    }
    let me = links_fresh(b);
    let cfg = net_cfg(b);
    let list = match lenders::bobs(&cfg, &lenders::home_now(b)) {
        Ok(l) => l,
        Err(why) => return Reply::err(501, why),
    };
    lenders::hello_all(b, &list, true);
    let nics = (b.machine.nics)();
    let bobs: Vec<BobPaths> = std::thread::scope(|sc| {
        let hs: Vec<_> = list
            .iter()
            .map(|x| {
                let me = &me;
                let nics = &nics;
                sc.spawn(move || {
                    let address = lenders::addr_text(get(x, "address"));
                    let paths: Vec<(String, f64)> = lenders::near_all(b, &address)
                        .iter()
                        .map(|f| {
                            let mut best = f64::INFINITY;
                            for _ in 0..3 {
                                match b.wire.trip(&f.host, f.port, Duration::from_millis(600)) {
                                    Some(t) => best = best.min(t),
                                    None => break,
                                }
                            }
                            (kind_of_address(&f.mine, me, nics), best)
                        })
                        .collect();
                    let name = match get(x, "name") {
                        Some(n) if truthy(Some(n)) => js::string(Some(n)),
                        _ => "Your other Bob".into(),
                    };
                    let his = lenders::state_of(b, &address).and_then(|s| s.get("links").cloned()).unwrap_or(Value::Null);
                    (name, his, paths)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    Reply::ok(json!({ "ok": true, "text": links_say(&me, machine_word(b.machine.os()), &bobs) }))
}

// ---------------------------------------------------------------- Check Wi-Fi (wifi-tune.js wifiView, wifiSays)

const FLOOR_DBM: f64 = -70.0;
const BANDS: &[&str] = &["2.4", "5", "6"];

fn pct_to_dbm(pct: f64) -> f64 {
    (pct / 2.0 - 100.0 + 0.5).floor()
}

fn band_in(s: &str) -> &'static str {
    let l = s.to_lowercase();
    let mut from = 0;
    while let Some(i) = l[from..].find("ghz") {
        let at = from + i;
        let before = l[..at].trim_end();
        for b in ["2.4", "5", "6"] {
            if before.ends_with(b) {
                return match b {
                    "2.4" => "2.4",
                    "5" => "5",
                    _ => "6",
                };
            }
        }
        from = at + 3;
    }
    ""
}

fn band_of_channel(ch: f64) -> &'static str {
    if (1.0..=14.0).contains(&ch) {
        "2.4"
    } else if (32.0..=177.0).contains(&ch) {
        "5"
    } else {
        ""
    }
}

fn key_val(raw: &str) -> Option<(String, String)> {
    let (k, v) = raw.split_once(':')?;
    let k = k.trim();
    if k.is_empty() {
        return None;
    }
    Some((k.to_string(), v.trim().to_string()))
}

fn is_pct(v: &str) -> Option<f64> {
    let t = v.strip_suffix('%')?.trim_end();
    (!t.is_empty() && t.len() <= 3 && t.bytes().all(|c| c.is_ascii_digit())).then(|| t.parse().unwrap_or(0.0))
}

fn is_channel_key(k: &str) -> bool {
    ["channel", "kanal", "canal", "canale"].contains(&k.to_lowercase().as_str())
}

fn digits(v: &str) -> bool {
    !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit())
}

/// wifi-tune.js parseInterfaces: the connected Wi-Fi card, or None.
pub fn parse_interfaces(text: &str) -> Option<Value> {
    let (mut ssid, mut band, mut channel, mut rssi, mut signal, mut rate) = (String::new(), "", 0.0, None::<f64>, None::<f64>, 0.0f64);
    for raw in text.replace("\r\n", "\n").split('\n') {
        let Some((key, val)) = key_val(raw) else { continue };
        if key.eq_ignore_ascii_case("ssid") && ssid.is_empty() {
            ssid = val;
        } else if !band_in(&val).is_empty() && band.is_empty() && !key.to_lowercase().contains("ssid") {
            band = band_in(&val);
        } else if val.starts_with('-') && (2..=4).contains(&val.len()) && digits(&val[1..]) && rssi.is_none() {
            rssi = val.parse().ok();
        } else if is_pct(&val).is_some() && signal.is_none() {
            signal = is_pct(&val);
        } else if key.to_lowercase().contains("(mbps)") && val.parse::<f64>().is_ok() && !val.starts_with(['+', '-', '.']) {
            rate = rate.max(val.parse::<f64>().unwrap_or(0.0).round());
        } else if is_channel_key(&key) && digits(&val) {
            channel = val.parse().unwrap_or(0.0);
        }
    }
    if ssid.is_empty() {
        return None;
    }
    if band.is_empty() {
        band = band_of_channel(channel);
    }
    if rssi.is_none() {
        rssi = signal.map(pct_to_dbm);
    }
    Some(json!({ "ssid": ssid, "band": band, "channel": js::num(channel), "rssi": rssi.map(js::num), "signal": signal.map(js::num), "rate": js::num(rate) }))
}

/// wifi-tune.js parseNetworks: the bands the router offers under this network's name, strongest first.
pub fn parse_networks(text: &str, ssid: &str) -> Vec<Value> {
    let mut best: Vec<(String, f64, f64)> = vec![];
    let mut mine = false;
    let mut ap: Option<(String, f64, Option<f64>)> = None;
    let done = |ap: &Option<(String, f64, Option<f64>)>, best: &mut Vec<(String, f64, f64)>| {
        let Some((b, ch, Some(sig))) = ap else { return };
        let band = if b.is_empty() { band_of_channel(*ch).to_string() } else { b.clone() };
        if band.is_empty() {
            return;
        }
        match best.iter_mut().find(|x| x.0 == band) {
            Some(x) if x.2 >= *sig => {}
            Some(x) => *x = (band, *ch, *sig),
            None => best.push((band, *ch, *sig)),
        }
    };
    for raw in text.replace("\r\n", "\n").split('\n') {
        let t = raw.trim_start();
        if t.len() >= 4 && t[..4].eq_ignore_ascii_case("ssid") {
            let rest = t[4..].trim_start();
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !n.is_empty() && rest[n.len()..].trim_start().starts_with(':') && t[4..].starts_with(char::is_whitespace) {
                done(&ap, &mut best);
                ap = None;
                mine = rest[n.len()..].trim_start()[1..].trim() == ssid;
                continue;
            }
        }
        if !mine {
            continue;
        }
        if t.len() >= 5 && t[..5].eq_ignore_ascii_case("bssid") {
            let rest = &t[5..];
            let r2 = rest.trim_start();
            let n: String = r2.chars().take_while(|c| c.is_ascii_digit()).collect();
            if rest.starts_with(char::is_whitespace) && !n.is_empty() && r2[n.len()..].trim_start().starts_with(':') {
                done(&ap, &mut best);
                ap = Some((String::new(), 0.0, None));
                continue;
            }
        }
        let Some(a) = ap.as_mut() else { continue };
        let Some((k, v)) = key_val(raw) else { continue };
        if !band_in(&v).is_empty() && a.0.is_empty() {
            a.0 = band_in(&v).into();
        } else if is_pct(&v).is_some() && a.2.is_none() {
            a.2 = is_pct(&v);
        } else if is_channel_key(&k) && digits(&v) {
            a.1 = v.parse().unwrap_or(0.0);
        }
    }
    done(&ap, &mut best);
    best.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap_or(std::cmp::Ordering::Equal));
    best.into_iter().map(|(band, ch, sig)| json!({ "band": band, "channel": js::num(ch), "signal": js::num(sig), "dbm": js::num(pct_to_dbm(sig)) })).collect()
}

/// wifi-tune.js bandOfValue.
fn band_of_value(v: &str) -> &'static str {
    let l = v.to_lowercase();
    let ghz_after = |n: &str| -> bool {
        let mut from = 0;
        while let Some(i) = l[from..].find(n) {
            let s = from + i;
            let prev_ok = s == 0 || !(l.as_bytes()[s - 1].is_ascii_digit() || l.as_bytes()[s - 1] == b'.');
            let mut rest = &l[s + n.len()..];
            if let Some(r) = rest.strip_prefix('.') {
                if r.starts_with(|c: char| c.is_ascii_digit()) {
                    rest = &r[1..];
                }
            }
            if prev_ok && rest.trim_start().starts_with('g') {
                return true;
            }
            from = s + 1;
        }
        false
    };
    let two = l.find("2.4").is_some_and(|i| l[i + 3..].trim_start().starts_with('g')) || word_in(v, "2g");
    if two {
        "2.4"
    } else if ghz_after("6") {
        "6"
    } else if ghz_after("5") {
        "5"
    } else if l.contains("no pref") || l.contains("auto") || l.contains("default") || l.contains("dual") || l.contains("both") || word_in(v, "all") || word_in(v, "any") || l.contains("none") {
        "any"
    } else {
        ""
    }
}

/// wifi-tune.js bandSetting: the Wi-Fi card's own band setting, or None.
pub fn band_setting(props: Option<&Value>) -> Option<Value> {
    for p in props.and_then(Value::as_array).cloned().unwrap_or_default() {
        let name = match get(&p, "DisplayName") {
            None | Some(Value::Null) => String::new(),
            x => js::string(x),
        };
        let valid: Vec<String> = get(&p, "ValidDisplayValues").and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default();
        let nl = name.to_lowercase();
        if !nl.contains("band") || ["width", "channel", "mode", "bandwidth"].iter().any(|w| nl.contains(w)) {
            continue;
        }
        let mut choices = serde_json::Map::new();
        for v in &valid {
            let b = band_of_value(v);
            if !b.is_empty() && !choices.contains_key(b) {
                choices.insert(b.into(), json!(v));
            }
        }
        if BANDS.iter().filter(|b| choices.contains_key(**b)).count() < 2 {
            continue;
        }
        let now = match get(&p, "DisplayValue") {
            None | Some(Value::Null) => String::new(),
            x => js::string(x),
        };
        let mut values = vec![now.clone()];
        values.extend(valid.iter().filter(|v| **v != now).cloned());
        return Some(json!({ "name": name, "now": now, "nowBand": band_of_value(&now), "choices": choices, "values": values }));
    }
    None
}

const WIFI_READ: &str = "$a = Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Up' -and ($_.NdisPhysicalMedium -eq 9 -or $_.PhysicalMediaType -match '802\\.11') } | Select-Object -First 1; if (-not $a) { '{}'; exit 0 }; $p = @(Get-NetAdapterAdvancedProperty -Name $a.Name -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName } | ForEach-Object { @{ DisplayName = [string]$_.DisplayName; DisplayValue = [string]$_.DisplayValue; ValidDisplayValues = @($_.ValidDisplayValues | ForEach-Object { [string]$_ }) } }); $g = (Get-NetRoute -DestinationPrefix '0.0.0.0/0' -InterfaceIndex $a.ifIndex -ErrorAction SilentlyContinue | Sort-Object RouteMetric | Select-Object -First 1).NextHop; @{ name = [string]$a.Name; card = [string]$a.InterfaceDescription; gateway = [string]$g; props = $p } | ConvertTo-Json -Depth 5 -Compress";

/// wifi-tune.js wifiView: what Bob can see about this computer's Wi-Fi, without admin.
pub fn wifi_view(b: &Brain) -> Value {
    let os = b.machine.os();
    if os == "linux" {
        return json!({ "os": "linux", "ok": false, "why": "I can calibrate Wi-Fi on Windows only, for now. On Linux you can pin the band yourself: nmcli connection modify \"<your network>\" 802-11-wireless.band a (that's 5 GHz; bg is 2.4 GHz), then nmcli connection up \"<your network>\"." });
    }
    if os != "win" {
        return json!({ "os": os, "ok": false, "why": "I can calibrate Wi-Fi on Windows only. A Mac and a phone pick the band themselves; if it picks badly, give the 5 GHz band its own name on the router and join that one." });
    }
    let run = |f: &str, a: &[&str]| b.outside.run(f, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Duration::from_secs(180));
    let (a, nets, c) = std::thread::scope(|sc| {
        let x = sc.spawn(|| run("netsh", &["wlan", "show", "interfaces"]));
        let y = sc.spawn(|| run("netsh", &["wlan", "show", "networks", "mode=bssid"]));
        let z = sc.spawn(|| run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", WIFI_READ]));
        (x.join().unwrap_or(None), y.join().unwrap_or(None), z.join().unwrap_or(None))
    });
    let Some(wifi) = parse_interfaces(a.as_deref().unwrap_or("")) else {
        return json!({ "os": "win", "ok": false, "why": if a.is_some() { "This PC isn't on Wi-Fi right now (a cable is better anyway), so there is nothing to calibrate." } else { "Windows wouldn't tell me about the Wi-Fi. Newer Windows wants Location switched on for that (Settings, Privacy & security, Location)." } });
    };
    let ct = c.unwrap_or_default();
    let ct = ct.trim();
    let j: Value = serde_json::from_str(if ct.is_empty() { "{}" } else { ct }).unwrap_or(json!({}));
    let offers = parse_networks(nets.as_deref().unwrap_or(""), wifi["ssid"].as_str().unwrap_or(""));
    let setting = band_setting(get(&j, "props"));
    let mut seen = wifi.clone();
    seen.as_object_mut().map(|o| o.remove("ssid"));
    let s = |k: &str| match get(&j, k) {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    json!({ "os": "win", "ok": true, "wifi": seen, "offers": offers, "adapter": s("name"), "card": s("card"), "gateway": s("gateway"), "setting": setting })
}

/// wifi-tune.js wifiSays: the Check button's words.
pub fn wifi_says(view: &Value) -> String {
    if view["ok"] != json!(true) {
        return match view.get("why") {
            Some(w) if truthy(Some(w)) => js::string(Some(w)),
            _ => "I couldn't read the Wi-Fi.".into(),
        };
    }
    let w = &view["wifi"];
    let band = w["band"].as_str().filter(|s| !s.is_empty()).unwrap_or("?");
    let ch = js::number(w.get("channel"));
    let rssi = w["rssi"].as_f64();
    let rate = js::number(w.get("rate"));
    let radio = format!("{band} GHz{}{}{}", if ch != 0.0 && !ch.is_nan() { format!(", channel {}", js::num_text(ch)) } else { String::new() }, rssi.map(|r| format!(", signal {} dBm", js::num_text(r))).unwrap_or_default(), if rate != 0.0 && !rate.is_nan() { format!(", {} Mbit/s", js::num_text(rate)) } else { String::new() });
    // rssi null < floor is false in JS (null is 0).
    let weak = rssi.unwrap_or(0.0) < FLOOR_DBM;
    let mut lines = vec![format!("This PC's Wi-Fi is on {radio}{}.", if weak { " (that's weak)" } else { "" })];
    let offers = view["offers"].as_array().cloned().unwrap_or_default();
    let others: Vec<&Value> = offers.iter().filter(|o| o["band"] != w["band"]).collect();
    if others.is_empty() {
        lines.push("I see no other band from your router under this name.".into());
    } else {
        let said: Vec<String> = others.iter().map(|o| { let d = js::number(o.get("dbm")); format!("{} GHz (about {} dBm here{})", js::string(o.get("band")), js::num_text(d), if d < FLOOR_DBM { ", weak" } else { "" }) }).collect();
        lines.push(format!("Your router also offers {} under the same name.", said.join(" and ")));
    }
    let better = others.iter().any(|o| js::number(o.get("dbm")) >= FLOOR_DBM);
    match view.get("setting").filter(|s| truthy(Some(s))) {
        None => lines.push("This Wi-Fi card has no band setting I can change, so Calibrate can only time it. To move it, give the band you want its own name on the router and join that.".into()),
        Some(s) => lines.push(format!("The card's setting \"{}\" says \"{}\".{}", js::string(s.get("name")), js::string(s.get("now")), if better { " Calibrate can try the other band and keep whichever is quicker." } else { "" })),
    }
    lines.join(" ")
}

/// GET /api/share-brains/wifi: Check Wi-Fi (no admin). This computer only.
pub fn get_wifi(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The Wi-Fi can only be calibrated on this replicant matrix itself.");
    }
    let view = wifi_view(b);
    Reply::ok(json!({ "ok": view["ok"], "text": wifi_says(&view) }))
}

// ---------------------------------------------------------------- Pair Bobs and your Tailscale devices

/// GET /api/bob-net/find: your devices on Tailscale and this home network's Bobs, with the door's state.
pub fn get_find(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Pairing can only be done on this replicant matrix itself.");
    }
    let mut v = crate::pairing::find(b);
    let cfg = net_cfg(b);
    let door = door_open(&cfg);
    let home = crate::pairing::remote_home(&cfg);
    v["door"] = json!(door);
    v["live"] = json!(door && b.net.live.load(std::sync::atomic::Ordering::Relaxed));
    v["here"] = json!(!net_here::tailscale_ips(&b.machine).is_empty() || (home && !crate::pairing::door_ips_now(b).is_empty()));
    v["homeNet"] = json!(home);
    Reply::ok(v)
}

/// GET /api/bob-net/pair: the pairings this Bob started.
pub fn get_pair(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Pairing can only be done on this replicant matrix itself.");
    }
    Reply::ok(json!({ "pairing": crate::pairing::outgoing_view(b) }))
}

/// GET /api/bob-net/tailnet: your Tailscale devices, for a phone signed in through the door.
pub fn get_tailnet(b: &Brain, c: &Call) -> Reply {
    if !c.remote {
        return Reply::err(403, "only from your phone or another of your Bobs");
    }
    Reply::ok(crate::pairing::tailnet(b))
}

// ---------------------------------------------------------------- the hello another Bob asks for

/// GET /api/lend/hello: is this Bob there and willing (share-brains.js helloFor). Answered here while Lend my brain,
/// Accept jobs and Review for other Bobs are all off (then no brain, queue or check is told); with one on, which
/// brain he'd lend and how busy he is are the engine's and the chat desk's (not ported yet).
pub fn get_lend_hello(b: &Brain, _c: &Call) -> Reply {
    let cfg = net_cfg(b);
    let on = |k: &str| js::is_true(js::at(&cfg, &["share", k]));
    let door = door_open(&cfg);
    if (on("lend") && door) || (on("takeJobs") && door) || (on("lendChecks") && door) {
        return Reply::err(501, "not ported yet: the hello of a Bob that lends, takes jobs or checks (his brain and queue are the engine's)");
    }
    let mut o = serde_json::Map::new();
    o.insert("protocol".into(), json!(1));
    o.insert("lend".into(), json!(false));
    o.insert("brain".into(), json!(""));
    o.insert("ctx".into(), json!(0));
    // brain.engine.lastStats: Node's memory; Rust's engine has said nothing yet.
    o.insert("speed".into(), json!(0));
    o.insert("device".into(), json!("computer"));
    o.insert("version".into(), json!(crate::catalog::version_label()));
    o.insert("takesJobs".into(), json!(false));
    o.insert("jobs".into(), json!([]));
    o.insert("jobsBusy".into(), json!(""));
    let queue = b.agent.get().map(|d| d.queue_view()).and_then(|q| q.get("jobs").and_then(Value::as_array).map(|l| l.iter().filter(|j| matches!(j["state"].as_str(), Some("waiting" | "working"))).count())).unwrap_or(0);
    o.insert("queue".into(), json!(queue));
    o.insert("name".into(), json!(net_here::my_name(&b.machine)));
    o.insert("passAlong".into(), json!(on("passAlong")));
    let look = passcode_of(get(&cfg, "look"));
    if lenders::look_id_ok(&look) {
        o.insert("look".into(), get(&cfg, "look").cloned().unwrap_or(Value::Null));
    }
    o.insert("lendCard".into(), json!(on("lendCard") && door));
    o.insert("scut".into(), json!(on("scut")));
    let port = js::string(get(&cfg, "port"));
    o.insert("ts".into(), json!(if door { net_here::tailscale_ips(&b.machine).iter().take(2).map(|ip| format!("{ip}:{port}")).collect::<Vec<_>>() } else { vec![] }));
    o.insert("home".into(), json!(if crate::bob_net::home_on(&cfg) && door { crate::pairing::door_ips_now(b).iter().take(4).map(|m| format!("{}:{port}", m.address)).collect::<Vec<_>>() } else { vec![] }));
    if let Some(l) = links_hello(links_peek(b).as_ref()) {
        o.insert("links".into(), l);
    }
    let hw = crate::models::hardware(&b.cfg(), &b.machine);
    let integrated = js::is_true(js::at(&hw, &["gpu", "integrated"]));
    let n = |v: Option<&Value>| {
        let x = js::number(v);
        if x.is_nan() {
            json!(0)
        } else {
            js::num(x)
        }
    };
    let vram = if integrated { n(js::at(&hw, &["gpu", "reservedGraphicsGB"])) } else { n(get(&hw, "vramGB")) };
    o.insert("room".into(), json!({ "vramGB": vram, "ramGB": n(get(&hw, "ramGB")) }));
    Reply::ok(Value::Object(o))
}

/// GET /api/bob-net/cube: this Bob's cube in one word, for another Bob's icon. Its mood is the engine's (which brains
/// are loaded, when the last word streamed): not ported yet.
pub fn get_cube(_b: &Brain, c: &Call) -> Reply {
    if !c.remote && !c.local {
        return Reply::err(403, "no");
    }
    Reply::err(501, "not ported yet: this Bob's cube (the engine's loaded brains and its last word)")
}

/// GET /api/bob-net/party and /api/net-overlay: the Bob-Net party in Now running and the Bob-Net icons. Both also show
/// the coding agents, the rooms and a lent card, which are Node's memory (not ported yet).
pub fn get_party(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "this replicant matrix only");
    }
    Reply::err(501, "not ported yet: the Bob-Net party (the coding agents and a lent card are Node's memory)")
}

pub fn get_overlay(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "this replicant matrix only");
    }
    Reply::err(501, "not ported yet: the Bob-Net icons (the coding agents and the rooms are Node's memory)")
}

/// net-overlay.js hueFor: a colour of his own for each Bob, from his name (kept away from teal).
pub fn hue_for(name: &str) -> u32 {
    let h = crate::hash::sha256(name.to_lowercase().as_bytes());
    let hue = (h[0] as u32 * 256 + h[1] as u32) % 300;
    if hue >= 160 {
        hue + 40
    } else {
        hue
    }
}

/// GET /api/bob-net/carry-out: the Bobs a chat can go to, as Lenders.bobs lists them (home addresses checked against
/// this computer's networks).
pub fn get_carry_out(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Chats can only be sent from this replicant matrix itself.");
    }
    let cfg = net_cfg(b);
    let list = match lenders::bobs(&cfg, &lenders::home_now(b)) {
        Ok(l) => l,
        Err(why) => return Reply::err(501, why),
    };
    let bobs: Vec<Value> = list
        .iter()
        .map(|x| {
            let mut o = serde_json::Map::new();
            for k in ["name", "address"] {
                if let Some(v) = get(x, k) {
                    o.insert(k.into(), v.clone());
                }
            }
            Value::Object(o)
        })
        .collect();
    Reply::ok(json!({ "bobs": bobs, "carryIn": js::is_true(get(&b.cfg(), "carryIn")) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_are_sorted_as_node_sorts_them() {
        assert_eq!(kind_of_adapter("Intel(R) Wi-Fi 6E AX211 160MHz", "Wi-Fi", 9.0, "Native 802.11"), "wifi");
        assert_eq!(kind_of_adapter("Realtek USB GbE Family Controller", "Ethernet 2", 14.0, "802.3"), "usbnet");
        assert_eq!(kind_of_adapter("Intel(R) Ethernet Controller I225-V", "Ethernet", 14.0, "802.3"), "cable");
        assert_eq!(kind_of_adapter("Hyper-V Virtual Ethernet Adapter", "vEthernet (WSL)", 14.0, "802.3"), "");
        assert_eq!(kind_of_adapter("USB4(TM) P2P Network Adapter", "Ethernet 3", 14.0, ""), "usb4");
        assert_eq!(kind_of_adapter("TAP-Windows Adapter V9", "OpenVPN", 14.0, ""), "");
    }

    #[test]
    fn links_say_what_node_says() {
        let me = json!({ "os": "linux", "usb4": false, "port": true, "dongle": false, "wifi": true, "list": [{ "kind": "cable", "name": "eth0", "up": true, "mbps": 1000 }, { "kind": "wifi", "name": "wlan0", "up": false, "mbps": 0 }] });
        let t = links_say(&me, "computer", &[]);
        assert_eq!(t, "This computer has a network port (in use, 1 Gbit/s), Wi-Fi (nothing plugged in). It has no USB4 port, so a USB-C to USB-C cable can't carry Bob-Net here, even from a port that does video or charging.\nYou have no other Bobs paired yet.");
        let t = links_say(&me, "computer", &[("Den".into(), Value::Null, vec![("wifi".into(), 12.4), ("cable".into(), 1.25)])]);
        assert!(t.ends_with("Den: a network cable, 1.3 ms a trip; also Wi-Fi, 12 ms a trip. I use the quickest, a network cable.\nThat is as good as it gets."), "{t}");
        assert_eq!(links_say(&json!({ "list": [] }), "PC", &[]), "I couldn't read this machine's network links.");
    }

    #[test]
    fn netsh_reads_as_node_reads_it() {
        let i = "    Name                   : Wi-Fi\r\n    SSID                   : example-net\r\n    BSSID                  : 02:00:00:00:00:01\r\n    Band                   : 5 GHz\r\n    Channel                : 36\r\n    Receive rate (Mbps)    : 866.7\r\n    Transmit rate (Mbps)   : 650\r\n    Signal                 : 80%\r\n";
        assert_eq!(parse_interfaces(i), Some(json!({ "ssid": "example-net", "band": "5", "channel": 36, "rssi": -60, "signal": 80, "rate": 867 })));
        assert_eq!(parse_interfaces("nothing here"), None);
        let n = "SSID 1 : example-net\n    Network type : Infrastructure\n    BSSID 1 : 02:00:00:00:00:01\n         Signal : 40%\n         Band : 2.4 GHz\n         Channel : 6\n    BSSID 2 : 02:00:00:00:00:02\n         Signal : 90%\n         Channel : 44\nSSID 2 : other\n    BSSID 1 : 02:00:00:00:00:03\n         Signal : 99%\n         Channel : 1\n";
        assert_eq!(parse_networks(n, "example-net"), vec![json!({ "band": "5", "channel": 44, "signal": 90, "dbm": -55 }), json!({ "band": "2.4", "channel": 6, "signal": 40, "dbm": -80 })]);
        let view = json!({ "ok": true, "wifi": { "band": "5", "channel": 36, "rssi": -60, "signal": 80, "rate": 867 }, "offers": parse_networks(n, "example-net"), "setting": band_setting(Some(&json!([{ "DisplayName": "Preferred Band", "DisplayValue": "No Preference", "ValidDisplayValues": ["No Preference", "Prefer 2.4GHz band", "Prefer 5GHz band"] }]))) });
        assert_eq!(wifi_says(&view), "This PC's Wi-Fi is on 5 GHz, channel 36, signal -60 dBm, 867 Mbit/s. Your router also offers 2.4 GHz (about -80 dBm here, weak) under the same name. The card's setting \"Preferred Band\" says \"No Preference\".");
        assert_eq!(view["setting"]["choices"], json!({ "any": "No Preference", "2.4": "Prefer 2.4GHz band", "5": "Prefer 5GHz band" }));
    }

    #[test]
    fn hues_skip_teal() {
        for n in ["Den", "Attic", "office", "x"] {
            let h = hue_for(n);
            assert!(h < 340 && !(160..200).contains(&h));
        }
    }
}
