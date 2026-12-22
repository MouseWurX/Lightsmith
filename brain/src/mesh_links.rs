// What this computer is linked with: Wi-Fi, a network cable, a USB network adapter or USB4 (Bob's links.js readLinks,
// kindOfAdapter, kindOfAddress, LinksCache). File sending keeps under the speed cap on Wi-Fi and has none on a cable.
//
// Reading runs a program on Windows (PowerShell) and a Mac (networksetup); Linux reads /sys/class/net. It is read in
// the background and kept five minutes, so nothing waits for it.

use crate::mesh;
use crate::Brain;
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Usb4,
    Cable,
    UsbNet,
    Wifi,
}

/// One network link of this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct NetLink {
    pub kind: Kind,
    pub name: String,
    pub up: bool,
    /// Its speed in Mbit/s, 0 when not known.
    pub mbps: u32,
    /// This computer's own IPv4 addresses on it.
    pub ips: Vec<String>,
}

fn has(p: &str, s: &str) -> bool {
    regex::RegexBuilder::new(p).case_insensitive(true).build().expect("a fixed pattern").is_match(s)
}

/// kindOfAdapter: what one Windows adapter is, or None for one that isn't a real link (virtual switches, VPNs).
pub fn kind_of_adapter(desc: &str, name: &str, medium: i64, media: &str) -> Option<Kind> {
    let d = format!("{desc} {name}");
    let td = format!("{media} {desc}");
    if has(r"USB4.*P2P|Thunderbolt.*Network", &d) {
        return Some(Kind::Usb4);
    }
    if has(r"virtual|hyper-v|vethernet|tailscale|wireguard|vpn|\btap\b|tap-|loopback|bluetooth|wi-fi direct|wsl|vmware|miniport|teredo|host-only|docker|bridge adapter", &d) {
        return None;
    }
    if medium == 9 || has(r"802\.11|wireless", &td) || has(r"\bwi-?fi\b", &d) {
        return Some(Kind::Wifi);
    }
    if has(r"\busb\b", desc) && (medium == 14 || has(r"802\.3|ethernet|gbe|gigabit|lan", &td)) {
        return Some(Kind::UsbNet);
    }
    (medium == 14 || has(r"802\.3", media) || has(r"ethernet|gbe|gigabit|2\.5g|\blan\b", desc)).then_some(Kind::Cable)
}

fn mbps(x: f64) -> u32 {
    if x.is_finite() && x > 0.0 && x < 1e6 {
        x.round() as u32
    } else {
        0
    }
}

const WIN: &str = "ConvertTo-Json -Depth 4 -Compress @(Get-NetAdapter -ErrorAction SilentlyContinue | ForEach-Object { $i = $_.ifIndex; @{ name = [string]$_.Name; desc = [string]$_.InterfaceDescription; up = ($_.Status -eq 'Up'); bps = [double]$_.Speed; medium = [int]$_.NdisPhysicalMedium; type = [string]$_.PhysicalMediaType; ips = @(Get-NetIPAddress -InterfaceIndex $i -AddressFamily IPv4 -ErrorAction SilentlyContinue | ForEach-Object { [string]$_.IPAddress }) } })";

/// The adapters Windows lists, from the JSON of `WIN`.
pub fn from_windows(text: &str) -> Vec<NetLink> {
    let v: Value = serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    let s = |a: &Value, k: &str| a[k].as_str().unwrap_or("").to_string();
    crate::js::concat_list(Some(&v))
        .iter()
        .filter_map(|a| {
            let kind = kind_of_adapter(&s(a, "desc"), &s(a, "name"), a["medium"].as_i64().unwrap_or(0), &s(a, "type"))?;
            let up = a["up"] == Value::Bool(true);
            let ips = crate::js::concat_list(a.get("ips")).iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
            Some(NetLink { kind, name: s(a, "name"), up, mbps: if up { mbps(a["bps"].as_f64().unwrap_or(0.0) / 1e6) } else { 0 }, ips })
        })
        .collect()
}

/// The ports a Mac lists (networksetup -listallhardwareports). `ips_of` gives a port's own addresses.
pub fn from_mac(text: &str, ips_of: &dyn Fn(&str) -> Vec<String>) -> Vec<NetLink> {
    let text = text.replace("\r\n", "\n");
    let mut out = Vec::new();
    for b in text.split("\n\n") {
        let field = |k: &str| b.lines().find_map(|l| l.trim().strip_prefix(k)).map(|x| x.trim().to_string()).unwrap_or_default();
        let (port, dev) = (field("Hardware Port:"), field("Device:"));
        if port.is_empty() || dev.is_empty() {
            continue;
        }
        let kind = if has("thunderbolt bridge", &port) {
            Kind::Usb4
        } else if has("wi-?fi|airport", &port) {
            Kind::Wifi
        } else if has("usb", &port) && has("lan|ethernet", &port) {
            Kind::UsbNet
        } else if has(r"ethernet|\blan\b", &port) {
            Kind::Cable
        } else {
            continue;
        };
        let ips = ips_of(&dev);
        out.push(NetLink { kind, name: dev, up: !ips.is_empty(), mbps: 0, ips });
    }
    out
}

/// The links under a /sys/class/net folder. `ip_text` is `ip -4 -o addr show`, which names each address's link.
pub fn from_linux(sys: &Path, ip_text: &str) -> Vec<NetLink> {
    let mut names: Vec<String> = std::fs::read_dir(sys).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let p = sys.join(&name);
        if name == "lo" || !p.join("device").exists() {
            continue; // no device behind it: a bridge, a tunnel, a container's
        }
        let sub = std::fs::read_link(p.join("device/subsystem")).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        let kind = if name.starts_with("thunderbolt") || sub.ends_with("thunderbolt") {
            Kind::Usb4
        } else if p.join("wireless").exists() || name.starts_with("wl") {
            Kind::Wifi
        } else if sub.ends_with("usb") {
            Kind::UsbNet
        } else {
            Kind::Cable
        };
        let text = |f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default().trim().to_string();
        let up = text("operstate") == "up";
        let ips = ip_text.lines().filter(|l| l.split_whitespace().nth(1).is_some_and(|n| n.split('@').next() == Some(name.as_str()))).flat_map(mesh::parse_ipv4s).map(|x| x.address).collect();
        out.push(NetLink { kind, name, up, mbps: if up { mbps(text("speed").parse().unwrap_or(0.0)) } else { 0 }, ips });
    }
    out
}

/// readLinks: this computer's links; empty when they can't be read.
pub fn read(b: &Brain) -> Vec<NetLink> {
    let t = Duration::from_secs(30);
    match b.machine.platform.as_str() {
        "win32" => from_windows(&b.outside.run("powershell.exe", &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), WIN.into()], t).unwrap_or_default()),
        "darwin" => {
            let ips_of = |dev: &str| mesh::parse_ipv4s(&b.outside.run("/sbin/ifconfig", &[dev.into()], t).unwrap_or_default()).into_iter().map(|x| x.address).collect();
            from_mac(&b.outside.run("/usr/sbin/networksetup", &["-listallhardwareports".into()], t).unwrap_or_default(), &ips_of)
        }
        _ => from_linux(Path::new("/sys/class/net"), &b.outside.run("ip", &["-4".into(), "-o".into(), "addr".into(), "show".into()], t).unwrap_or_default()),
    }
}

/// onWifi: is this end of a call on Wi-Fi? `mine` is this computer's own address on it. For one that is on no link
/// here (a Tailscale address): Wi-Fi when that is up and no cable is.
pub fn on_wifi(mine: &str, links: &[NetLink]) -> bool {
    if let Some(l) = links.iter().find(|l| !mine.is_empty() && l.ips.iter().any(|i| i == mine)) {
        return l.kind == Kind::Wifi;
    }
    let up = |w: bool| links.iter().any(|l| l.up && (l.kind == Kind::Wifi) == w);
    up(true) && !up(false)
}

/// kindOfAddress: "usb4", "cable", "usbnet" or "wifi" for the link that holds this computer's own address, "" when none
/// does. Read in the background: "" too until the first reading is in.
pub fn kind_of(b: &Brain, own_address: &str) -> &'static str {
    match b.links().iter().find(|l| !own_address.is_empty() && l.ips.iter().any(|i| i == own_address)).map(|l| l.kind) {
        Some(Kind::Usb4) => "usb4",
        Some(Kind::Cable) => "cable",
        Some(Kind::UsbNet) => "usbnet",
        Some(Kind::Wifi) => "wifi",
        None => "",
    }
}

impl Brain {
    /// This computer's links as last read; reads them again in the background when that is old.
    pub fn links(&self) -> Vec<NetLink> {
        let me = self.twin();
        self.net_links.peek(move || read(&me))
    }
}

const KEEP: Duration = Duration::from_secs(300);

/// LinksCache: the last reading, read again in the background when it is old. Empty until the first one is in.
#[derive(Clone, Default)]
pub struct Cache(Arc<Mutex<(Option<Instant>, Vec<NetLink>)>>);

impl Cache {
    pub fn peek(&self, read: impl FnOnce() -> Vec<NetLink> + Send + 'static) -> Vec<NetLink> {
        let mut s = self.0.lock().unwrap();
        if s.0.is_none_or(|t| t.elapsed() > KEEP) {
            s.0 = Some(Instant::now());
            let me = self.clone();
            std::thread::spawn(move || {
                let l = read();
                me.0.lock().unwrap().1 = l;
            });
        }
        s.1.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_adapters_are_told_apart() {
        assert_eq!(kind_of_adapter("Intel(R) Wi-Fi 6E AX210", "Wi-Fi", 9, "Native 802.11"), Some(Kind::Wifi));
        assert_eq!(kind_of_adapter("Realtek PCIe 2.5GbE Family Controller", "Ethernet", 14, "802.3"), Some(Kind::Cable));
        assert_eq!(kind_of_adapter("Realtek USB GbE Family Controller", "Ethernet 2", 14, "802.3"), Some(Kind::UsbNet));
        assert_eq!(kind_of_adapter("USB4(TM) P2P Network Adapter", "Ethernet 3", 0, ""), Some(Kind::Usb4));
        assert_eq!(kind_of_adapter("Tailscale Tunnel", "Tailscale", 0, ""), None);
        assert_eq!(kind_of_adapter("Hyper-V Virtual Ethernet Adapter", "vEthernet (WSL)", 14, "802.3"), None);
        let one = r#"{"name":"Wi-Fi","desc":"Wireless","up":true,"bps":1200000000,"medium":9,"type":"","ips":["192.168.1.5"]}"#;
        let l = from_windows(one);
        assert_eq!((l[0].kind, l[0].mbps, l[0].ips.clone()), (Kind::Wifi, 1200, vec!["192.168.1.5".to_string()]));
        assert!(from_windows("").is_empty());
    }

    #[test]
    fn mac_ports_are_told_apart() {
        let t = "\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: x\n\nHardware Port: USB 10/100/1000 LAN\nDevice: en7\n\nHardware Port: Bluetooth PAN\nDevice: en9\n";
        let l = from_mac(t, &|d| if d == "en0" { vec!["10.0.0.5".into()] } else { vec![] });
        assert_eq!(l.iter().map(|x| (x.kind, x.up)).collect::<Vec<_>>(), [(Kind::Wifi, true), (Kind::UsbNet, false)]);
    }

    #[test]
    fn linux_links_come_from_sys() {
        let d = std::env::temp_dir().join(format!("ls-links-{}", std::process::id()));
        for (n, up) in [("wlan0", "up"), ("eth0", "down")] {
            std::fs::create_dir_all(d.join(n).join("device")).unwrap();
            std::fs::write(d.join(n).join("operstate"), format!("{up}\n")).unwrap();
        }
        std::fs::create_dir_all(d.join("docker0")).unwrap();
        let l = from_linux(&d, "3: wlan0    inet 192.168.1.7/24 brd x scope global wlan0");
        assert_eq!(l.iter().map(|x| (x.name.as_str(), x.kind, x.up, x.ips.len())).collect::<Vec<_>>(), [("eth0", Kind::Cable, false, 0), ("wlan0", Kind::Wifi, true, 1)]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_call_counts_as_wifi_by_its_own_link_or_when_nothing_else_is_up() {
        let l = |kind, up, ip: &str| NetLink { kind, name: String::new(), up, mbps: 0, ips: vec![ip.into()] };
        let both = [l(Kind::Wifi, true, "10.0.0.5"), l(Kind::Cable, true, "169.254.0.1")];
        assert!(on_wifi("10.0.0.5", &both) && !on_wifi("169.254.0.1", &both) && !on_wifi("100.64.0.1", &both) && !on_wifi("", &both));
        assert!(on_wifi("100.64.0.1", &both[..1]) && !on_wifi("100.64.0.1", &[]));
    }
}
