// Settings, Devices, Check links (Bob's links.js linksSay): what this computer is linked with, the path to each device
// with its trip time, and what would be faster. A graphics card shared over the Mesh is only as quick as that path.
// Checking changes nothing.

use crate::mesh_link::{json_of, HELLO};
use crate::mesh_links::{self, Kind, NetLink};
use crate::outside::Cut;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::time::Duration;

fn wired(kind: &str) -> bool {
    matches!(kind, "cable" | "usbnet" | "usb4")
}

/// One device as Check links describes it: its name, the links it said it has, and each path to it with its trip time.
pub struct Reached {
    pub name: String,
    pub links: Option<Value>,
    pub paths: Vec<(&'static str, f64)>,
}

fn path_word(kind: &str) -> &'static str {
    match kind {
        "usb4" => "a USB4 cable",
        "cable" => "a network cable",
        "usbnet" => "a network cable (USB adapter)",
        "wifi" => "Wi-Fi",
        _ => "the home network",
    }
}

fn ms_word(ms: f64) -> String {
    if ms < 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    }
}

fn kind_at(me: &[NetLink], own: &str) -> &'static str {
    match me.iter().find(|l| l.ips.iter().any(|i| i == own)).map(|l| l.kind) {
        Some(Kind::Usb4) => "usb4",
        Some(Kind::Cable) => "cable",
        Some(Kind::UsbNet) => "usbnet",
        Some(Kind::Wifi) => "wifi",
        None => "",
    }
}

/// linksSay in Lightsmith's words: what this computer has, the path to each device, and what would be faster.
pub fn say(me: &[NetLink], usb4: bool, devices: &[Reached]) -> String {
    if me.is_empty() {
        return "This computer's network links couldn't be read.".into();
    }
    let any = |k: Kind| me.iter().any(|l| l.kind == k);
    let has: Vec<String> = [Kind::Usb4, Kind::Cable, Kind::UsbNet, Kind::Wifi]
        .iter()
        .filter(|k| any(**k))
        .map(|k| {
            let what = match k {
                Kind::Usb4 => "a USB4 link",
                Kind::Cable => "a network port",
                Kind::UsbNet => "a USB network adapter",
                Kind::Wifi => "Wi-Fi",
            };
            let state = match me.iter().find(|p| p.kind == *k && p.up) {
                Some(p) if p.mbps >= 1000 => format!("in use, {} Gbit/s", f64::from(p.mbps) / 1000.0),
                Some(p) if p.mbps > 0 => format!("in use, {} Mbit/s", p.mbps),
                Some(_) => "in use".into(),
                None => "nothing connected".into(),
            };
            format!("{what} ({state})")
        })
        .collect();
    let mut lines = vec![format!(
        "This computer has {}. {}",
        has.join(", "),
        if usb4 { "It has USB4, so a USB4 or Thunderbolt cable straight to another device with USB4 makes a very fast link." } else { "It has no USB4 port, so a USB-C to USB-C cable can't carry the Mesh here, even from a port that does video or charging." }
    )];
    if devices.is_empty() {
        lines.push("No other devices are paired yet.".into());
    }
    for d in devices {
        let mut paths = d.paths.clone();
        paths.retain(|p| p.1.is_finite());
        paths.sort_by(|a, b| a.1.total_cmp(&b.1));
        let best = paths.first().copied();
        match best {
            None => lines.push(format!("{}: reached over Tailscale only, or not at all right now. To use the links below, turn on Home network access on both devices.", d.name)),
            Some((k, _)) => {
                let all: Vec<String> = paths.iter().enumerate().map(|(i, (k, ms))| format!("{}{}, {} ms a trip", if i > 0 { "also " } else { "" }, path_word(k), ms_word(*ms))).collect();
                let used = if paths.len() > 1 { format!(" The quickest is used: {}.", path_word(k)) } else { String::new() };
                lines.push(format!("{}: {}.{used}", d.name, all.join("; ")));
            }
        }
        if best.is_some_and(|(k, ms)| wired(k) && ms < 3.0) {
            lines.push("That is as fast as it gets.".into());
            continue;
        }
        let mut tips: Vec<String> = Vec::new();
        let said = |k: &str| d.links.as_ref().is_some_and(|l| l[k] == true);
        if d.links.is_none() {
            tips.push(format!("{} runs an older version that doesn't say which links it has.", d.name));
        }
        if usb4 && said("usb4") {
            tips.push("Fastest: both devices have USB4, so connect them with a USB4 or Thunderbolt cable (one marked 40 Gbps or with the lightning sign; a plain charging cable won't work).".into());
        }
        if !best.is_some_and(|(k, _)| wired(k)) {
            let lead = if tips.is_empty() { "Best" } else { "Next" };
            let mine = any(Kind::Cable) || any(Kind::UsbNet);
            let theirs = d.links.is_none() || said("port") || said("dongle");
            if mine && theirs {
                tips.push(format!("{lead}: a network cable, straight between the two or both into a switch or the router. There is nothing to set up."));
            } else {
                tips.push(format!("{lead}: a network cable. {} has no network port, so that takes a USB-C network adapter or a dock.", if mine { d.name.as_str() } else { "This computer" }));
            }
            tips.push("Powerline adapters are steadier than Wi-Fi, though slower than a cable.".into());
        }
        if !tips.is_empty() {
            lines.push(tips.join(" "));
        }
    }
    lines.join("\n")
}

/// Whether this computer has a USB4 or Thunderbolt port at all, a cable in it or not. Read once.
fn usb4(b: &Brain, me: &[NetLink]) -> bool {
    static PORT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let t = Duration::from_secs(30);
    me.iter().any(|l| l.kind == Kind::Usb4)
        || *PORT.get_or_init(|| match b.machine.platform.as_str() {
            "win32" => {
                let s = "@(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -match 'USB4|Thunderbolt' }).Count";
                b.outside.run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", s].map(String::from), t).is_some_and(|o| o.trim().parse::<u32>().is_ok_and(|n| n > 0))
            }
            "darwin" => b.outside.run("/usr/sbin/networksetup", &["-listallhardwareports".into()], t).is_some_and(|o| o.contains("Thunderbolt")),
            _ => std::fs::read_dir("/sys/bus/thunderbolt/devices").is_ok_and(|mut d| d.next().is_some()),
        })
}

/// What a hello to another device says of this computer's links: their kinds only, never a name or an address. None
/// until they have been read.
pub fn hello(b: &Brain) -> Option<Value> {
    let me = b.links();
    let any = |k: Kind| me.iter().any(|l| l.kind == k);
    (!me.is_empty()).then(|| json!({ "usb4": usb4(b, &me), "port": any(Kind::Cable), "dongle": any(Kind::UsbNet), "wifi": any(Kind::Wifi) }))
}

/// GET /api/share-brains/links (Check links): this computer's links read now, and every path to each device timed.
pub fn get_links(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The links can only be checked on this computer.");
    }
    let me = mesh_links::read(b);
    let usb = usb4(b, &me);
    let link = b.mesh_link();
    let devices: Vec<Reached> = std::thread::scope(|s| {
        let runs: Vec<_> = link
            .devices()
            .into_iter()
            .map(|d| {
                let (link, me) = (&link, &me);
                s.spawn(move || {
                    let said = link.call(&d, "GET", "/api/lend/hello", None, HELLO, &Cut::new()).map(json_of).unwrap_or(Value::Null);
                    let home: Vec<String> = said["home"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                    if said.is_object() {
                        link.learn_near(&d, &home);
                    }
                    let links = said["links"].as_object().map(|l| json!({ "usb4": l.get("usb4") == Some(&json!(true)), "port": l.get("port") == Some(&json!(true)), "dongle": l.get("dongle") == Some(&json!(true)), "wifi": l.get("wifi") == Some(&json!(true)) }));
                    let paths = link
                        .roads(&d.address)
                        .iter()
                        .map(|r| (kind_at(me, &r.mine), (0..3).map_while(|_| link.trip(&r.at, Duration::from_millis(600))).fold(f64::INFINITY, f64::min)))
                        .collect();
                    Reached { name: d.label().to_string(), links, paths }
                })
            })
            .collect();
        runs.into_iter().filter_map(|r| r.join().ok()).collect()
    });
    Reply::ok(json!({ "ok": true, "text": say(&me, usb, &devices) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(kind: Kind, up: bool, mbps: u32) -> NetLink {
        NetLink { kind, name: String::new(), up, mbps, ips: vec![] }
    }
    fn pc() -> Vec<NetLink> {
        vec![l(Kind::Wifi, true, 143), l(Kind::Cable, false, 0)]
    }
    fn handheld() -> Vec<NetLink> {
        vec![l(Kind::Wifi, true, 1200), l(Kind::Usb4, true, 20000), l(Kind::UsbNet, true, 1000)]
    }

    #[test]
    fn check_links_says_the_path_and_what_would_be_faster() {
        let go = |paths: Vec<(&'static str, f64)>, links: Value| Reached { name: "Go".into(), links: Some(links).filter(|l| !l.is_null()), paths };
        let a = say(&pc(), false, &[go(vec![("wifi", 31.0)], json!({ "wifi": true, "dongle": true }))]);
        assert!(a.starts_with("This computer has a network port (nothing connected), Wi-Fi (in use, 143 Mbit/s). It has no USB4 port"), "{a}");
        assert!(a.contains("Go: Wi-Fi, 31 ms a trip.") && a.contains("Best: a network cable, straight between the two"), "{a}");
        let b = say(&handheld(), true, &[go(vec![("wifi", 12.0)], json!({ "usb4": true, "port": true }))]);
        assert!(b.contains("Fastest: both devices have USB4") && b.contains("Next: a network cable"), "{b}");
        let c = say(&handheld(), true, &[go(vec![("wifi", 12.0), ("usb4", 0.3)], json!({ "usb4": true }))]);
        assert!(c.contains("Go: a USB4 cable, 0.3 ms a trip; also Wi-Fi, 12 ms a trip. The quickest is used: a USB4 cable.\nThat is as fast as it gets."), "{c}");
        let d = say(&pc(), false, &[go(vec![], Value::Null), go(vec![("wifi", 31.0)], json!({ "wifi": true }))]);
        assert!(d.contains("reached over Tailscale only") && d.contains("older version") && d.contains("Go has no network port"), "{d}");
        assert!(say(&pc(), false, &[]).contains("No other devices are paired yet."));
        assert_eq!(say(&[], false, &[]), "This computer's network links couldn't be read.");
    }
}
