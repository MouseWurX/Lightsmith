// The online side of the Security and privacy Hand (Bob's security-web.js): public-record research about a website,
// a link, an email sender or an internet address, and the breach list for a site the user uses. Only public
// sources: RDAP (the registration records that replaced WHOIS), DNS, certificate logs (crt.sh) and Have I Been
// Pwned's free breach list. Only with Web search on, like any other look-up, and never about private people.
//
// The web and DNS are reached through `Net`, so tests pass a fake. Wording differs from Bob's where his had emoji
// marks ("OK:", "Note:", "Warning:", "Danger:" instead).

use super::security_files::{link_signs, lookalike};
use super::web::Url;
use crate::js;
use serde_json::Value;

/// The web and DNS as the look-ups see them. The app's is `Real`; tests pass a fake.
pub trait Net: Send + Sync {
    /// A GET (redirects followed): status and body. Err when no answer came at all.
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<(u16, String), String>;
    /// One request whose redirect is not followed: status and its Location, for following a link hop by hop.
    fn hop(&self, url: &str) -> Result<(u16, Option<String>), String>;
    /// DNS records of one kind (A, MX, TXT or NS): A as addresses, MX as "priority name", TXT with its pieces joined.
    fn dns(&self, name: &str, kind: &str) -> Result<Vec<String>, String>;
}

const UA: &str = "Lightsmith-security-hand (local desktop assistant)";

/// The real web (through curl, as everything else) and the computer's own DNS server.
pub struct Real;

impl Net for Real {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<(u16, String), String> {
        use crate::outside::Outside;
        crate::outside::Real.get(url, headers).map(|r| (r.status, r.body))
    }
    fn hop(&self, url: &str) -> Result<(u16, Option<String>), String> {
        use crate::outside::Fetch;
        let cut = crate::outside::Cut::new();
        let r = crate::outside::Curl.open_web("GET", url, &[("user-agent".into(), "Mozilla/5.0 (Windows NT 10.0; Win64; x64)".into())], &cut)?;
        let loc = r.header("location").map(str::to_string);
        Ok((r.status, loc))
    }
    fn dns(&self, name: &str, kind: &str) -> Result<Vec<String>, String> {
        dns::lookup(name, kind)
    }
}

/// cleanDomain: the website name in what was given (an address, a link, an email).
pub fn clean_domain(v: &str) -> Result<String, String> {
    let mut s = js::trim(v).to_lowercase();
    if s.contains('@') {
        s = s.rsplit('@').next().unwrap_or("").to_string();
    }
    if super::jsre::test(r"^[a-z]+:\/\/", "", &s) {
        if let Some(u) = Url::parse(&s) {
            s = u.hostname().to_string();
        }
    }
    s = s.strip_prefix("www.").map(str::to_string).unwrap_or(s);
    s = super::jsre::replace(r"[/:?#].*$", "", &s, "");
    if let Some(x) = s.strip_suffix('.') {
        s = x.to_string();
    }
    if !super::jsre::test(r"^[a-z0-9.-]+\.[a-z0-9-]{2,}$", "", &s) && !s.starts_with("xn--") {
        return Err(format!("\"{v}\" doesn't look like a website name, like example.com."));
    }
    Ok(s)
}

fn get_json(net: &dyn Net, url: &str) -> Result<Option<Value>, String> {
    let (status, text) = net.get(url, &[("user-agent".into(), UA.into()), ("accept".into(), "application/json, application/rdap+json".into())])?;
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(format!("{} answered {status}", Url::parse(url).map(|u| u.hostname().to_string()).unwrap_or_default()));
    }
    if text.len() > 3_000_000 {
        return Err("too much came back".into());
    }
    serde_json::from_str(&text).map(Some).map_err(|e| e.to_string())
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn days(iso: &str, now: f64) -> Option<i64> {
    super::security_system::age(iso, now)
}

fn how_old(d: Option<i64>) -> String {
    match d {
        None => "unknown".into(),
        Some(d) if d < 60 => format!("{d} days"),
        Some(d) if d < 730 => format!("{} months", (d as f64 / 30.0).round()),
        Some(d) => format!("{} years", (d as f64 / 365.0).round()),
    }
}

fn s(v: &Value) -> String {
    js::string_or_empty(Some(v))
}

fn vcard_name(ent: Option<&Value>) -> String {
    let Some(ent) = ent else { return String::new() };
    let v: Vec<&Value> = ent.pointer("/vcardArray/1").and_then(Value::as_array).into_iter().flatten().collect();
    let pick = |k: &str| v.iter().find(|x| x[0] == k).map(|x| s(&x[3])).filter(|x| !x.is_empty());
    pick("fn").or_else(|| pick("org")).unwrap_or_else(|| s(&ent["handle"]))
}

/// A domain's registration record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rdap {
    pub created: String,
    pub updated: String,
    pub expires: String,
    pub registrar: String,
    pub org: String,
    pub status: Vec<String>,
}

/// rdapDomain: when the name was bought, who sold it, its status. Owner details are usually hidden for privacy now,
/// and the Hand doesn't go looking for them.
pub fn rdap_domain(net: &dyn Net, domain: &str) -> Result<Option<Rdap>, String> {
    let Some(j) = get_json(net, &format!("https://rdap.org/domain/{}", enc(domain)))? else { return Ok(None) };
    let ev = |a: &str| j["events"].as_array().into_iter().flatten().find(|e| e["eventAction"] == a).map(|e| s(&e["eventDate"])).unwrap_or_default();
    let ents: Vec<&Value> = j["entities"].as_array().into_iter().flatten().collect();
    let role = |r: &str| ents.iter().copied().find(|e| e["roles"].as_array().is_some_and(|x| x.iter().any(|y| y == r)));
    let org = vcard_name(role("registrant"));
    Ok(Some(Rdap {
        created: ev("registration"),
        updated: ev("last changed"),
        expires: ev("expiration"),
        registrar: vcard_name(role("registrar")),
        org: if super::jsre::test("redact|privacy|withheld|data protected|not disclosed", "i", &org) { String::new() } else { org },
        status: j["status"].as_array().into_iter().flatten().map(s).collect(),
    }))
}

/// An internet address's network record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IpInfo {
    pub name: String,
    pub org: String,
    pub country: String,
    pub range: String,
}

pub fn rdap_ip(net: &dyn Net, ip: &str) -> Result<Option<IpInfo>, String> {
    let Some(j) = get_json(net, &format!("https://rdap.org/ip/{}", enc(ip)))? else { return Ok(None) };
    let org = j["entities"].as_array().into_iter().flatten().map(|e| vcard_name(Some(e))).find(|x| !x.is_empty()).unwrap_or_default();
    let range = if !s(&j["startAddress"]).is_empty() && !s(&j["endAddress"]).is_empty() { format!("{} - {}", s(&j["startAddress"]), s(&j["endAddress"])) } else { s(&j["handle"]) };
    Ok(Some(IpInfo { name: s(&j["name"]), org, country: s(&j["country"]), range }))
}

/// What DNS says about a name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DnsFacts {
    pub a: Vec<String>,
    pub mx: Vec<String>,
    pub spf: String,
    pub dmarc: String,
    pub dmarc_policy: String,
    pub ns: Vec<String>,
}

pub fn dns_facts(net: &dyn Net, domain: &str) -> DnsFacts {
    let q = |n: &str, k: &str| net.dns(n, k).unwrap_or_default();
    let mut mx: Vec<(u32, String)> = q(domain, "MX").iter().map(|x| {
        let (p, n) = x.split_once(' ').unwrap_or(("0", x));
        (p.parse().unwrap_or(0), n.to_string())
    }).collect();
    mx.sort_by_key(|x| x.0);
    let spf = q(domain, "TXT").into_iter().find(|t| super::jsre::test("^v=spf1", "i", t)).unwrap_or_default();
    let dm = q(&format!("_dmarc.{domain}"), "TXT").into_iter().find(|t| super::jsre::test("^v=DMARC1", "i", t)).unwrap_or_default();
    let policy = super::jsre::first(r"\bp=(\w+)", "i", &dm).and_then(|m| m.get(1).cloned().flatten()).map(|x| x.1).unwrap_or_default();
    DnsFacts { a: q(domain, "A"), mx: mx.into_iter().map(|x| x.1).collect(), spf, dmarc: dm, dmarc_policy: policy, ns: q(domain, "NS") }
}

/// A site's certificate history.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Certs {
    pub first: String,
    pub count: usize,
    pub issuers: Vec<String>,
}

/// certHistory: every HTTPS certificate is published, so the first one shows when a site really went live.
pub fn cert_history(net: &dyn Net, domain: &str) -> Option<Certs> {
    let all = get_json(net, &format!("https://crt.sh/?q={}&output=json", enc(domain))).ok().flatten();
    let list = match all {
        Some(v) => Some(v),
        None => get_json(net, &format!("https://crt.sh/?q={}&output=json&exclude=expired", enc(domain))).ok().flatten(),
    };
    let list: Vec<Value> = list?.as_array()?.clone();
    if list.is_empty() {
        return None;
    }
    let mut dates: Vec<String> = list.iter().map(|c| s(&c["not_before"])).filter(|x| !x.is_empty()).collect();
    dates.sort();
    let mut issuers: Vec<String> = Vec::new();
    for c in list.iter().take(50) {
        if let Some(o) = super::jsre::first("O=([^,]+)", "", &s(&c["issuer_name"])).and_then(|m| m.get(1).cloned().flatten()).map(|x| x.1) {
            if !issuers.contains(&o) {
                issuers.push(o);
            }
        }
    }
    issuers.truncate(3);
    Some(Certs { first: dates.first().cloned().unwrap_or_default(), count: list.len(), issuers })
}

/// One hop of a link: where, and its status or why it stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct Hop {
    pub url: String,
    pub status: Option<u16>,
    pub note: String,
}

/// followLink: a link's hops without loading the page (each hop is asked for its next address only).
pub fn follow_link(net: &dyn Net, url: &str) -> Result<Vec<Hop>, String> {
    let mut hops = Vec::new();
    let mut u = Url::parse(url).ok_or("Invalid URL")?;
    for _ in 0..10 {
        let p = u.protocol();
        if p != "http:" && p != "https:" {
            hops.push(Hop { url: u.href(), status: None, note: "not a web address; stopped".into() });
            break;
        }
        if super::web::is_private_host(u.hostname()) {
            hops.push(Hop { url: u.href(), status: None, note: "points into a home network; stopped".into() });
            break;
        }
        let (status, loc) = net.hop(&u.request_target())?;
        hops.push(Hop { url: u.href(), status: Some(status), note: String::new() });
        let Some(loc) = loc.filter(|_| (300..400).contains(&status)) else { break };
        u = Url::join(&loc, &u).ok_or("Invalid URL")?;
    }
    Ok(hops)
}

/// One breach on Have I Been Pwned's list.
#[derive(Debug, Clone, PartialEq)]
pub struct Breach {
    pub title: String,
    pub date: String,
    pub count: f64,
    pub data: Vec<String>,
    pub verified: bool,
}

/// breachesForSite: which breaches involved this website (Have I Been Pwned's free list, no key).
pub fn breaches_for_site(net: &dyn Net, domain: &str) -> Result<Vec<Breach>, String> {
    let j = get_json(net, &format!("https://haveibeenpwned.com/api/v3/breaches?domain={}", enc(domain)))?;
    Ok(j.and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().map(|b| Breach {
        title: if js::truthy(b.get("Title")) { s(&b["Title"]) } else { s(&b["Name"]) },
        date: s(&b["BreachDate"]),
        count: b["PwnCount"].as_f64().unwrap_or(0.0),
        data: b["DataClasses"].as_array().into_iter().flatten().take(8).map(s).collect(),
        verified: b["IsVerified"] != false,
    }).collect())
}

/// toLocaleString('en-CA') for a count.
fn grouped(n: f64) -> String {
    let d = format!("{}", n.round() as i64);
    let (sign, digits) = d.strip_prefix('-').map_or(("", d.as_str()), |x| ("-", x));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}")
}

/// sayDomain: a site's records in plain words.
pub fn say_domain(domain: &str, rdap: Option<&Rdap>, dnsf: Option<&DnsFacts>, certs: Option<&Certs>, breaches: Option<&[Breach]>, now: f64) -> String {
    let mut lines = vec![format!("About {domain}:")];
    if let Some(look) = lookalike(domain) {
        lines.push(if look.contains("puts ") { format!("Warning: {look}.") } else { format!("Danger: {look}. Treat it as a fake until proven otherwise.") });
    }
    if let Some(r) = rdap {
        let d = days(&r.created, now);
        let young = d.is_some_and(|d| d < 90);
        lines.push(format!("{} Registered {}: {} old.{}", if young { "Warning:" } else { "OK:" }, if r.created.is_empty() { "(date hidden)".to_string() } else { js::slice(&r.created, 10) }, how_old(d), if young { " Very new sites are a classic scam sign (shops, \"support\" pages, giveaways)." } else { "" }));
        if !r.registrar.is_empty() {
            lines.push(format!("Registrar (who sold the name): {}.", r.registrar));
        }
        if !r.org.is_empty() {
            lines.push(format!("Registered to an organisation named: {}.", r.org));
        }
        if !r.expires.is_empty() {
            let left = -days(&r.expires, now).unwrap_or(0);
            if left < 120 && left > -1 {
                lines.push(format!("Note: Paid up only until {} (throwaway sites are often bought for one year).", js::slice(&r.expires, 10)));
            }
        }
        let hold: Vec<&String> = r.status.iter().filter(|x| super::jsre::test("hold|suspend|redemption|pending delete", "i", x)).collect();
        if !hold.is_empty() {
            lines.push(format!("Warning: Its record says: {} (often means it was reported or abandoned).", hold.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ")));
        }
    } else {
        lines.push("Note: No public registration record found (some country endings don't publish one).".into());
    }
    if let Some(c) = certs {
        lines.push(format!("Certificates: first seen {}, {} on record{}.", if c.first.is_empty() { "unknown".to_string() } else { js::slice(&c.first, 10) }, c.count, if c.issuers.is_empty() { String::new() } else { format!(" (from {})", c.issuers.join(", ")) }));
    }
    if let Some(d) = dnsf {
        if d.a.is_empty() && d.mx.is_empty() {
            lines.push("Warning: The name doesn't point anywhere right now.".into());
        }
        lines.push(if d.mx.is_empty() { "Doesn't take email (no mail servers), so mail claiming to be from it is suspect.".into() } else { format!("Takes email (mail servers: {}).", d.mx.iter().take(2).cloned().collect::<Vec<_>>().join(", ")) });
        let weak = d.dmarc.is_empty() || super::jsre::test("none", "i", &d.dmarc_policy);
        lines.push(format!(
            "{} SPF {}; {}. {}",
            if d.spf.is_empty() { "Warning:" } else { "OK:" },
            if d.spf.is_empty() { "missing" } else { "set" },
            if d.dmarc.is_empty() { "Warning: DMARC missing".to_string() } else { format!("OK: DMARC set (policy: {})", if d.dmarc_policy.is_empty() { "?" } else { &d.dmarc_policy }) },
            if weak { "Anyone can fake mail \"from\" this name more easily." } else { "Faked mail from this name usually gets blocked." }
        ));
    }
    match breaches {
        Some(b) if !b.is_empty() => lines.push(format!("Known breaches: {}.", b.iter().map(|x| format!("{} ({}, {} accounts: {})", x.title, x.date, grouped(x.count), x.data.join(", "))).collect::<Vec<_>>().join("; "))),
        Some(_) => lines.push("OK: No breaches of this site in Have I Been Pwned's list.".into()),
        None => {}
    }
    lines.push(format!("Sources: RDAP registration records, DNS, crt.sh certificate logs{}. Age and records are clues, not proof.", if breaches.is_some() { ", Have I Been Pwned" } else { "" }));
    lines.join("\n")
}

/// saySender: the domain behind an email address.
pub fn say_sender(address: &str, dnsf: Option<&DnsFacts>, rdap: Option<&Rdap>, now: f64) -> String {
    let domain = address.rsplit('@').next().unwrap_or("").to_lowercase();
    let mut lines = Vec::new();
    if super::jsre::test(r"^(gmail|googlemail|outlook|hotmail|live|msn|yahoo|ymail|icloud|me|mac|proton|protonmail|pm|aol|gmx|mail|zoho|yandex|tutanota|fastmail)\.[a-z.]+$", "i", &domain) {
        lines.push(format!("Note: {domain} is a free email service: anyone can make an address there, so the name in front means nothing on its own. A bank, government office or big company won't write from one."));
    }
    lines.push(say_domain(&domain, rdap, dnsf, None, None, now));
    lines.push("The real test is the email itself: paste it (with its headers, \"Show original\" in Gmail or \"View source\" in Outlook) and I'll check whether it really came from there.".into());
    lines.join("\n")
}

/// sayLink: where a link goes, the hops if it was followed, and the site's records.
pub fn say_link(url: &str, hops: Option<&[Hop]>, facts: &str) -> String {
    let l = link_signs(url);
    if !l.bad.is_empty() {
        return format!("That isn't a link I can read ({}).", l.bad);
    }
    let mut lines = vec![format!("The link goes to {}{}.", l.site, if l.host != l.site { format!(" (full name {})", l.host) } else { String::new() })];
    for x in &l.signs {
        lines.push(format!("{} It {}.", super::security_hand::mark(x.level), x.says));
    }
    let followed = hops.is_some_and(|h| h.len() > 1);
    if let Some(h) = hops.filter(|_| followed) {
        lines.push(format!("Followed it (without loading any page): {}.", h.iter().map(|x| Url::parse(&x.url).map(|u| u.hostname().to_string()).unwrap_or_default()).collect::<Vec<_>>().join(" \u{2192} ")));
        for x in link_signs(&h[h.len() - 1].url).signs.iter().filter(|x| x.level >= 2) {
            lines.push(format!("{} Where it ends up: it {}.", super::security_hand::mark(x.level), x.says));
        }
    }
    if !facts.is_empty() {
        lines.push(facts.to_string());
    }
    if l.signs.is_empty() && !followed {
        lines.push("Nothing about the address itself looks off. That isn't proof: a real site can be hacked, and a scam can sit on an ordinary-looking name.".into());
    }
    lines.join("\n")
}

/// sayIp.
pub fn say_ip(ip: &str, info: Option<&IpInfo>) -> String {
    let Some(i) = info else { return format!("No public record found for {ip}.") };
    format!(
        "{ip} belongs to the network \"{}\"{}{}{}. That's the internet provider or hosting company, not a person or a street address; an IP can't tell you who someone is.",
        i.name,
        if i.org.is_empty() { String::new() } else { format!(", run by {}", i.org) },
        if i.country.is_empty() { String::new() } else { format!(", registered in {}", i.country) },
        if i.range.is_empty() { String::new() } else { format!(" (range {})", i.range) }
    )
}

/// sayBreachesForSite.
pub fn say_breaches_for_site(domain: &str, list: &[Breach]) -> String {
    if list.is_empty() {
        return format!("OK: No breaches of {domain} in Have I Been Pwned's list. (Not every breach is known.)");
    }
    format!(
        "{domain} has been in {} known breach{}:\n{}\nIf you had an account there before that date, change that password, and anywhere else you used the same one.",
        list.len(),
        if list.len() == 1 { "" } else { "es" },
        list.iter().map(|b| format!("- {}, {}: {} accounts. Leaked: {}.{}", b.title, b.date, grouped(b.count), b.data.join(", "), if b.verified { "" } else { " (not verified)" })).collect::<Vec<_>>().join("\n")
    )
}

/// A small DNS client for the computer's own DNS server (Node's dns.promises.Resolver): one question over UDP, five
/// seconds a try, two tries.
mod dns {
    use std::net::{SocketAddr, UdpSocket};
    use std::time::Duration;

    fn server() -> Option<SocketAddr> {
        let ip: Option<String> = if cfg!(windows) {
            let out = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", "(Get-DnsClientServerAddress -AddressFamily IPv4 | Where-Object { $_.ServerAddresses } | Select-Object -First 1).ServerAddresses[0]"]).output().ok()?;
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            std::fs::read_to_string("/etc/resolv.conf").ok()?.lines().find_map(|l| l.trim().strip_prefix("nameserver").map(|x| x.trim().to_string()))
        };
        let ip: std::net::IpAddr = ip?.split('%').next()?.parse().ok()?;
        Some(SocketAddr::new(ip, 53))
    }

    fn qtype(kind: &str) -> u16 {
        match kind {
            "NS" => 2,
            "MX" => 15,
            "TXT" => 16,
            _ => 1,
        }
    }

    pub fn query(name: &str, kind: &str, id: u16) -> Vec<u8> {
        let mut q = id.to_be_bytes().to_vec();
        q.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
        for label in name.trim_end_matches('.').split('.') {
            q.push(label.len().min(63) as u8);
            q.extend(&label.as_bytes()[..label.len().min(63)]);
        }
        q.push(0);
        q.extend(qtype(kind).to_be_bytes());
        q.extend(1u16.to_be_bytes());
        q
    }

    fn name_at(b: &[u8], mut i: usize) -> Option<(String, usize)> {
        let mut labels = Vec::new();
        let mut end = None;
        for _ in 0..64 {
            let len = *b.get(i)? as usize;
            if len == 0 {
                return Some((labels.join("."), end.unwrap_or(i + 1)));
            }
            if len & 0xc0 == 0xc0 {
                let p = ((len & 0x3f) << 8) | *b.get(i + 1)? as usize;
                end.get_or_insert(i + 2);
                i = p;
                continue;
            }
            labels.push(String::from_utf8_lossy(b.get(i + 1..i + 1 + len)?).into_owned());
            i += 1 + len;
        }
        None
    }

    /// The answers of one kind in a reply.
    pub fn answers(b: &[u8], kind: &str) -> Option<Vec<String>> {
        let rcode = b.get(3)? & 0x0f;
        if rcode == 3 {
            return Some(Vec::new());
        }
        if rcode != 0 {
            return None;
        }
        let qd = u16::from_be_bytes([*b.get(4)?, *b.get(5)?]) as usize;
        let an = u16::from_be_bytes([*b.get(6)?, *b.get(7)?]) as usize;
        let mut i = 12;
        for _ in 0..qd {
            i = name_at(b, i)?.1 + 4;
        }
        let want = qtype(kind);
        let mut out = Vec::new();
        for _ in 0..an {
            i = name_at(b, i)?.1;
            let ty = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]);
            let len = u16::from_be_bytes([*b.get(i + 8)?, *b.get(i + 9)?]) as usize;
            let data = i + 10;
            let rd = b.get(data..data + len)?;
            if ty == want {
                match ty {
                    1 if len == 4 => out.push(format!("{}.{}.{}.{}", rd[0], rd[1], rd[2], rd[3])),
                    2 => out.push(name_at(b, data)?.0),
                    15 => out.push(format!("{} {}", u16::from_be_bytes([rd[0], rd[1]]), name_at(b, data + 2)?.0)),
                    16 => {
                        let mut t = Vec::new();
                        let mut k = 0;
                        while k < rd.len() {
                            let l = rd[k] as usize;
                            t.extend(rd.get(k + 1..k + 1 + l).unwrap_or(&[]));
                            k += 1 + l;
                        }
                        out.push(String::from_utf8_lossy(&t).into_owned());
                    }
                    _ => {}
                }
            }
            i = data + len;
        }
        Some(out)
    }

    pub fn lookup(name: &str, kind: &str) -> Result<Vec<String>, String> {
        let to = server().ok_or("no DNS server found")?;
        let sock = UdpSocket::bind(if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).map_err(|e| e.to_string())?;
        sock.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        let id = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(7) & 0xffff) as u16;
        let q = query(name, kind, id);
        for _ in 0..2 {
            sock.send_to(&q, to).map_err(|e| e.to_string())?;
            let mut buf = [0u8; 4096];
            if let Ok((n, _)) = sock.recv_from(&mut buf) {
                if n >= 2 && buf[..2] == id.to_be_bytes() {
                    return answers(&buf[..n], kind).ok_or_else(|| "the DNS server refused".to_string());
                }
            }
        }
        Err("the DNS server didn't answer".into())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// The web and DNS from fixed answers.
    #[derive(Default)]
    pub(crate) struct FakeNet {
        pub pages: BTreeMap<String, (u16, String)>,
        pub hops: BTreeMap<String, (u16, Option<String>)>,
        pub dns: BTreeMap<(String, String), Vec<String>>,
    }

    impl Net for FakeNet {
        fn get(&self, url: &str, _h: &[(String, String)]) -> Result<(u16, String), String> {
            self.pages.get(url).cloned().ok_or_else(|| "fetch failed".to_string())
        }
        fn hop(&self, url: &str) -> Result<(u16, Option<String>), String> {
            Ok(self.hops.get(url).cloned().unwrap_or((200, None)))
        }
        fn dns(&self, name: &str, kind: &str) -> Result<Vec<String>, String> {
            Ok(self.dns.get(&(name.to_string(), kind.to_string())).cloned().unwrap_or_default())
        }
    }

    pub(crate) const NOW: f64 = 1_773_480_360_000.0;

    pub(crate) fn shop() -> FakeNet {
        let mut n = FakeNet::default();
        n.pages.insert("https://rdap.org/domain/new-shop.top".into(), (200, r#"{"events":[{"eventAction":"registration","eventDate":"2026-03-01T00:00:00Z"},{"eventAction":"expiration","eventDate":"2027-03-01T00:00:00Z"}],"entities":[{"roles":["registrar"],"vcardArray":["vcard",[["fn",{},"text","Example Registrar"]]]},{"roles":["registrant"],"vcardArray":["vcard",[["fn",{},"text","REDACTED FOR PRIVACY"]]]}],"status":["client hold"]}"#.into()));
        n.pages.insert("https://crt.sh/?q=new-shop.top&output=json".into(), (200, r#"[{"not_before":"2026-03-02T00:00:00","issuer_name":"C=US, O=Let's Encrypt, CN=R3"}]"#.into()));
        n.pages.insert("https://haveibeenpwned.com/api/v3/breaches?domain=new-shop.top".into(), (200, "[]".into()));
        n.dns.insert(("new-shop.top".into(), "A".into()), vec!["203.0.113.9".into()]);
        n.dns.insert(("new-shop.top".into(), "TXT".into()), vec!["v=spf1 -all".into()]);
        n
    }

    #[test]
    fn a_new_shop_in_words() {
        let n = shop();
        let r = rdap_domain(&n, "new-shop.top").unwrap();
        assert_eq!(r.as_ref().unwrap().org, "");
        let d = dns_facts(&n, "new-shop.top");
        let c = cert_history(&n, "new-shop.top");
        let b = breaches_for_site(&n, "new-shop.top").unwrap();
        assert_eq!(say_domain("new-shop.top", r.as_ref(), Some(&d), c.as_ref(), Some(&b), NOW), "About new-shop.top:\nWarning: Registered 2026-03-01: 13 days old. Very new sites are a classic scam sign (shops, \"support\" pages, giveaways).\nRegistrar (who sold the name): Example Registrar.\nWarning: Its record says: client hold (often means it was reported or abandoned).\nCertificates: first seen 2026-03-02, 1 on record (from Let's Encrypt).\nDoesn't take email (no mail servers), so mail claiming to be from it is suspect.\nOK: SPF set; Warning: DMARC missing. Anyone can fake mail \"from\" this name more easily.\nOK: No breaches of this site in Have I Been Pwned's list.\nSources: RDAP registration records, DNS, crt.sh certificate logs, Have I Been Pwned. Age and records are clues, not proof.");
        assert_eq!(clean_domain("Someone@WWW.Example.com").unwrap(), "example.com");
        assert!(clean_domain("not a site").is_err());
        assert_eq!(grouped(1234567.0), "1,234,567");
    }

    #[test]
    fn links_are_followed_hop_by_hop_and_stop_at_home() {
        let mut n = FakeNet::default();
        n.hops.insert("https://bit.ly/x".into(), (301, Some("http://192.168.1.1/admin".into())));
        let h = follow_link(&n, "https://bit.ly/x").unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].note, "points into a home network; stopped");
        let said = say_link("https://bit.ly/x", Some(&h), "");
        assert!(said.starts_with("The link goes to bit.ly.\nNote: It is a short link"), "{said}");
        assert!(said.contains("Followed it (without loading any page): bit.ly \u{2192} 192.168.1.1."));
    }

    #[test]
    fn dns_questions_and_answers() {
        let q = dns::query("example.com", "MX", 0x1234);
        assert_eq!(&q[..4], &[0x12, 0x34, 1, 0]);
        // A reply with one MX answer that points back at the question's name.
        let mut r = q.clone();
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 1;
        r.extend([0xc0, 12, 0, 15, 0, 1, 0, 0, 0, 60, 0, 9, 0, 10, 4, b'm', b'a', b'i', b'l', 0xc0, 12]);
        assert_eq!(dns::answers(&r, "MX").unwrap(), vec!["10 mail.example.com".to_string()]);
    }
}
