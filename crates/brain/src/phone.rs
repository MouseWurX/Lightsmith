// Phone access (Settings, Devices: Pair a phone): lets a phone, or a paired device on the Mesh, reach this computer's
// Lightsmith over Tailscale (and the home network, unless that is switched off) with a passcode. Off unless turned on.
// Bob's phone-access.js and firewall.js, and server.js's /api/phone-access routes.
//
// The settings are config.json's "remote" keys, as Bob kept them: enabled, passcode (locked with Locked secrets),
// hosts (the addresses a phone may use, Tailscale only), homeNet. bob-core's door (crates/core/src/door.rs) reads them through
// `door_conf`: it listens on this computer's Tailscale and home addresses while the door is on, and lets a request in
// only with the passcode's cookie (POST /login, the same cookie Bob's Mesh peers ask for).
//
// The firewall: Windows blocks other computers from the port until a rule lets them in. On a click, one inbound rule is
// added as administrator (Windows asks first; nothing changes on No): TCP on the app's port and the lent card's port,
// from Tailscale's range, plus the home network when that is on, and a UDP half on the card port. macOS asks by itself;
// on Linux the panel shows the one line to run when ufw or firewalld is on.

use crate::mesh::{self, HomeIp};
use crate::{js, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::time::Duration;

pub const MIN_PASSCODE: usize = 6;
pub const RULE: &str = "Lightsmith (Tailscale only)";
pub const TAILSCALE_RANGE: &str = "100.64.0.0/10";
/// A lent graphics card's gate (Mesh, Lend my card).
pub const CARD_PORT: u16 = 50052;
/// Put at the start of the description of a block rule switched off here, so Remove can switch exactly those back on.
pub const MARK: &str = "[Switched off by Lightsmith] ";

/// What bob-core's door tells the routes: whether it listens beyond this computer now, and a nudge to look again
/// after the settings changed. Set by bob-core; with none set (tests, a brain with no door) the door is never live.
pub trait Door: Send + Sync {
    fn live(&self) -> bool;
    fn apply(&self);
}

/// Home network access: on unless someone switched it off (an off counts only when it was chosen).
pub fn home_net_on(r: Option<&Value>) -> bool {
    let r = r.cloned().unwrap_or(Value::Null);
    r["homeNet"] != false || r["homeNetChosen"] != true
}

fn ts_name_ok(name: &str) -> bool {
    let Some(base) = name.strip_suffix(".ts.net") else { return false };
    !base.is_empty() && name.len() <= 253 && base.split('.').all(|l| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'))
}

/// "100.101.102.103:7777" or "my-pc.tail1234.ts.net:7777": what a phone sends as Host, checked against `port`.
pub fn clean_host(h: &str, port: u16) -> Option<String> {
    let mut s = h.trim().to_ascii_lowercase();
    for p in ["http://", "https://"] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.to_string();
        }
    }
    let s = s.trim_end_matches('/').trim_end_matches('.').to_string();
    let (name, p) = match s.rsplit_once(':') {
        Some((n, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => (n.to_string(), p.parse::<u32>().ok()?),
        _ => (s.clone(), port as u32),
    };
    if p != port as u32 {
        return None;
    }
    (mesh::is_tailscale_ip(&name) || ts_name_ok(&name)).then(|| format!("{name}:{p}"))
}

/// Where the tailscale program is: its installer's folder on Windows, inside the Tailscale app or Homebrew's folder on
/// a Mac, the PATH elsewhere.
pub fn tailscale_exe(platform: &str, exists: &dyn Fn(&Path) -> bool) -> String {
    match platform {
        "win32" => r"C:\Program Files\Tailscale\tailscale.exe".into(),
        "darwin" => ["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"].into_iter().find(|f| exists(Path::new(f))).unwrap_or("tailscale").into(),
        _ => "tailscale".into(),
    }
}

/// This computer's Tailscale addresses (100.64.0.0/10), from its own network list.
pub fn tailscale_ips(b: &Brain) -> Vec<String> {
    mesh::own_ipv4s(b).into_iter().map(|m| m.address).filter(|a| mesh::is_tailscale_ip(a)).collect()
}

/// This computer's home-network addresses, with their masks.
pub fn door_ips(b: &Brain) -> Vec<HomeIp> {
    mesh::home_ips(b)
}

/// The addresses a phone can use: the Tailscale name (when the tailscale program says it, 3 seconds at most), then the
/// Tailscale addresses, each with the port.
pub fn find_addresses(b: &Brain, port: u16) -> Vec<String> {
    let exe = tailscale_exe(&b.machine.platform, &|p| p.is_file());
    let name = b
        .outside
        .run(&exe, &["status".into(), "--json".into(), "--self=true".into(), "--peers=false".into()], Duration::from_secs(3))
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| js::string(v.pointer("/Self/DNSName")).trim_end_matches('.').to_string())
        .unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for h in std::iter::once(name).filter(|n| !n.is_empty()).chain(tailscale_ips(b)) {
        if let Some(c) = clean_host(&h, port) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

/// Eight digits, easy to type on a phone.
pub fn new_passcode() -> String {
    let b = crate::vault::random_bytes(8);
    let n = u64::from_le_bytes(b.try_into().unwrap_or([7; 8]));
    (10_000_000 + n % 90_000_000).to_string()
}

fn port_of(cfg: &Value) -> u16 {
    cfg["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(crate::home_find::PORT)
}

/// What Settings shows. The passcode itself never goes back, only whether one is set.
pub fn phone_view(cfg: &Value, passcode: &str) -> Value {
    let r = cfg.get("remote").cloned().unwrap_or(Value::Null);
    json!({ "enabled": r["enabled"] == true, "homeNet": home_net_on(Some(&r)), "passcodeSet": js::len16(passcode) >= MIN_PASSCODE, "hosts": r.get("hosts").cloned().unwrap_or(json!([])), "port": port_of(cfg) })
}

/// A change from Settings, checked: the "remote" object to save, or why not. `passcode` is the saved one, opened.
pub fn clean_phone_patch(cfg: &Value, passcode: &str, b: &Value, home: &[HomeIp]) -> Result<Value, String> {
    let cur = cfg.get("remote").cloned().unwrap_or(Value::Null);
    let port = port_of(cfg);
    let mut enabled = cur["enabled"] == true;
    let mut home_net = home_net_on(Some(&cur));
    let mut chosen = cur["homeNetChosen"] == true;
    let mut pass = passcode.to_string();
    let mut hosts: Vec<Value> = cur["hosts"].as_array().cloned().unwrap_or_default();
    if let Some(h) = b.get("homeNet") {
        home_net = h != &Value::Bool(false);
        chosen = true;
    }
    if let Some(p) = b.get("passcode") {
        let p = js::trim(&js::string_or_empty(Some(p))).to_string();
        if js::len16(&p) < MIN_PASSCODE || js::len16(&p) > 64 {
            return Err(format!("The passcode needs at least {MIN_PASSCODE} characters."));
        }
        pass = p;
    }
    if let Some(h) = b.get("hosts") {
        let list: Vec<Value> = match h {
            Value::Array(a) => a.clone(),
            Value::Null => vec![],
            v => vec![v.clone()],
        };
        let mut clean: Vec<String> = Vec::new();
        for x in list.iter().filter_map(|x| clean_host(&js::string_or_empty(Some(x)), port)) {
            if !clean.contains(&x) {
                clean.push(x);
            }
        }
        hosts = clean.into_iter().take(8).map(Value::from).collect();
    }
    if let Some(e) = b.get("enabled") {
        enabled = e == &Value::Bool(true);
        if enabled && js::len16(&pass) < MIN_PASSCODE {
            return Err("Set a passcode first.".into());
        }
        if enabled && hosts.is_empty() && !(home_net && !home.is_empty()) {
            return Err(if home_net {
                "No Tailscale address and no home network was found. Check that the network cable is in, or that Tailscale is connected.".into()
            } else {
                "No Tailscale address was found. Check that Tailscale is installed and connected. On a home network without Tailscale, turn on Home network access first.".into()
            });
        }
    }
    let mut r = Map::new();
    r.insert("enabled".into(), json!(enabled));
    r.insert("homeNet".into(), json!(home_net));
    if chosen {
        r.insert("homeNetChosen".into(), json!(true));
    }
    r.insert("passcode".into(), json!(pass));
    r.insert("hosts".into(), Value::Array(hosts));
    r.insert("bindAddress".into(), cur.get("bindAddress").filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!("0.0.0.0")));
    Ok(Value::Object(r))
}

/// The door as bob-core reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DoorConf {
    /// Enabled with a passcode of 6 or more characters.
    pub on: bool,
    pub home_net: bool,
    pub port: u16,
    /// The addresses a phone may use as Host (Tailscale only).
    pub hosts: Vec<String>,
    /// The passcode, opened.
    pub passcode: String,
    /// The cookie's value: sha256("bob:" + passcode + ":" + home folder), as Bob made it, so paired devices that logged
    /// in to Bob stay in.
    pub token: String,
}

pub fn auth_token(passcode: &str, agent_dir: &str) -> String {
    crate::hash::sha256_hex(format!("bob:{passcode}:{agent_dir}").as_bytes())
}

pub fn door_conf(b: &Brain) -> DoorConf {
    let raw = mesh::raw_config(b);
    let passcode = mesh::passcodes(&raw, &b.locked_box()).1;
    let r = raw.get("remote").cloned().unwrap_or(Value::Null);
    let on = r["enabled"] == true && js::len16(&passcode) >= MIN_PASSCODE;
    DoorConf {
        on,
        home_net: on && home_net_on(Some(&r)),
        port: port_of(&raw),
        hosts: r["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect(),
        token: auth_token(&passcode, &b.home.agent_dir.to_string_lossy()),
        passcode,
    }
}

// ---------------------------------------------------------------- the firewall

fn ps(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The rule needs the home network too: with Home network access on (phone access), or while this computer lends its
/// graphics card with the home network first.
pub fn firewall_home(cfg: &Value, remote_home: bool) -> bool {
    remote_home || (cfg.pointer("/share/lendCard") == Some(&Value::Bool(true)) && cfg.pointer("/share/homeNet") != Some(&Value::Bool(false)))
}

/// The commands run as administrator: replace the rule (so a changed port is picked up), and switch off the block rules
/// Windows made for this program if its "allow this app" prompt was once answered Cancel (marked with MARK, never
/// deleted; Remove switches them back on).
pub fn rule_script(port: u16, exe: &str, home: bool) -> String {
    let from = if home { format!("{TAILSCALE_RANGE},LocalSubnet") } else { TAILSCALE_RANGE.to_string() };
    let why = format!("Added by Lightsmith when you pressed \"{}\". Lets your other devices reach Lightsmith over Tailscale{}.", if home { "Allow Tailscale and the home network through the firewall" } else { "Allow Tailscale through the firewall" }, if home { " and this home network" } else { " only" });
    let mut lines = vec![
        format!("Get-NetFirewallRule -DisplayName {} -ErrorAction SilentlyContinue | Remove-NetFirewallRule", ps(RULE)),
        format!("New-NetFirewallRule -DisplayName {} -Description {} -Direction Inbound -Action Allow -Protocol TCP -LocalPort {port},{CARD_PORT} -RemoteAddress {from} -Profile Any | Out-Null", ps(RULE), ps(&why)),
        format!("New-NetFirewallRule -DisplayName {} -Description {} -Direction Inbound -Action Allow -Protocol UDP -LocalPort {CARD_PORT} -RemoteAddress {from} -Profile Any | Out-Null", ps(RULE), ps("Added by Lightsmith for a lent graphics card's fast link. UDP on the card port only.")),
    ];
    if !exe.is_empty() {
        lines.push(format!("Get-NetFirewallApplicationFilter -Program {} -ErrorAction SilentlyContinue | Get-NetFirewallRule | Where-Object {{ $_.Direction -eq 'Inbound' -and $_.Action -eq 'Block' -and $_.Enabled -eq 'True' }} | ForEach-Object {{ Set-NetFirewallRule -Name $_.Name -Enabled False -Description ({} + $_.Description) }}", ps(exe), ps(MARK)));
    }
    lines.join("; ")
}

pub fn remove_script() -> String {
    [
        format!("Get-NetFirewallRule -DisplayName {} -ErrorAction SilentlyContinue | Remove-NetFirewallRule", ps(RULE)),
        format!("Get-NetFirewallRule -Direction Inbound -Action Block -ErrorAction SilentlyContinue | Where-Object {{ $_.Description -like {} }} | ForEach-Object {{ Set-NetFirewallRule -Name $_.Name -Enabled True -Description $_.Description.Substring({}) }}", ps(&format!("{MARK}*")), MARK.chars().count()),
    ]
    .join("; ")
}

/// PowerShell's -EncodedCommand: the script as UTF-16LE, in base64.
pub fn encode(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    crate::storybook::base64(&bytes)
}

/// netsh's answer, one section per rule (its name line, then a line of dashes); the whole answer when there is none.
pub fn rule_sections(out: &str) -> Vec<(String, String, bool)> {
    let text = out.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let dashes = |l: &str| l.trim_end().len() >= 10 && l.trim_end().bytes().all(|c| c == b'-');
    let starts: Vec<usize> = (0..lines.len()).filter(|&i| !lines[i].trim().is_empty() && lines.get(i + 1).is_some_and(|n| dashes(n))).collect();
    if starts.is_empty() {
        return vec![(out.to_string(), out.to_string(), true)];
    }
    starts.iter().enumerate().map(|(k, &s)| (lines[s].to_string(), lines[s..starts.get(k + 1).copied().unwrap_or(lines.len())].join("\n"), false)).collect()
}

fn has_word(body: &str, w: &str) -> bool {
    body.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x.eq_ignore_ascii_case(w))
}

/// Whether the rule is there (reading the rules needs no administrator).
pub fn firewall_state(platform: &str, port: u16, home: bool, run: &dyn Fn(&str, &[&str]) -> Option<String>) -> Value {
    match platform {
        "darwin" => json!({ "os": "mac", "canAdd": false, "note": "mac" }),
        "win32" => {
            let r = run("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={RULE}"), "verbose"]);
            let out = r.clone().unwrap_or_default();
            let mine: Vec<String> = rule_sections(&out).into_iter().filter(|(head, _, whole)| *whole || head.contains(RULE)).map(|x| x.1).collect();
            let has = |w: &str| mine.iter().any(|b| has_word(b, w));
            let here = r.is_some() && has(&port.to_string());
            let card = CARD_PORT.to_string();
            let behind = here && (!has(&card) || (home && !mine.iter().any(|b| b.to_ascii_lowercase().contains("localsubnet"))) || !mine.iter().any(|b| has_word(b, "UDP") && has_word(b, &card)));
            json!({ "os": "win", "canAdd": true, "ruleHere": here && !behind, "behind": behind, "otherPort": r.is_some() && !here, "home": home, "udp": true })
        }
        _ => {
            let ufw = run("systemctl", &["is-active", "--quiet", "ufw"]).is_some();
            let fwd = !ufw && run("systemctl", &["is-active", "--quiet", "firewalld"]).is_some();
            let which = if ufw { "ufw" } else if fwd { "firewalld" } else { "" };
            let net = "<your home network, like 192.168.x.0/24>";
            let line = match which {
                "ufw" => {
                    let mut l = format!("sudo ufw allow in on tailscale0 to any port {port},{CARD_PORT} proto tcp");
                    if home {
                        l += &format!(" && sudo ufw allow from {net} to any port {port},{CARD_PORT} proto tcp");
                    }
                    l += &format!(" && sudo ufw allow in on tailscale0 to any port {CARD_PORT} proto udp");
                    if home {
                        l += &format!(" && sudo ufw allow from {net} to any port {CARD_PORT} proto udp");
                    }
                    l
                }
                "firewalld" => {
                    let rule = |p: u16, proto: &str| format!("sudo firewall-cmd --permanent --add-rich-rule='rule family=\"ipv4\" source address=\"{TAILSCALE_RANGE}\" port port=\"{p}\" protocol=\"{proto}\" accept'");
                    format!("{} && {} && {} && sudo firewall-cmd --reload", rule(port, "tcp"), rule(CARD_PORT, "tcp"), rule(CARD_PORT, "udp"))
                }
                _ => String::new(),
            };
            json!({ "os": "linux", "canAdd": false, "firewall": which, "line": line })
        }
    }
}

fn runner(b: &Brain) -> impl Fn(&str, &[&str]) -> Option<String> + '_ {
    move |f: &str, a: &[&str]| b.outside.run(f, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Duration::from_secs(120))
}

/// Adds (or removes) the rule as administrator: Windows shows its prompt. { ok, why }.
pub fn change_rule(platform: &str, port: u16, add: bool, exe: &str, home: bool, run: &dyn Fn(&str, &[&str]) -> Option<String>) -> Value {
    if platform != "win32" {
        return json!({ "ok": false, "why": "Only Windows needs this." });
    }
    let inner = encode(&if add { rule_script(port, exe, home) } else { remove_script() });
    let outer = format!("$p = Start-Process -FilePath powershell.exe -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{inner}'; exit $p.ExitCode");
    let ran = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &outer]).is_some();
    let st = firewall_state(platform, port, home, run);
    let here = st["ruleHere"] == true;
    if add && !here {
        return json!({ "ok": false, "why": if ran { "Windows didn't add the rule." } else { "Windows didn't add the rule. If Windows asked and the answer was No, nothing changed." } });
    }
    if !add && here {
        return json!({ "ok": false, "why": "Windows didn't remove the rule." });
    }
    json!({ "ok": true })
}

// ---------------------------------------------------------------- the routes

fn live(b: &Brain) -> bool {
    b.door.get().is_some_and(|d| d.live())
}

fn full_view(b: &Brain, cfg: &Value, passcode: &str, found: &[String]) -> Value {
    let port = port_of(cfg);
    let remote_home = cfg.pointer("/remote/enabled") == Some(&Value::Bool(true)) && js::len16(passcode) >= MIN_PASSCODE && home_net_on(cfg.get("remote"));
    let mut v = phone_view(cfg, passcode);
    v["found"] = json!(found);
    v["home"] = json!(door_ips(b).iter().take(4).map(|m| format!("{}:{port}", m.address)).collect::<Vec<_>>());
    v["live"] = json!(live(b));
    v["firewall"] = firewall_state(&b.machine.platform, port, firewall_home(cfg, remote_home), &runner(b));
    v
}

/// GET /api/phone-access. Only on this computer.
pub fn get_phone(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Phone access can only be changed on this computer.");
    }
    let raw = mesh::raw_config(b);
    let passcode = mesh::passcodes(&raw, &b.locked_box()).1;
    let found = find_addresses(b, port_of(&raw));
    Reply::ok(full_view(b, &raw, &passcode, &found))
}

/// POST /api/phone-access { enabled, homeNet, passcode, newPasscode, hosts }: saves the "remote" keys and opens or
/// closes the door at once. A passcode made here is shown once, in this answer.
pub fn post_phone(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Phone access can only be changed on this computer.");
    }
    let raw = mesh::raw_config(b);
    let bx = b.locked_box();
    let passcode = mesh::passcodes(&raw, &bx).1;
    let port = port_of(&raw);
    let found = find_addresses(b, port);
    let mut body = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut made = String::new();
    if body["newPasscode"] == true {
        made = new_passcode();
        body["passcode"] = json!(made);
    }
    let saved_hosts = raw.pointer("/remote/hosts").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if body["enabled"] == true && !saved_hosts && body.get("hosts").is_none() {
        body["hosts"] = json!(found);
    }
    let home = door_ips(b);
    let remote = match clean_phone_patch(&raw, &passcode, &body, &home) {
        Ok(r) => r,
        Err(e) => return Reply::err(400, &e),
    };
    let out = match mesh::with_key(&raw, "remote", &remote, mesh::lock_secrets(&b.cfg()), &bx) {
        Ok(v) => v,
        Err(e) => return Reply::err(500, &e),
    };
    if let Err(e) = mesh::write_config(&b.home.config_file, &out) {
        return Reply::err(500, &format!("config.json couldn't be saved ({e}); nothing was changed."));
    }
    let new_code = !made.is_empty() || body.get("passcode").is_some();
    crate::logbook::log(
        &b.cfg(),
        "settings",
        &format!(
            "phone access: {}{}, {} address(es){}",
            if remote["enabled"] == true { "on" } else { "off" },
            if remote["homeNet"] == true { ", home network too" } else { "" },
            remote["hosts"].as_array().map_or(0, Vec::len),
            if new_code { ", new passcode" } else { "" }
        ),
    );
    if let Some(d) = b.door.get() {
        d.apply();
    }
    let opened = js::string(remote.get("passcode"));
    let mut v = full_view(b, &out, &opened, &found);
    if !made.is_empty() {
        v["passcode"] = json!(made);
    }
    v["restart"] = json!(false);
    Reply::ok(v)
}

/// POST /api/phone-access/firewall { add }: adds (or with add false, removes) the rule. Only on this computer.
pub fn post_firewall(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The firewall can only be changed on this computer.");
    }
    let add = c.body.as_ref().and_then(|v| v.get("add")) != Some(&Value::Bool(false));
    let raw = mesh::raw_config(b);
    let passcode = mesh::passcodes(&raw, &b.locked_box()).1;
    let port = port_of(&raw);
    let remote_home = raw.pointer("/remote/enabled") == Some(&Value::Bool(true)) && js::len16(&passcode) >= MIN_PASSCODE && home_net_on(raw.get("remote"));
    let home = firewall_home(&raw, remote_home);
    let exe = if b.machine.platform == "win32" { std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default() } else { String::new() };
    let run = runner(b);
    let mut r = change_rule(&b.machine.platform, port, add, &exe, home, &run);
    crate::logbook::log(&b.cfg(), "settings", &format!("firewall rule {} (your click): {}", if add { "add" } else { "remove" }, if r["ok"] == true { "done".to_string() } else { js::string(r.get("why")) }));
    r["firewall"] = firewall_state(&b.machine.platform, port, home, &run);
    Reply::ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_tailscale_addresses_on_this_port() {
        assert_eq!(clean_host("100.101.102.103", 7777).as_deref(), Some("100.101.102.103:7777"));
        assert_eq!(clean_host("HTTP://My-PC.tail1234.ts.net:7777/", 7777).as_deref(), Some("my-pc.tail1234.ts.net:7777"));
        assert_eq!(clean_host("100.101.102.103:7778", 7777), None);
        assert_eq!(clean_host("192.168.1.5:7777", 7777), None);
        assert_eq!(clean_host("100.200.1.1:7777", 7777), None);
        assert_eq!(clean_host("evil.example.com:7777", 7777), None);
    }

    #[test]
    fn home_network_access_is_on_unless_chosen_off() {
        assert!(home_net_on(None));
        assert!(home_net_on(Some(&json!({ "homeNet": false }))));
        assert!(!home_net_on(Some(&json!({ "homeNet": false, "homeNetChosen": true }))));
    }

    #[test]
    fn a_patch_is_checked_before_it_is_saved() {
        let cfg = json!({ "port": 7777, "remote": { "enabled": false, "hosts": [] } });
        let home = [HomeIp { address: "192.168.1.5".into(), netmask: "255.255.255.0".into() }];
        assert_eq!(clean_phone_patch(&cfg, "", &json!({ "enabled": true }), &home).unwrap_err(), "Set a passcode first.");
        assert!(clean_phone_patch(&cfg, "", &json!({ "passcode": "12345" }), &home).unwrap_err().contains("at least 6"));
        let r = clean_phone_patch(&cfg, "", &json!({ "passcode": " 12345678 ", "enabled": true, "hosts": ["100.64.0.9", "bad", "100.64.0.9:7777"] }), &home).unwrap();
        assert_eq!(r["passcode"], "12345678");
        assert_eq!(r["hosts"], json!(["100.64.0.9:7777"]));
        assert_eq!(r["enabled"], true);
        assert_eq!(r["bindAddress"], "0.0.0.0");
        // No Tailscale address: the home network will do while it is on, and not when it was switched off.
        assert!(clean_phone_patch(&cfg, "12345678", &json!({ "enabled": true }), &home).is_ok());
        let off = clean_phone_patch(&cfg, "12345678", &json!({ "enabled": true, "homeNet": false }), &home).unwrap_err();
        assert!(off.contains("No Tailscale address was found"));
        assert_eq!(clean_phone_patch(&cfg, "12345678", &json!({ "homeNet": false }), &[]).unwrap()["homeNetChosen"], true);
    }

    #[test]
    fn the_view_never_holds_the_passcode() {
        let v = phone_view(&json!({ "port": 7790, "remote": { "enabled": true, "passcode": "bx1:sealed", "hosts": ["100.64.0.9:7790"] } }), "12345678");
        assert_eq!(v, json!({ "enabled": true, "homeNet": true, "passcodeSet": true, "hosts": ["100.64.0.9:7790"], "port": 7790 }));
    }

    #[test]
    fn a_new_passcode_is_eight_digits() {
        let p = new_passcode();
        assert_eq!(p.len(), 8);
        assert!(p.bytes().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn the_cookie_matches_bobs() {
        // sha256("bob:12345678:/home/a/Bob"), as Node's crypto makes it.
        assert_eq!(auth_token("12345678", "/home/a/Bob"), crate::hash::sha256_hex(b"bob:12345678:/home/a/Bob"));
        assert_eq!(auth_token("x", "y").len(), 64);
    }

    #[test]
    fn the_windows_rule_is_read_from_netsh() {
        let netsh = "\r\nRule Name:                            Lightsmith (Tailscale only)\r\n----------------------------------------------------------------------\r\nLocalPort:                            7777,50052\r\nProtocol:                             TCP\r\nRemoteIP:                             100.64.0.0/10,LocalSubnet\r\n\r\nRule Name:                            Lightsmith (Tailscale only)\r\n----------------------------------------------------------------------\r\nLocalPort:                            50052\r\nProtocol:                             UDP\r\n";
        let st = firewall_state("win32", 7777, true, &|_: &str, _: &[&str]| Some(netsh.to_string()));
        assert_eq!((st["ruleHere"].clone(), st["behind"].clone()), (json!(true), json!(false)));
        let st = firewall_state("win32", 7790, false, &|_: &str, _: &[&str]| Some(netsh.to_string()));
        assert_eq!(st["otherPort"], true);
        let tcp_only = "Rule Name: Lightsmith (Tailscale only)\n----------\nLocalPort: 7777,50052\nProtocol: TCP\n";
        assert_eq!(firewall_state("win32", 7777, false, &|_: &str, _: &[&str]| Some(tcp_only.to_string()))["behind"], true);
        assert_eq!(firewall_state("win32", 7777, false, &|_: &str, _: &[&str]| None)["ruleHere"], false);
    }

    #[test]
    fn linux_shows_the_line_to_run_and_the_mac_asks_by_itself() {
        let ufw = firewall_state("linux", 7777, false, &|_: &str, a: &[&str]| a.contains(&"ufw").then(String::new));
        assert_eq!(ufw["firewall"], "ufw");
        assert!(ufw["line"].as_str().unwrap().starts_with("sudo ufw allow in on tailscale0 to any port 7777,50052 proto tcp"));
        let none = firewall_state("linux", 7777, false, &|_: &str, _: &[&str]| None);
        assert_eq!((none["firewall"].clone(), none["line"].clone()), (json!(""), json!("")));
        assert_eq!(firewall_state("darwin", 7777, false, &|_: &str, _: &[&str]| None)["canAdd"], false);
        assert_eq!(change_rule("linux", 7777, true, "", false, &|_: &str, _: &[&str]| None)["ok"], false);
    }

    #[test]
    fn the_admin_script_goes_inline_and_names_only_its_own_rule() {
        let s = rule_script(7777, r"C:\Apps\Lightsmith\bob-core.exe", true);
        assert!(s.contains("-LocalPort 7777,50052 -RemoteAddress 100.64.0.0/10,LocalSubnet"));
        assert!(s.contains("'C:\\Apps\\Lightsmith\\bob-core.exe'"));
        assert!(remove_script().contains(&format!("Substring({})", MARK.chars().count())));
        // UTF-16LE base64: "a" is 61 00.
        assert_eq!(encode("a"), "YQA=");
    }

    #[test]
    fn tailscale_is_found_where_each_system_keeps_it() {
        assert_eq!(tailscale_exe("win32", &|_| false), r"C:\Program Files\Tailscale\tailscale.exe");
        assert_eq!(tailscale_exe("darwin", &|p| p == Path::new("/opt/homebrew/bin/tailscale")), "/opt/homebrew/bin/tailscale");
        assert_eq!(tailscale_exe("linux", &|_| true), "tailscale");
    }
}
