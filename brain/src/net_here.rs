// This computer's own network, as Bob-Net reads it (share-card.js tailscaleIps, homeIps, doorIps, sameNet; phone-access.js
// isTailscaleIp; bob-net-pair.js scanList and myName; links.js readLinks on Linux). Everything comes through `Machine`
// (its `nics`, `sys_links` and `host_name`), so tests pass a made-up computer and never read the real one. The real
// readers are here: getifaddrs on Linux and the Mac, GetAdaptersAddresses on Windows, as Node's os.networkInterfaces
// reads them. The Windows reader is unproven in our lab, as we have yet to test it on a Windows computer.

use crate::bob_net::{is_home_ip, is_tailscale_ip};
use crate::Machine;

/// One address of one network card, as os.networkInterfaces lists it (IPv4 only: Bob-Net reads nothing else).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nic {
    /// The card's name ("eth0", "Wi-Fi", "Ethernet 2").
    pub name: String,
    pub address: String,
    pub netmask: String,
    /// The loopback card (Node's `internal`).
    pub internal: bool,
}

impl Nic {
    pub fn new(name: &str, address: &str, netmask: &str) -> Nic {
        Nic { name: name.into(), address: address.into(), netmask: netmask.into(), internal: false }
    }
}

/// One card under /sys/class/net on Linux (links.js readLinks).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SysLink {
    pub name: String,
    /// A device behind it (/sys/class/net/<name>/device): not a bridge, a tunnel or a container's.
    pub device: bool,
    /// Where device/subsystem points ("../../bus/usb", "../../bus/thunderbolt").
    pub subsystem: String,
    pub wireless: bool,
    pub operstate: String,
    pub speed: String,
}

/// What /sys tells about this computer's links on Linux: the cards, and whether any Thunderbolt device is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SysNet {
    pub links: Vec<SysLink>,
    pub thunderbolt: bool,
}

/// A computer with no network at all (the test default).
pub fn none() -> Vec<Nic> {
    vec![]
}

/// The test default for /sys: nothing there.
pub fn no_sys() -> SysNet {
    SysNet::default()
}

fn plain_ip(a: &str) -> &str {
    if a.len() >= 7 && a[..7].eq_ignore_ascii_case("::ffff:") {
        &a[7..]
    } else {
        a
    }
}

fn quad(a: &str) -> Option<u32> {
    let p: Vec<&str> = a.split('.').collect();
    if p.len() != 4 {
        return None;
    }
    let mut n: u32 = 0;
    for s in p {
        if !(1..=3).contains(&s.len()) || !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let v: u32 = s.parse().ok().filter(|v| *v <= 255)?;
        n = (n << 8) | v;
    }
    Some(n)
}

/// share-card.js sameNet: both addresses on the network the mask names.
pub fn same_net(a: &str, b: &str, mask: &str) -> bool {
    matches!((quad(plain_ip(a)), quad(plain_ip(b)), quad(mask)), (Some(x), Some(y), Some(m)) if x & m == y & m)
}

/// share-card.js isLinkLocal: 169.254.x.x.
pub fn is_link_local(a: &str) -> bool {
    plain_ip(a).starts_with("169.254.")
}

/// share-card.js tailscaleIps: this computer's own Tailscale addresses.
pub fn tailscale_ips(m: &Machine) -> Vec<String> {
    (m.nics)().into_iter().filter(|n| is_tailscale_ip(&n.address)).map(|n| n.address).collect()
}

/// share-card.js homeIps: this computer's own home-network addresses, with their masks.
pub fn home_ips(nics: &[Nic]) -> Vec<Nic> {
    nics.iter().filter(|n| !n.internal && is_home_ip(&n.address)).map(|n| Nic { netmask: if n.netmask.is_empty() { "255.255.255.0".into() } else { n.netmask.clone() }, ..n.clone() }).collect()
}

/// share-card.js VIRTUAL_NIC: /virtualbox|vbox|host-only|hyper-v|vethernet|vmware|vmnet|\bwsl|docker|^veth|^virbr|^br-/i.
fn virtual_nic(said: &str) -> bool {
    let s = said.to_lowercase();
    let word_wsl = s.match_indices("wsl").any(|(i, _)| i == 0 || !s[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'));
    ["virtualbox", "vbox", "host-only", "hyper-v", "vethernet", "vmware", "vmnet", "docker"].iter().any(|w| s.contains(w)) || word_wsl || s.starts_with("veth") || s.starts_with("virbr") || s.starts_with("br-")
}

/// share-card.js doorIps: the home addresses Bob-Net's door listens on: never a virtual machine's or WSL's own card,
/// VirtualBox's host-only block, or the 169.254 address Tailscale's own card gives itself. `descs` are the Windows
/// cards' descriptions by name (readNicDescs), empty elsewhere.
pub fn door_ips(nics: &[Nic], descs: &[(String, String)]) -> Vec<Nic> {
    let mut names: Vec<&str> = vec![];
    for n in nics {
        if !names.contains(&n.name.as_str()) {
            names.push(&n.name);
        }
    }
    let mut out = vec![];
    for name in names {
        let desc = descs.iter().find(|(k, _)| k == name).map(|(_, d)| d.as_str()).unwrap_or("");
        let said = format!("{name} {desc}");
        if virtual_nic(&said) {
            continue;
        }
        let low = said.to_lowercase();
        let mine: Vec<Nic> = nics.iter().filter(|n| n.name == name).cloned().collect();
        for m in home_ips(&mine) {
            let tunnel = m.address.starts_with("169.254.") && ["tailscale", "wireguard", "wintun"].iter().any(|w| low.contains(w));
            if !m.address.starts_with("192.168.56.") && !tunnel {
                out.push(m);
            }
        }
    }
    out
}

/// bob-net-pair.js scanList: the addresses to knock on for one home network: its own /24 at most, never this computer.
pub fn scan_list(address: &str, netmask: &str) -> Vec<String> {
    let q: Vec<f64> = address.split('.').map(crate::js::str_number).collect();
    let mask = if netmask.is_empty() { "255.255.255.0" } else { netmask };
    let m: Vec<f64> = mask.split('.').map(crate::js::str_number).collect();
    if q.len() != 4 || m.len() != 4 || q.iter().any(|x| !(*x >= 0.0 && *x <= 255.0)) {
        return vec![];
    }
    // JavaScript's & works on 32-bit whole numbers (NaN reads as 0).
    let i32of = |x: f64| if x.is_finite() { x.trunc() as i64 as i32 } else { 0 };
    let m3 = i32of(m[3]) & 255;
    let q3 = i32of(q[3]);
    let t = |x: f64| crate::js::num_text(x);
    (1..255).filter(|x| *x != q3 && (x & m3) == (q3 & m3)).map(|x| format!("{}.{}.{}.{x}", t(q[0]), t(q[1]), t(q[2]))).collect()
}

/// bob-net-pair.js myName: this Bob's name on Bob-Net, the computer's name before its first dot, or "Bob".
pub fn my_name(m: &Machine) -> String {
    let first = m.host_name.split('.').next().unwrap_or("");
    let s: String = first.chars().filter(|c| !(('\u{0}'..='\u{1f}').contains(c) || "<>\"'`".contains(*c))).collect();
    let s = crate::js::slice(crate::js::trim(&s), 40);
    if s.is_empty() {
        "Bob".into()
    } else {
        s
    }
}

// ---------------------------------------------------------------- the real readers

/// os.networkInterfaces, IPv4 only.
#[cfg(unix)]
pub fn read_nics() -> Vec<Nic> {
    let mut out = vec![];
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list that freeifaddrs gives back; every pointer read here is checked for null first.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut p = head;
        while !p.is_null() {
            let a = &*p;
            if !a.ifa_addr.is_null() && (*a.ifa_addr).sa_family as i32 == libc::AF_INET {
                let ip = &*(a.ifa_addr as *const libc::sockaddr_in);
                let address = std::net::Ipv4Addr::from(u32::from_be(ip.sin_addr.s_addr)).to_string();
                let netmask = if a.ifa_netmask.is_null() {
                    String::new()
                } else {
                    let m = &*(a.ifa_netmask as *const libc::sockaddr_in);
                    std::net::Ipv4Addr::from(u32::from_be(m.sin_addr.s_addr)).to_string()
                };
                let name = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
                out.push(Nic { name, address, netmask, internal: a.ifa_flags & (libc::IFF_LOOPBACK as u32) != 0 });
            }
            p = a.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

/// os.networkInterfaces on Windows: each card's friendly name and its IPv4 addresses.
#[cfg(windows)]
pub fn read_nics() -> Vec<Nic> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut out = vec![];
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 32 * 1024;
    for _ in 0..4 {
        // u64 words keep the list aligned for the structures inside it.
        let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
        let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        // SAFETY: the buffer holds `size` bytes; the call writes a list of adapters into it and says how much it needs.
        let r = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), head, &mut size) };
        if r == 111 {
            continue; // ERROR_BUFFER_OVERFLOW: `size` now says how much
        }
        if r != 0 {
            return out;
        }
        let wide = |p: *const u16| -> String {
            if p.is_null() {
                return String::new();
            }
            // SAFETY: a null-terminated wide string from the adapter list, read up to its end.
            unsafe {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
            }
        };
        let mut a = head;
        while !a.is_null() {
            // SAFETY: each entry and each address hangs off the list the call wrote into `buf`, which is still alive.
            unsafe {
                let ad = &*a;
                let name = wide(ad.FriendlyName);
                let internal = ad.IfType == 24; // IF_TYPE_SOFTWARE_LOOPBACK
                let mut u = ad.FirstUnicastAddress;
                while !u.is_null() {
                    let ua = &*u;
                    let sa = ua.Address.lpSockaddr;
                    if !sa.is_null() && (*sa).sa_family == AF_INET {
                        let sin = &*(sa as *const SOCKADDR_IN);
                        let address = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.S_un.S_addr)).to_string();
                        let bits = ua.OnLinkPrefixLength.min(32) as u32;
                        let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
                        out.push(Nic { name: name.clone(), address, netmask: std::net::Ipv4Addr::from(mask).to_string(), internal });
                    }
                    u = ua.Next;
                }
                a = ad.Next;
            }
        }
        return out;
    }
    out
}

#[cfg(not(any(unix, windows)))]
pub fn read_nics() -> Vec<Nic> {
    vec![]
}

/// links.js readLinks on Linux: the cards under /sys/class/net, and whether /sys/bus/thunderbolt/devices has any.
pub fn read_sys() -> SysNet {
    let mut links = vec![];
    if let Ok(dir) = std::fs::read_dir("/sys/class/net") {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            let read = |f: &str| std::fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
            links.push(SysLink {
                device: p.join("device").exists(),
                subsystem: std::fs::read_link(p.join("device").join("subsystem")).map(|l| l.to_string_lossy().into_owned()).unwrap_or_default(),
                wireless: p.join("wireless").exists(),
                operstate: read("operstate"),
                speed: read("speed"),
                name,
            });
        }
    }
    let thunderbolt = std::fs::read_dir("/sys/bus/thunderbolt/devices").map(|d| d.count() > 0).unwrap_or(false);
    SysNet { links, thunderbolt }
}

/// os.hostname().
#[cfg(unix)]
pub fn read_host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: gethostname writes at most buf.len() bytes into buf.
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r != 0 {
        return String::new();
    }
    let n = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// os.hostname() on Windows: the computer's DNS host name.
#[cfg(windows)]
pub fn read_host_name() -> String {
    use windows_sys::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
    let mut buf = [0u16; 256];
    let mut n: u32 = buf.len() as u32;
    // SAFETY: the buffer holds n wide characters; the call writes the name and its length.
    let ok = unsafe { GetComputerNameExW(ComputerNameDnsHostname, buf.as_mut_ptr(), &mut n) };
    if ok == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

#[cfg(not(any(unix, windows)))]
pub fn read_host_name() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_and_door_addresses_are_read_as_share_card_reads_them() {
        let nics = vec![
            Nic { internal: true, ..Nic::new("lo", "127.0.0.1", "255.0.0.0") },
            Nic::new("eth0", "192.0.2.10", "255.255.255.0"),
            Nic::new("wlan0", "192.168.1.20", ""),
            Nic::new("vboxnet0", "192.168.57.1", "255.255.255.0"),
            Nic::new("Ethernet 3", "192.168.56.1", "255.255.255.0"),
            Nic::new("Ethernet 4", "169.254.3.4", "255.255.0.0"),
            Nic::new("tailscale0", "100.64.0.1", "255.255.255.255"),
        ];
        let home: Vec<String> = home_ips(&nics).iter().map(|n| format!("{}/{}", n.address, n.netmask)).collect();
        assert_eq!(home, ["192.168.1.20/255.255.255.0", "192.168.57.1/255.255.255.0", "192.168.56.1/255.255.255.0", "169.254.3.4/255.255.0.0"]);
        let descs = vec![("Ethernet 4".to_string(), "Tailscale Tunnel".to_string())];
        let door: Vec<String> = door_ips(&nics, &descs).iter().map(|n| n.address.clone()).collect();
        assert_eq!(door, ["192.168.1.20"], "virtual cards, VirtualBox's block and Tailscale's own 169.254 are left out");
        assert!(virtual_nic("vEthernet (WSL)") && virtual_nic("wsl0") && !virtual_nic("newsletter"));
    }

    #[test]
    fn networks_and_scans_are_worked_out_as_node_does() {
        assert!(same_net("192.168.1.20", "::ffff:192.168.1.99", "255.255.255.0"));
        assert!(!same_net("192.168.1.20", "192.168.2.99", "255.255.255.0"));
        let l = scan_list("192.168.1.20", "255.255.255.0");
        assert_eq!((l.len(), l[0].as_str(), l.contains(&"192.168.1.20".to_string())), (253, "192.168.1.1", false));
        assert_eq!(scan_list("10.0.0.5", "255.255.255.252"), ["10.0.0.4", "10.0.0.6", "10.0.0.7"]);
        assert_eq!(scan_list("10.0.0.5", "255.255.0.0").len(), 253, "a wider network still only scans its own /24");
        assert!(scan_list("10.0.0", "").is_empty());
        let mut m = Machine::test();
        m.host_name = "desk.example.lan".into();
        assert_eq!(my_name(&m), "desk");
        m.host_name = "<'>".into();
        assert_eq!(my_name(&m), "Bob");
    }
}
