// fetch_page and web_search (tools.js, web-search.js, page-text.js, private-web.js, security-web.js isPrivateHost),
// run through the brain's Fetch (outside.rs) with a connect timeout and no time limit on the whole look-up.
//
// What is ported: the link check, the home-network check on every hop, redirects followed by hand (at most 5) for a
// page and the way fetch follows them (at most 20) for the rest, the one retry (fetchRetry), 401/403/429 and robot-check
// pages named and never got round, the page's own words (mainText) or the text as it is, the 2 MB cap and the parts of
// 15,000 characters (pieceOf), "Try other sources" (a search for the same facts, the Internet Archive's copy, at most 3),
// the sites that blocked Bob in a job, Private web's clean links and headers, and the search: DuckDuckGo's plain page,
// then Mojeek's, with their manners kept (a 5 to 10 second gap per page, robots.txt read once a day, a rest after a
// "slow down" or a robot check, at most 6 free-page searches for one answer).
//
// A PDF or Office link is read whole up to 20 MB and turned into its words (doc_text.rs, doc-text.js). The backup
// search services (Settings, Connections, Search API keys; each off until turned on) are asked as Node asks them, with
// their monthly counts and caps in search-backup-count.json; their keys go to the web without ever being on a command
// line (Fetch::send_web). Private web's own route (a proxy or Tor) stops every request as Node does outside the desktop app. "Let me finish robot checks" is kept as Node runs
// it without the desktop app: there is no browser window here, so nothing is handed over (whyNot says so).
//
// Security difference (deliberate, PORT.md): an IPv4 address inside an IPv6 one (::ffff:127.0.0.1, ::7f00:1 and the
// other mapped, translated and compatible spellings) is checked as that IPv4 address, so the home network and this
// computer are refused in every spelling, on every hop; Bob's check misses them.
// Differences: no 20-second limit on a look-up (Node's WEB_TIMEOUT_MS); Lightsmith gives a web call a connect timeout
// only, and Stop cuts it. The address parser (`Url`) is WHATWG's for http and https links as Bob's tools meet them;
// a host in other scripts (an IDN) is sent as written, not turned into xn-- form. A character code in a page that
// names half a surrogate pair (&#55357;) becomes U+FFFD, where JavaScript keeps the lone half.

use super::{jsre, Built, Unsupported};
use crate::js;
use crate::outside::{Cut, Fetch};
use fancy_regex::{Captures, Regex, RegexBuilder};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// tools.js MAX_PAGE_BYTES and MAX_PAGE: a page is read up to 2 MB and handed over 15,000 characters at a time.
pub const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
/// page-text.js MAX_DOC_DOWNLOAD: a PDF or document link is read whole up to this.
pub const MAX_DOC_DOWNLOAD: usize = 20 * 1024 * 1024;
pub const MAX_PAGE: usize = 15000;
pub(crate) const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Lightsmith/0.1";
/// web-search.js FREE_PER_ANSWER and GAP_MS.
pub const FREE_PER_ANSWER: u32 = 6;
const GAP_MS: [f64; 2] = [5000.0, 10000.0];
const REST_MS: [f64; 2] = [2.0 * 60_000.0, 30.0 * 60_000.0];
const BLOCK_REST_MS: f64 = 15.0 * 60_000.0;
const ROBOTS_OK_MS: f64 = 24.0 * 3_600_000.0;
const ROBOTS_DOWN_MS: f64 = 10.0 * 60_000.0;
/// private-web.js MAX_OTHER_SOURCES.
const MAX_OTHER_SOURCES: usize = 3;
const AGAIN: &str = "fetch_page again with the same url and";

// ---------- what goes wrong ----------

/// A thrown error (its message), Private web's route error (e.route: never caught on the way, so the whole look-up
/// stops), or a path not ported yet.
#[derive(Debug)]
enum Thrown {
    Error(String),
    Route(String),
    Un(Unsupported),
}
impl From<Unsupported> for Thrown {
    fn from(u: Unsupported) -> Self {
        Thrown::Un(u)
    }
}
type R<T> = Result<T, Thrown>;
fn thrown<T>(m: impl Into<String>) -> R<T> {
    Err(Thrown::Error(m.into()))
}
const ABORTED: &str = "This operation was aborted";

// ---------- patterns ----------

/// A JS pattern compiled once, with room to backtrack through a whole page (the page cleaner's patterns are lazy).
fn re(src: &str, flags: &str) -> &'static Regex {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), &'static Regex>>> = OnceLock::new();
    let mut m = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    if let Some(r) = m.get(&(src.to_string(), flags.to_string())) {
        return r;
    }
    let r: &'static Regex = Box::leak(Box::new(RegexBuilder::new(&jsre::translate(src, flags)).backtrack_limit(usize::MAX).build().unwrap_or_else(|e| panic!("a JS pattern that doesn't compile ({e}): {src}"))));
    m.insert((src.to_string(), flags.to_string()), r);
    r
}
fn test(src: &str, flags: &str, text: &str) -> bool {
    re(src, flags).is_match(text).unwrap_or(false)
}
/// `text.replace(re, fn)`: every match when `flags` has g, else the first.
fn rep_with(src: &str, flags: &str, text: &str, with: impl FnMut(&Captures) -> String) -> String {
    let limit = if flags.contains('g') { 0 } else { 1 };
    match re(src, flags).try_replacen(text, limit, with) {
        Ok(s) => s.into_owned(),
        Err(_) => text.to_string(),
    }
}
fn rep(src: &str, flags: &str, text: &str, with: &str) -> String {
    rep_with(src, flags, text, |_| with.to_string())
}
fn group(c: &Captures, i: usize) -> String {
    c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()
}
fn first(src: &str, flags: &str, text: &str) -> Option<Vec<String>> {
    let c = re(src, flags).captures(text).ok()??;
    Some((0..c.len()).map(|i| group(&c, i)).collect())
}
fn all(src: &str, flags: &str, text: &str) -> Vec<Vec<String>> {
    re(src, flags).captures_iter(text).flatten().map(|c| (0..c.len()).map(|i| group(&c, i)).collect()).collect()
}

// ---------- small JS helpers ----------

/// (1234567).toLocaleString('en').
fn en(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// decodeURIComponent: Err("URI malformed") on a bad % or bytes that aren't UTF-8.
pub fn decode_uri_component(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            match (b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c))) {
                (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
                _ => return Err("URI malformed".into()),
            }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "URI malformed".to_string())
}

/// Pieces of a text by UTF-16 positions, as JavaScript's slice counts them.
fn sub16(u: &[u16], a: usize, b: usize) -> String {
    String::from_utf16_lossy(&u[a.min(u.len())..b.min(u.len())])
}

// ---------- addresses (WHATWG URL, for http and https) ----------

/// A web address as `new URL` holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Url {
    scheme: String,
    special: bool,
    userinfo: String,
    host: String,
    port: String,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

const SPECIAL: &[&str] = &["http", "https", "ftp", "ws", "wss", "file"];

fn default_port(scheme: &str) -> &'static str {
    match scheme {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        "ftp" => "21",
        _ => "",
    }
}

fn pct(out: &mut String, s: &str, keep: impl Fn(u8) -> bool) {
    for &b in s.as_bytes() {
        if !(0x21..=0x7e).contains(&b) || !keep(b) {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
}

/// The WHATWG IPv4 parser for a host that ends in a number: Some(Ok(dotted)), Some(Err) when it isn't a valid one, None
/// when the host is a name.
fn ipv4(host: &str) -> Option<Result<String, ()>> {
    let mut parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }
    let last = parts.last()?;
    let numeric = !last.is_empty() && last.bytes().all(|c| c.is_ascii_digit());
    let hexy = (last.starts_with("0x") || last.starts_with("0X")) && last[2..].bytes().all(|c| c.is_ascii_hexdigit());
    if !numeric && !hexy {
        return None;
    }
    if parts.len() > 4 {
        return Some(Err(()));
    }
    let mut nums = Vec::new();
    for p in &parts {
        let n = if let Some(h) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
            if h.is_empty() {
                Some(0u64)
            } else {
                u64::from_str_radix(h, 16).ok()
            }
        } else if p.len() > 1 && p.starts_with('0') {
            u64::from_str_radix(&p[1..], 8).ok()
        } else if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) {
            p.parse::<u64>().ok()
        } else {
            None
        };
        match n {
            Some(n) => nums.push(n),
            None => return Some(Err(())),
        }
    }
    let k = nums.len();
    if nums[..k - 1].iter().any(|&n| n > 255) || nums[k - 1] >= 256u64.pow(5 - k as u32) {
        return Some(Err(()));
    }
    let mut v = nums[k - 1];
    for (i, n) in nums[..k - 1].iter().enumerate() {
        v += n << (8 * (3 - i));
    }
    Some(Ok(format!("{}.{}.{}.{}", v >> 24, (v >> 16) & 255, (v >> 8) & 255, v & 255)))
}

/// The WHATWG IPv6 parser and serializer (the longest run of two or more zero pieces becomes ::).
fn ipv6(s: &str) -> Option<String> {
    let mut pieces = [0u16; 8];
    let c: Vec<char> = s.chars().collect();
    let (mut i, mut p, mut compress) = (0usize, 0usize, None);
    if c.first() == Some(&':') {
        if c.get(1) != Some(&':') {
            return None;
        }
        i = 2;
        p = 1;
        compress = Some(1);
    }
    while i < c.len() {
        if p == 8 {
            return None;
        }
        if c[i] == ':' {
            if compress.is_some() {
                return None;
            }
            i += 1;
            p += 1;
            compress = Some(p);
            continue;
        }
        let (mut v, mut n) = (0u32, 0);
        while n < 4 && i < c.len() && c[i].is_ascii_hexdigit() {
            v = v * 16 + c[i].to_digit(16)?;
            i += 1;
            n += 1;
        }
        if i < c.len() && c[i] == '.' {
            if n == 0 || p > 6 {
                return None;
            }
            i -= n;
            let mut seen = 0;
            while i < c.len() {
                let mut v4: Option<u32> = None;
                if seen > 0 {
                    if c[i] == '.' && seen < 4 {
                        i += 1;
                    } else {
                        return None;
                    }
                }
                if i >= c.len() || !c[i].is_ascii_digit() {
                    return None;
                }
                while i < c.len() && c[i].is_ascii_digit() {
                    let d = c[i].to_digit(10)?;
                    v4 = match v4 {
                        None => Some(d),
                        Some(0) => return None,
                        Some(x) => Some(x * 10 + d),
                    };
                    if v4? > 255 {
                        return None;
                    }
                    i += 1;
                }
                pieces[p] = pieces[p] * 0x100 + v4? as u16;
                seen += 1;
                if seen == 2 || seen == 4 {
                    p += 1;
                }
            }
            if seen != 4 {
                return None;
            }
            break;
        } else if i < c.len() && c[i] == ':' {
            i += 1;
            if i >= c.len() {
                return None;
            }
        } else if i < c.len() {
            return None;
        }
        pieces[p] = v as u16;
        p += 1;
    }
    if let Some(cp) = compress {
        let mut swaps = p - cp;
        p = 7;
        while p != 0 && swaps > 0 {
            pieces.swap(p, cp + swaps - 1);
            p -= 1;
            swaps -= 1;
        }
    } else if p != 8 {
        return None;
    }
    // The longest run of zeros (two or more), the first if tied.
    let (mut best, mut best_len, mut k) = (None, 1, 0);
    while k < 8 {
        if pieces[k] == 0 {
            let start = k;
            while k < 8 && pieces[k] == 0 {
                k += 1;
            }
            if k - start > best_len {
                best = Some(start);
                best_len = k - start;
            }
        } else {
            k += 1;
        }
    }
    let mut out = String::new();
    let mut k = 0;
    while k < 8 {
        if Some(k) == best {
            out.push_str(if k == 0 { "::" } else { ":" });
            k += best_len;
            continue;
        }
        out.push_str(&format!("{:x}", pieces[k]));
        if k < 7 {
            out.push(':');
        }
        k += 1;
    }
    Some(out)
}

fn host_of(raw: &str, special: bool) -> Option<String> {
    if let Some(inner) = raw.strip_prefix('[') {
        return Some(format!("[{}]", ipv6(inner.strip_suffix(']')?)?));
    }
    if !special {
        return Some(raw.to_string());
    }
    let h = decode_uri_component(raw).ok()?.to_lowercase();
    if h.is_empty() || h.chars().any(|c| (c as u32) < 0x21 || "#%/:<>?@[\\]^|".contains(c) || c == '\u{7f}') {
        return None;
    }
    match ipv4(&h) {
        Some(Ok(v4)) => Some(v4),
        Some(Err(())) => None,
        None => Some(h),
    }
}

fn dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segs: Vec<&str> = path.split('/').skip(1).collect();
    let n = segs.len();
    for (i, s) in segs.iter().enumerate() {
        let low = s.to_ascii_lowercase();
        let dot = matches!(low.as_str(), "." | "%2e");
        let dots = matches!(low.as_str(), ".." | ".%2e" | "%2e." | "%2e%2e");
        if dots {
            out.pop();
            if i == n - 1 {
                out.push("");
            }
        } else if dot {
            if i == n - 1 {
                out.push("");
            }
        } else {
            out.push(s);
        }
    }
    format!("/{}", out.join("/"))
}

impl Url {
    /// `new URL(s)`; None where it throws ("Invalid URL").
    pub fn parse(s: &str) -> Option<Url> {
        let t: String = s.trim_matches(|c: char| (c as u32) <= 0x20).chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        let colon = t.find(':')?;
        let scheme = &t[..colon];
        if scheme.is_empty() || !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return None;
        }
        let scheme = scheme.to_ascii_lowercase();
        let special = SPECIAL.contains(&scheme.as_str());
        let rest = &t[colon + 1..];
        if !special {
            // Anything else (mailto:, data:) is kept as it is: Bob's tools only ever refuse it.
            let (body, fragment) = match rest.split_once('#') {
                Some((a, b)) => (a, Some(b.to_string())),
                None => (rest, None),
            };
            let (path, query) = match body.split_once('?') {
                Some((a, b)) => (a.to_string(), Some(b.to_string())),
                None => (body.to_string(), None),
            };
            return Some(Url { scheme, special, userinfo: String::new(), host: String::new(), port: String::new(), path, query, fragment });
        }
        let rest = rest.trim_start_matches(['/', '\\']);
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (auth, tail) = rest.split_at(end);
        let (userinfo, hostport) = match auth.rfind('@') {
            Some(i) => (format!("{}@", &auth[..i]), &auth[i + 1..]),
            None => (String::new(), auth),
        };
        let (host_raw, port_raw) = if hostport.starts_with('[') {
            let close = hostport.find(']')?;
            let after = &hostport[close + 1..];
            if !after.is_empty() && !after.starts_with(':') {
                return None;
            }
            (&hostport[..=close], after.strip_prefix(':').unwrap_or(""))
        } else {
            match hostport.find(':') {
                Some(i) => (&hostport[..i], &hostport[i + 1..]),
                None => (hostport, ""),
            }
        };
        let host = host_of(host_raw, special)?;
        let port = if port_raw.is_empty() {
            String::new()
        } else {
            if !port_raw.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let n: u32 = port_raw.trim_start_matches('0').parse().unwrap_or(0);
            if n > 65535 {
                return None;
            }
            if n.to_string() == default_port(&scheme) {
                String::new()
            } else {
                n.to_string()
            }
        };
        let (body, fragment) = match tail.split_once('#') {
            Some((a, b)) => (a, Some(b)),
            None => (tail, None),
        };
        let (path_raw, query) = match body.split_once('?') {
            Some((a, b)) => (a, Some(b)),
            None => (body, None),
        };
        let mut path = String::new();
        pct(&mut path, &path_raw.replace('\\', "/"), |b| !b" \"#<>?`{}".contains(&b));
        let path = if path.is_empty() { "/".to_string() } else { dot_segments(&path) };
        let query = query.map(|q| {
            let mut o = String::new();
            pct(&mut o, q, |b| !b" \"#<>'".contains(&b));
            o
        });
        let fragment = fragment.map(|f| {
            let mut o = String::new();
            pct(&mut o, f, |b| !b" \"<>`".contains(&b));
            o
        });
        Some(Url { scheme, special, userinfo, host, port, path, query, fragment })
    }

    /// `new URL(rel, base)`.
    pub fn join(rel: &str, base: &Url) -> Option<Url> {
        let t: String = rel.trim_matches(|c: char| (c as u32) <= 0x20).chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        if let Some(colon) = t.find(':') {
            let s = &t[..colon];
            if !s.is_empty() && s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
                let rest = &t[colon + 1..];
                // "http:page" on an http page is a relative link (the WHATWG quirk); anything else is a whole address.
                if !(s.eq_ignore_ascii_case(&base.scheme) && base.special && !rest.starts_with(['/', '\\'])) {
                    return Url::parse(&t);
                }
                return Url::join(rest, base);
            }
        }
        if !base.special {
            return None;
        }
        let authority = format!("{}://{}{}", base.scheme, base.userinfo, base.host_port());
        let b: Vec<char> = t.chars().take(2).collect();
        if b.len() == 2 && "/\\".contains(b[0]) && "/\\".contains(b[1]) {
            return Url::parse(&format!("{}:{}", base.scheme, t));
        }
        if t.starts_with(['/', '\\']) {
            return Url::parse(&format!("{authority}{t}"));
        }
        let q = base.query.as_ref().map(|q| format!("?{q}")).unwrap_or_default();
        if t.is_empty() {
            return Url::parse(&format!("{authority}{}{q}", base.path));
        }
        if t.starts_with('?') {
            return Url::parse(&format!("{authority}{}{t}", base.path));
        }
        if t.starts_with('#') {
            return Url::parse(&format!("{authority}{}{q}{t}", base.path));
        }
        let dir = &base.path[..base.path.rfind('/').map(|i| i + 1).unwrap_or(0)];
        Url::parse(&format!("{authority}{dir}{t}"))
    }

    /// A name or password in the address (url.username || url.password).
    pub fn has_userinfo(&self) -> bool {
        !self.userinfo.is_empty()
    }
    pub fn protocol(&self) -> String {
        format!("{}:", self.scheme)
    }
    pub fn hostname(&self) -> &str {
        &self.host
    }
    /// `url.host`: the name and a port that isn't the usual one.
    pub fn host_port(&self) -> String {
        if self.port.is_empty() {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.host_port())
    }
    pub fn pathname(&self) -> &str {
        &self.path
    }
    /// `url.search`: "?..." or "" when there is none or it is empty.
    pub fn search(&self) -> String {
        match &self.query {
            Some(q) if !q.is_empty() => format!("?{q}"),
            _ => String::new(),
        }
    }
    pub fn href(&self) -> String {
        let mut s = self.request_target();
        if let Some(f) = &self.fragment {
            s.push('#');
            s.push_str(f);
        }
        s
    }
    /// What fetch asks for: the address without its #part.
    pub fn request_target(&self) -> String {
        let mut s = if self.special { format!("{}://{}{}{}", self.scheme, self.userinfo, self.host_port(), self.path) } else { format!("{}:{}", self.scheme, self.path) };
        if let Some(q) = &self.query {
            s.push('?');
            s.push_str(q);
        }
        s
    }
}

// ---------- page-text.js ----------

/// page-text.js decode: the few HTML entities pages use most.
pub fn decode(s: &str) -> String {
    let s = s.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
    let s = rep("&#0?39;|&apos;", "g", &s, "'");
    let code = |c: u64| if c > 0 && c < 0x110000 { char::from_u32(c as u32).unwrap_or('\u{fffd}').to_string() } else { " ".into() };
    let s = rep_with(r"&#(\d+);", "g", &s, |c| code(group(c, 1).parse::<u64>().unwrap_or(u64::MAX)));
    let s = rep_with("&#x([0-9a-f]+);", "gi", &s, |c| code(u64::from_str_radix(&group(c, 1), 16).unwrap_or(u64::MAX)));
    s.replace("&amp;", "&")
}

const DROP_TAGS: &[&str] = &["script", "style", "noscript", "svg", "template", "iframe", "nav", "header", "footer", "aside", "form", "button", "select", "dialog"];
const FURNITURE: &str = r#"<(div|section|ul|p)\b[^>]*\b(?:class|id)\s*=\s*["'][^"']*\b(?:cookie|consent|gdpr|banner|newsletter|subscribe|share|social|breadcrumb|menu|navbar|sidebar|related|advert|promo|popup|modal)\w*\b[^"']*["'][^>]*>[\s\S]*?</\1>"#;

fn strip(html: &str) -> String {
    let h = rep_with(r"<(h[1-6])\b[^>]*>([\s\S]*?)</\1>", "gi", html, |c| {
        let level: usize = group(c, 1)[1..].parse().unwrap_or(1);
        let t = rep("<[^>]+>", "g", &group(c, 2), " ");
        format!("\n\n{} {}\n", "#".repeat((level + 1).min(3)), js::trim(&t))
    });
    let h = rep(r"</(td|th)>\s*<(td|th)\b[^>]*>", "gi", &h, " | ");
    let h = rep(r"<li\b[^>]*>", "gi", &h, "\n- ");
    let h = rep(r"<(br|hr)\b[^>]*>", "gi", &h, "\n");
    let h = rep(r"</(p|div|li|tr|table|section|article|blockquote|pre|h\d)>", "gi", &h, "\n");
    let h = rep("<[^>]+>", "g", &h, " ");
    let t = decode(&h);
    let t = rep(r"[ \t\f\v]+", "g", &t, " ");
    let t = rep(" *\n *", "g", &t, "\n");
    let t = rep(r"\n{3,}", "g", &t, "\n\n");
    js::trim(&t).to_string()
}

/// page-text.js mainText: the page's own words, without its menus, banners and scripts.
pub fn main_text(html: &str) -> String {
    let mut h = rep(r"<!--[\s\S]*?-->", "g", html, " ");
    let title = first(r"<title\b[^>]*>([\s\S]*?)</title>", "i", &h).map(|m| m[1].clone()).unwrap_or_default();
    let title = js::trim(&rep(r"\s+", "g", &title, " ")).to_string();
    for t in DROP_TAGS {
        h = rep(&format!(r"<{t}\b[^>]*>[\s\S]*?</{t}>"), "gi", &h, " ");
        h = rep(&format!(r"<{t}\b[^>]*/?>"), "gi", &h, " ");
    }
    for _ in 0..3 {
        h = rep(FURNITURE, "gi", &h, " ");
    }
    let head = |title: &str| if title.is_empty() { String::new() } else { format!("# {}\n\n", decode(title)) };
    for tag in ["article", "main"] {
        let parts: Vec<String> = all(&format!(r"<{tag}\b[^>]*>([\s\S]*?)</{tag}>"), "gi", &h).iter().map(|m| strip(&m[1])).filter(|t| js::len16(t) > 400).collect();
        if !parts.is_empty() {
            return format!("{}{}", head(&title), parts.join("\n\n"));
        }
    }
    let body = first(r"<body\b[^>]*>([\s\S]*)</body>", "i", &h).map(|m| m[1].clone()).unwrap_or(h);
    let text = strip(&body);
    let lead = if !title.is_empty() && !text.starts_with(&decode(&title)) { head(&title) } else { String::new() };
    format!("{lead}{text}")
}

const TYPES: &[(&str, &str)] = &[
    ("application/pdf", "pdf"),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"),
    ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"),
    ("application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx"),
    ("application/vnd.oasis.opendocument.text", "odt"),
    ("application/vnd.oasis.opendocument.spreadsheet", "ods"),
    ("application/vnd.oasis.opendocument.presentation", "odp"),
    ("application/epub+zip", "epub"),
    ("application/rtf", "rtf"),
    ("text/rtf", "rtf"),
];

/// page-text.js docKind: "pdf", "docx" and so on for a document link, else "".
pub fn doc_kind(kind: &str, url: &Url) -> String {
    let t = js::trim(kind.split(';').next().unwrap_or("")).to_lowercase();
    if let Some((_, k)) = TYPES.iter().find(|(m, _)| *m == t) {
        return k.to_string();
    }
    if t.is_empty() || matches!(t.as_str(), "application/octet-stream" | "binary/octet-stream" | "application/x-download") {
        if let Some(m) = first("\\.([a-z0-9]{2,5})$", "", &url.pathname().to_lowercase()) {
            if TYPES.iter().any(|(_, k)| *k == m[1]) {
                return m[1].clone();
            }
        }
    }
    String::new()
}

fn clean(s: &str) -> String {
    js::trim(&rep(r"\s+", "g", &decode(&rep("<[^>]+>", "g", s, " ")), " ")).to_string()
}

pub struct Found {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// page-text.js resultLines.
pub fn result_lines(list: &[Found]) -> String {
    list.iter().enumerate().map(|(i, r)| format!("{}. {}\n   {}\n   {}", i + 1, r.title, r.url, r.snippet)).collect::<Vec<_>>().join("\n")
}

/// page-text.js parseDdg: Err is decodeURIComponent's throw on a bad link.
pub fn parse_ddg(html: &str) -> Result<Vec<Found>, String> {
    let mut out = Vec::new();
    for m in all(r#"<a[^>]+class="result__a"[^>]+href="([^"]+)"[^>]*>([\s\S]*?)</a>[\s\S]*?class="result__snippet"[^>]*>([\s\S]*?)</a>"#, "g", html) {
        if out.len() >= 8 {
            break;
        }
        let mut url = m[1].replace("&amp;", "&");
        if let Some(u) = first("[?&]uddg=([^&]+)", "", &url) {
            url = decode_uri_component(&u[1])?;
        }
        if url.starts_with("//") {
            url = format!("https:{url}");
        }
        out.push(Found { title: clean(&m[2]), url, snippet: clean(&m[3]) });
    }
    Ok(out)
}

/// page-text.js parseMojeek.
pub fn parse_mojeek(html: &str) -> Vec<Found> {
    all(r#"<a[^>]+class="title"[^>]+href="([^"]+)"[^>]*>([\s\S]*?)</a>[\s\S]*?<p class="s"[^>]*>([\s\S]*?)</p>"#, "g", html).into_iter().take(8).map(|m| Found { title: clean(&m[2]), url: decode(&m[1]), snippet: clean(&m[3]) }).collect()
}

// ---------- private-web.js and security-web.js ----------

/// private-web.js cleanPrivateWeb.
pub struct PrivateWeb {
    pub on: bool,
    pub route: String,
    pub other_sources: bool,
    pub human_check: bool,
}

impl PrivateWeb {
    pub fn of(cfg: &Value) -> PrivateWeb {
        let o = cfg.get("privateWeb").filter(|v| v.is_object());
        let get = |k: &str| o.and_then(|o| o.get(k));
        let route = get("route").and_then(Value::as_str).map(js::trim).filter(|r| test(r"^(socks5h?|socks5|socks4|http|https)://(\[[0-9a-f:]+\]|[a-z0-9.-]+)(:\d{1,5})?/?$", "i", r)).map(|r| r.strip_suffix('/').unwrap_or(r).to_string()).unwrap_or_default();
        PrivateWeb { on: get("on") == Some(&Value::Bool(true)), route, other_sources: get("otherSources") != Some(&Value::Bool(false)), human_check: get("humanCheck") == Some(&Value::Bool(true)) }
    }
}

/// private-web.js pageBlock: why a page turned Bob away, or "".
pub fn page_block(status: u16, html: &str) -> String {
    let h = js::slice(html, 30000);
    if matches!(status, 401 | 403 | 429) {
        if test("cf-chl|cloudflare|just a moment", "i", &h) {
            return "a Cloudflare check".into();
        }
        if test("captcha", "i", &h) {
            return "a CAPTCHA".into();
        }
        return if status == 429 { "too many visits (429)".into() } else { format!("a block ({status})") };
    }
    if test(r"<title>\s*(just a moment|attention required|access denied)[^<]*</title>|cf-chl-|challenge-platform", "i", &h) {
        return "a Cloudflare check".into();
    }
    if test(r"<title>[^<]*(captcha|are you a robot|verify you are human)[^<]*</title>|g-recaptcha|h-captcha|hcaptcha\.com/1/api", "i", &h) {
        return "a CAPTCHA".into();
    }
    if test("checking your browser before accessing", "i", &h) {
        return "a \"checking your browser\" page".into();
    }
    String::new()
}

/// private-web.js siteOf.
pub fn site_of(url: &str) -> String {
    Url::parse(url).map(|u| rep("^www\\.", "", u.hostname(), "").to_lowercase()).unwrap_or_default()
}

/// private-web.js sameFactsQuery: Err is decodeURIComponent's throw.
pub fn same_facts_query(url: &str) -> Result<String, String> {
    let Some(u) = Url::parse(url) else { return Ok(String::new()) };
    let path = rep(r"\.(html?|php|aspx?)$", "i", &decode_uri_component(u.pathname())?, "");
    let words: Vec<String> = re(r"[/_\-.+]+", "").split(&path).filter_map(|w| w.ok()).map(str::to_string).filter(|w| test("[a-z]", "i", w) && js::len16(w) > 1 && !test("^(index|www|amp|en|us|article|articles|news|story|p|post|posts|blog|wiki)$", "i", w) && !test("^[0-9a-f]{12,}$", "i", w)).collect();
    if words.is_empty() {
        return Ok(String::new());
    }
    let words = &words[words.len().saturating_sub(8)..];
    Ok(format!("{} -site:{}", words.join(" "), site_of(url)))
}

/// private-web.js ARCHIVE_ASK: the Internet Archive's copy, only if one is already there.
fn archive_ask(url: &str) -> String {
    format!("https://archive.org/wayback/available?url={}", crate::files::encode_uri_component(url))
}

/// The bytes of a form value as URLSearchParams reads and writes them.
fn form_decode(s: &str) -> String {
    let b = s.replace('+', " ");
    let b = b.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' {
            if let (Some(h), Some(l)) = (b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c))) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn form_encode(s: &str) -> String {
    let mut o = String::new();
    for &b in s.as_bytes() {
        match b {
            b' ' => o.push('+'),
            b'*' | b'-' | b'.' | b'_' => o.push(b as char),
            _ if b.is_ascii_alphanumeric() => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// private-web.js cleanLink: known tracking bits off a link (Private web on).
pub fn clean_link(url: &str) -> String {
    let Some(mut u) = Url::parse(url) else { return url.to_string() };
    if !matches!(u.scheme.as_str(), "http" | "https") {
        return url.to_string();
    }
    const TRACK: &str = "^(utm_[a-z_]+|fbclid|gclid|gclsrc|dclid|gbraid|wbraid|msclkid|yclid|twclid|ttclid|igshid|mc_cid|mc_eid|_hsenc|_hsmi|mkt_tok|oly_anon_id|oly_enc_id|vero_id|vero_conv|li_fat_id|rb_clickid|s_cid|_ga|_gl|srsltid)$";
    if let Some(q) = &u.query {
        let pairs: Vec<(String, String)> = q.split('&').filter(|p| !p.is_empty()).map(|p| match p.split_once('=') {
            Some((k, v)) => (form_decode(k), form_decode(v)),
            None => (form_decode(p), String::new()),
        }).collect();
        if pairs.iter().any(|(k, _)| test(TRACK, "i", k)) {
            let kept: Vec<String> = pairs.iter().filter(|(k, _)| !test(TRACK, "i", k)).map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v))).collect();
            u.query = if kept.is_empty() { None } else { Some(kept.join("&")) };
        }
    }
    let hash = match &u.fragment {
        Some(f) if !f.is_empty() => format!("#{f}"),
        _ => String::new(),
    };
    if test("^#?(utm_|xtor=)", "i", &hash) {
        u.fragment = None;
    }
    let s = u.href();
    let s = s.strip_suffix('?').map(str::to_string).unwrap_or(s);
    s.replacen("?#", "#", 1)
}

/// security-web.js isPrivateHost: a name or address on the home network (or this computer).
pub fn is_private_host(host: &str) -> bool {
    let mut h = host.to_lowercase();
    h = h.trim_start_matches('[').trim_end_matches(']').to_string();
    if let Some(x) = h.strip_suffix('.') {
        h = x.to_string();
    }
    if test(r"^::ffff:\d+\.\d+\.\d+\.\d+$", "", &h) {
        h = h[7..].to_string();
    }
    if h == "localhost" || [".localhost", ".local", ".lan", ".home", ".internal"].iter().any(|e| h.ends_with(e)) {
        return true;
    }
    let v4 = h.split('.').count() == 4 && h.split('.').all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|c| c.is_ascii_digit()) && (p == "0" || !p.starts_with('0')) && p.parse::<u32>().map(|n| n <= 255).unwrap_or(false));
    if v4 {
        return test(r"^(10\.|127\.|0\.|169\.254\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.)", "", &h);
    }
    if h.contains(':') {
        if let Some(norm) = ipv6(&h) {
            // Deliberate difference from Bob (PORT.md, security): an IPv4 address carried inside an IPv6 one, in any
            // spelling (::ffff:127.0.0.1, which the address parser turns into ::ffff:7f00:1, the long form, the
            // IPv4-compatible ::7f00:1, the IPv4-translated ::ffff:0:7f00:1), is checked as the IPv4 address it
            // carries. Bob's check only knows the dotted ::ffff: spelling, which a parsed link never has.
            if let Some(v4) = embedded_v4(&norm) {
                return is_private_host(&v4);
            }
            return test("^(::1?$|f[cd]|fe80)", "", &h);
        }
    }
    false
}

/// The IPv4 address inside an IPv4-mapped (::ffff:0:0/96), IPv4-translated (::ffff:0:0:0/96) or IPv4-compatible
/// (::/96, but not :: or ::1) IPv6 address, dotted. `norm` is the parser's own form.
fn embedded_v4(norm: &str) -> Option<String> {
    let a: std::net::Ipv6Addr = norm.parse().ok()?;
    let s = a.segments();
    let tail = |s: &[u16; 8]| format!("{}.{}.{}.{}", s[6] >> 8, s[6] & 0xff, s[7] >> 8, s[7] & 0xff);
    let mapped = s[..5] == [0; 5] && s[5] == 0xffff;
    let translated = s[..4] == [0; 4] && s[4] == 0xffff && s[5] == 0;
    let compatible = s[..6] == [0; 6] && (s[6] != 0 || s[7] > 1);
    (mapped || translated || compatible).then(|| tail(&s))
}

// ---------- web-search.js pure parts ----------

/// web-search.js blockedPage: a search page's robot check.
pub fn blocked_page(status: u16, html: &str) -> bool {
    let h = js::slice(html, 20000);
    if status == 403 || status == 429 {
        return true;
    }
    if status == 202 && test("anomaly", "i", &h) {
        return true;
    }
    test(r"anomaly-modal|bots use DuckDuckGo too|<title>[^<]*captcha[^<]*</title>", "i", &h)
}

/// web-search.js robotsAllows: the group for "bob" if there is one, else "*"; the longest rule wins, Allow on a tie.
pub fn robots_allows(txt: &str, path_and_query: &str) -> bool {
    let agent = "bob";
    struct Group {
        agents: Vec<String>,
        rules: Vec<(bool, String)>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut last_was_agent = false;
    for raw in re(r"\r?\n", "").split(txt).filter_map(|l| l.ok()) {
        let line = js::trim(&rep("#.*$", "", raw, "")).to_string();
        let Some(m) = first(r"^([a-z-]+)\s*:\s*(.*)$", "i", &line) else { continue };
        let (k, v) = (m[1].to_lowercase(), js::trim(&m[2]).to_string());
        if k == "user-agent" {
            if !last_was_agent {
                groups.push(Group { agents: Vec::new(), rules: Vec::new() });
            }
            if let Some(g) = groups.last_mut() {
                g.agents.push(v.to_lowercase());
            }
            last_was_agent = true;
            continue;
        }
        last_was_agent = false;
        if k == "allow" || k == "disallow" {
            if let Some(g) = groups.last_mut() {
                g.rules.push((k == "allow", v));
            }
        }
    }
    let mine: Vec<&Group> = groups.iter().filter(|g| g.agents.iter().any(|a| a != "*" && agent.contains(a.as_str()))).collect();
    let use_: Vec<&Group> = if mine.is_empty() { groups.iter().filter(|g| g.agents.iter().any(|a| a == "*")).collect() } else { mine };
    let mut best: Option<&(bool, String)> = None;
    for r in use_.iter().flat_map(|g| g.rules.iter()) {
        if r.1.is_empty() {
            continue;
        }
        let end = r.1.ends_with('$');
        let body = if end { &r.1[..r.1.len() - 1] } else { r.1.as_str() };
        let mut esc = String::new();
        for ch in body.chars() {
            if ".+?^${}()|[]\\*".contains(ch) {
                esc.push('\\');
            }
            esc.push(ch);
        }
        let src = format!("^{}{}", esc.replace("\\*", ".*"), if end { "$" } else { "" });
        let ok = Regex::new(&jsre::translate(&src, "")).ok().and_then(|x| x.is_match(path_and_query).ok()).unwrap_or(false);
        if !ok {
            continue;
        }
        if best.map(|b| js::len16(&r.1) > js::len16(&b.1) || (js::len16(&r.1) == js::len16(&b.1) && r.0)).unwrap_or(true) {
            best = Some(r);
        }
    }
    best.map(|b| b.0).unwrap_or(true)
}

/// tools.js pieceOf: a long text in parts of `size` characters, or the part a word is in.
pub fn piece_of(text: &str, part: Option<&Value>, find: Option<&Value>, size: usize, again: &str) -> String {
    let u: Vec<u16> = text.encode_utf16().collect();
    let len = u.len();
    let total = len.div_ceil(size).max(1);
    let p = js::number(part).floor();
    let mut n = if p.is_nan() || p == 0.0 { 1.0 } else { p.max(1.0) } as usize;
    let mut note = String::new();
    let word = if js::truthy(find) { js::trim(&js::string(find)).to_string() } else { String::new() };
    if !word.is_empty() {
        let low: Vec<u16> = text.to_lowercase().encode_utf16().collect();
        let w: Vec<u16> = word.to_lowercase().encode_utf16().collect();
        let mut hits = Vec::new();
        let mut i = 0;
        while hits.len() < 200 && i + w.len() <= low.len() {
            match low[i..].windows(w.len()).position(|x| x == w.as_slice()) {
                Some(at) => {
                    hits.push(i + at);
                    i += at + w.len();
                }
                None => break,
            }
        }
        if hits.is_empty() {
            return format!("\"{word}\" isn't anywhere in it ({} characters, {total} part{}). Try a shorter or different word.", en(len), if total > 1 { "s" } else { "" });
        }
        n = hits[0] / size + 1;
        let mut parts: Vec<usize> = Vec::new();
        for h in &hits {
            let q = h / size + 1;
            if !parts.contains(&q) {
                parts.push(q);
            }
        }
        let shown: Vec<String> = parts.iter().take(20).map(|x| x.to_string()).collect();
        note = format!(
            "[Found \"{word}\" {}{} time{}, in part{} {}{}. Showing part {n}.]\n",
            hits.len(),
            if hits.len() >= 200 { "+" } else { "" },
            if hits.len() > 1 { "s" } else { "" },
            if parts.len() > 1 { "s" } else { "" },
            shown.join(", "),
            if parts.len() > 20 { " ..." } else { "" }
        );
    }
    if total == 1 {
        return format!("{note}{text}");
    }
    if n > total {
        return format!("It only has {total} parts ({} characters). That was the end.", en(len));
    }
    let body = sub16(&u, (n - 1) * size, n * size);
    let line = |c: usize| u[..c.min(len)].iter().filter(|&&x| x == 10).count() + 1;
    let end = (n * size).min(len);
    let where_ = format!("[Part {n} of {total}: characters {} to {} of {}, lines {} to {}.", en((n - 1) * size + 1), en(end), en(len), line((n - 1) * size), line(end));
    let next = if n < total { format!(" To read on, call {again} part: {}. To jump to a word, use find.]", n + 1) } else { " This is the last part.]".to_string() };
    format!("{note}{body}\n\n{where_}{next}")
}

// ---------- the state that outlives a call ----------

/// web-search.js pacing and private-web.js blockedByJob: per page, when it may be asked next, its rest and back-off,
/// its robots.txt and whether it showed a robot check; per job, the sites that turned Bob away.
#[derive(Default)]
pub struct State {
    next: HashMap<String, f64>,
    rest: HashMap<String, f64>,
    backoff: HashMap<String, f64>,
    robots: HashMap<String, (Option<String>, f64)>,
    checked: HashSet<String>,
    blocked: Vec<(String, Vec<(String, String)>)>,
    /// web-search.js running: searches under way at once.
    running: u32,
    /// web-search.js busy: the services answering a search right now (searches side by side each take another one).
    busy: Vec<&'static str>,
    /// Searches follow each other without the gap (`no_gap`).
    no_gap: bool,
}

impl State {
    /// For a trial, whose web is a file or a program on this computer: there is no real site to be polite to.
    pub fn no_gap() -> State {
        State { no_gap: true, ..State::default() }
    }
    fn note_blocked(&mut self, job: &str, url: &str, why: &str) {
        let k = if job.is_empty() { "no-job" } else { job };
        if !self.blocked.iter().any(|(j, _)| j == k) {
            self.blocked.push((k.to_string(), Vec::new()));
            if self.blocked.len() > 200 {
                self.blocked.remove(0);
            }
        }
        let site = site_of(url);
        if let Some((_, m)) = self.blocked.iter_mut().find(|(j, _)| j == k) {
            match m.iter_mut().find(|(s, _)| *s == site) {
                Some(x) => x.1 = why.to_string(),
                None => m.push((site, why.to_string())),
            }
        }
    }
    fn blocked_why(&self, job: &str, url: &str) -> String {
        let k = if job.is_empty() { "no-job" } else { job };
        let site = site_of(url);
        self.blocked.iter().find(|(j, _)| j == k).and_then(|(_, m)| m.iter().find(|(s, _)| *s == site)).map(|(_, w)| w.clone()).unwrap_or_default()
    }
}

/// The state Bob's web tools share while the brain runs (web-search.js keeps it at module level).
pub fn shared_state() -> Arc<Mutex<State>> {
    static S: OnceLock<Arc<Mutex<State>>> = OnceLock::new();
    S.get_or_init(|| Arc::new(Mutex::new(State::default()))).clone()
}

type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;
/// secret-box.js keyValue: a key by its name (the environment's, else the one saved in Settings), "" when none.
pub type KeyFn = Arc<dyn Fn(&str) -> String + Send + Sync>;
type Wait = Arc<dyn Fn(f64, &Cut) -> Result<(), String> + Send + Sync>;

/// What a web tool call runs with: the way to the web, Stop, the shared state, the job (for the blocked sites), the
/// answer's free-page count (Node's ctx.freeSearches; None where there is no answer, as in a routine), the clock and
/// the randomness, and the waits (the pacing gap, and fetchRetry's pause).
pub struct Web {
    pub fetch: Arc<dyn Fetch>,
    pub cut: Arc<Cut>,
    pub state: Arc<Mutex<State>>,
    pub job: String,
    pub free: Option<Arc<AtomicU32>>,
    pub now: Clock,
    pub rand: Clock,
    pub retry_rand: Clock,
    pub wait: Wait,
    pub pause: Wait,
    pub key: KeyFn,
    /// The pages read, for Remember what it looks up (looked_up.rs); None where nobody keeps them.
    pub seen: Option<Arc<Mutex<Vec<Seen>>>>,
}

/// A public page as it was read: where it was found after any redirects, and its text (HTML as it came, or a
/// document's words).
#[derive(Debug, Clone)]
pub struct Seen {
    pub url: String,
    pub html: bool,
    pub text: String,
}

/// Reads one page for `looked_up`, and nothing else in its place when the site refuses.
pub fn read_once(w: &Web, cfg: &Value, url: &str) -> Vec<Seen> {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let w = Web { fetch: w.fetch.clone(), cut: w.cut.clone(), state: w.state.clone(), job: w.job.clone(), free: None, now: w.now.clone(), rand: w.rand.clone(), retry_rand: w.retry_rand.clone(), wait: w.wait.clone(), pause: w.pause.clone(), key: w.key.clone(), seen: Some(seen.clone()) };
    let pw = PrivateWeb::of(cfg);
    if w.state.lock().unwrap().blocked_why(&w.job, url).is_empty() {
        let _ = Page { w: &w, pw: &pw, cfg, part: None, find: None }.read(url);
    }
    let got = std::mem::take(&mut *seen.lock().unwrap());
    got
}

/// A real wait that Stop ends ("Stopped."), checked every 50 ms.
fn sleep(ms: f64, cut: &Cut) -> Result<(), String> {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms.max(0.0) as u64);
    loop {
        if cut.is_cut() {
            return Err("Stopped.".into());
        }
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(std::time::Duration::from_millis(50)));
    }
}

fn random() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    (h.finish() >> 11) as f64 / (1u64 << 53) as f64
}

impl Web {
    /// The real clock, waits and randomness, and the brain's shared state.
    pub fn real(fetch: Arc<dyn Fetch>, cut: Arc<Cut>, job: &str, free: Option<Arc<AtomicU32>>) -> Web {
        Web { fetch, cut, state: shared_state(), job: job.to_string(), free, now: Arc::new(js::now_ms), rand: Arc::new(random), retry_rand: Arc::new(random), wait: Arc::new(sleep), pause: Arc::new(sleep), key: no_keys(), seen: None }
    }
}

/// No keys at all.
pub fn no_keys() -> KeyFn {
    Arc::new(|_| String::new())
}

/// The brain's keys as secret-box.js keyValue reads them: the environment's first, else the one saved in Settings
/// (keys.json, opened with the locked box). Read only when a backup search service is asked.
pub fn brain_keys(b: &crate::Brain) -> KeyFn {
    let m = b.machine.clone();
    let data = b.home.data_dir.clone();
    let bx = b.locked_box();
    Arc::new(move |name: &str| match crate::secret_box::env_key(&data, &m, name) {
        Some(v) => v,
        None => crate::secret_box::saved_key(&data, &bx, name),
    })
}

/// One answer as it comes.
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Box<dyn Read + Send>,
}

impl Resp {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    /// tools.js readCapped: up to `max` bytes, as UTF-8.
    fn capped(&mut self, max: usize) -> R<String> {
        let mut buf = Vec::new();
        match (&mut self.body).take(max as u64).read_to_end(&mut buf) {
            Ok(_) => Ok(String::from_utf8_lossy(&buf).into_owned()),
            Err(_) => thrown("terminated"),
        }
    }
    /// tools.js readBytes: the bytes as they are, up to `max`.
    fn bytes(&mut self, max: usize) -> R<Vec<u8>> {
        let mut buf = Vec::new();
        match (&mut self.body).take(max as u64).read_to_end(&mut buf) {
            Ok(_) => Ok(buf),
            Err(_) => thrown("terminated"),
        }
    }
    /// res.text(), with web-search.js's .catch(() => '').
    fn text_or_empty(&mut self) -> String {
        let mut buf = Vec::new();
        match self.body.read_to_end(&mut buf) {
            Ok(_) => String::from_utf8_lossy(&buf).into_owned(),
            Err(_) => String::new(),
        }
    }
}

/// retry.js DROPPED: a connection that went away, which fetchRetry tries once more.
fn dropped(e: &str) -> bool {
    test(r"ECONNRESET|ECONNREFUSED|EPIPE|socket hang up|fetch failed|terminated|other side closed|stopped mid-answer|UND_ERR_SOCKET|connection (?:was )?(?:reset|closed|lost)", "i", e)
}

impl Web {
    fn now(&self) -> f64 {
        (self.now)()
    }

    /// One request, redirects followed as fetch follows them (at most 20) unless `manual`.
    fn fetch_once(&self, req: &Req, url: &Url, headers: &[(String, String)], manual: bool) -> R<Resp> {
        let mut u = url.clone();
        let mut hop = 0;
        let (mut method, mut body) = (req.method.to_string(), req.body.to_vec());
        loop {
            if self.cut.is_cut() {
                return thrown(ABORTED);
            }
            if !matches!(u.scheme.as_str(), "http" | "https") {
                return thrown("fetch failed");
            }
            let sent = if req.keyed || method != "GET" || !body.is_empty() { self.fetch.send_web(&method, &u.request_target(), headers, &body, &self.cut) } else { self.fetch.open_web("GET", &u.request_target(), headers, &self.cut) };
            let o = match sent {
                Ok(o) => o,
                Err(e) => return thrown(if self.cut.is_cut() { ABORTED.to_string() } else { e }),
            };
            let r = Resp { status: o.status, headers: o.headers, body: o.body };
            let loc = r.header("location").map(str::to_string);
            if manual || ![301, 302, 303, 307, 308].contains(&r.status) || loc.is_none() {
                return Ok(r);
            }
            if hop >= 20 {
                return thrown("fetch failed");
            }
            u = match Url::join(loc.as_deref().unwrap_or(""), &u) {
                Some(n) => n,
                None => return thrown("fetch failed"),
            };
            // fetch: a 303 (and a 301 or 302 after a POST) goes on as a GET with no body.
            if (r.status == 303 && method != "HEAD") || ([301, 302].contains(&r.status) && method == "POST") {
                method = "GET".into();
                body.clear();
            }
            hop += 1;
        }
    }

    /// tools.js fetchRetry: once more after a dropped connection or a 429, 502, 503 or 504 (after its Retry-After, at
    /// most 5 seconds, or retry.js backoffMs(0, { base: 1500 })).
    /// opts.once: a service that says "too many" is never asked again (web-search.js Firecrawl).
    fn fetch_retry(&self, req: &Req, url: &Url, headers: &[(String, String)], manual: bool) -> R<Resp> {
        let backoff = || js::round(750.0 + (self.retry_rand)() * 750.0);
        let mut i = 0;
        loop {
            let r = match self.fetch_once(req, url, headers, manual) {
                Ok(r) => r,
                Err(Thrown::Error(e)) => {
                    if self.cut.is_cut() || i > 0 || !dropped(&e) {
                        return thrown(e);
                    }
                    (self.pause)(backoff(), &self.cut).map_err(Thrown::Error)?;
                    i += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            if i == 0 && !req.once && [429, 502, 503, 504].contains(&r.status) {
                let after = js::str_number(r.header("retry-after").unwrap_or(""));
                drop(r);
                (self.pause)(if after.is_finite() && after > 0.0 { (after * 1000.0).min(5000.0) } else { backoff() }, &self.cut).map_err(Thrown::Error)?;
                i += 1;
                continue;
            }
            return Ok(r);
        }
    }

    /// private-web.js webGet: Private web's headers when it's on. With a route set, Node outside the desktop app has no
    /// routed fetch (routedFetcher: no globalThis.bobRoute, and Bob ships no undici for a plain proxy), so the request
    /// stops there and never goes direct (fails closed); Lightsmith does the same.
    fn get(&self, pw: &PrivateWeb, url: &Url, headers: &[(&str, &str)], manual: bool) -> R<Resp> {
        self.request(pw, &Req { method: "GET", body: &[], keyed: false, once: false }, url, headers, manual)
    }

    /// webGet for a backup search service: its method and body, and its key kept off any command line.
    fn send(&self, pw: &PrivateWeb, method: &str, url: &Url, headers: &[(&str, &str)], body: &[u8], once: bool) -> R<Resp> {
        self.request(pw, &Req { method, body, keyed: true, once }, url, headers, false)
    }

    fn request(&self, pw: &PrivateWeb, req: &Req, url: &Url, headers: &[(&str, &str)], manual: bool) -> R<Resp> {
        if !pw.route.is_empty() {
            let socks = test("^socks", "i", &pw.route);
            return Err(Thrown::Route(if socks { "Web requests through a SOCKS proxy (such as Tor) are not supported yet, so the request was stopped rather than sent directly. Settings, Tools, Proxy." } else { "Web requests through a proxy are not supported yet, so the request was stopped rather than sent directly. Settings, Tools, Proxy." }.into()));
        }
        let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        if pw.on {
            h.retain(|(k, _)| !matches!(k.to_ascii_lowercase().as_str(), "cookie" | "referer" | "referrer" | "accept-language" | "sec-gpc"));
            h.push(("accept-language".into(), "en".into()));
            h.push(("sec-gpc".into(), "1".into()));
        }
        self.fetch_retry(req, url, &h, manual)
    }
}

/// One request: its method and body, whether it carries a key, and whether a "too many" is never asked again.
struct Req<'a> {
    method: &'a str,
    body: &'a [u8],
    keyed: bool,
    once: bool,
}

// ---------- web_search ----------

enum Free {
    Skip { checked: bool, why: String },
    Got { status: u16, ok: bool, html: String },
}

fn mins_left(ms: f64) -> String {
    let m = (ms / 60_000.0).ceil() as i64;
    format!("{m} more minute{}", if m == 1 { "" } else { "s" })
}

struct Search<'a> {
    w: &'a Web,
    pw: &'a PrivateWeb,
    turn: Option<&'a AtomicU32>,
}

impl Search<'_> {
    fn robots_ok(&self, url: &Url, now: f64) -> R<bool> {
        let origin = url.origin();
        let had = self.w.state.lock().unwrap().robots.get(&origin).cloned();
        let txt = match had {
            Some((t, until)) if until > now => t,
            _ => {
                let at = Url::parse(&format!("{origin}/robots.txt")).ok_or(Thrown::Error("Invalid URL".into()))?;
                let t = match self.w.get(self.pw, &at, &[("user-agent", UA)], false) {
                    Ok(mut r) if r.ok() => Some(r.text_or_empty()),
                    Ok(r) if (400..500).contains(&r.status) => Some(String::new()),
                    Ok(_) => None,
                    Err(Thrown::Error(e)) if e == ABORTED || e == "Stopped." => return thrown(e),
                    Err(Thrown::Error(_)) => None,
                    Err(e) => return Err(e),
                };
                let until = now + if t.is_none() { ROBOTS_DOWN_MS } else { ROBOTS_OK_MS };
                self.w.state.lock().unwrap().robots.insert(origin, (t.clone(), until));
                t
            }
        };
        Ok(match txt {
            None => false,
            Some(t) => robots_allows(&t, &format!("{}{}", url.pathname(), url.search())),
        })
    }

    /// web-search.js freePage: one free-page search, politely.
    fn free_page(&self, name: &str, url: &str) -> R<Free> {
        let u = Url::parse(url).ok_or(Thrown::Error("Invalid URL".into()))?;
        let host = u.host_port();
        if let Some(t) = self.turn {
            if t.load(Ordering::SeqCst) >= FREE_PER_ANSWER {
                return Ok(Free::Skip { checked: false, why: format!("I've used my {FREE_PER_ANSWER} free-page searches for this answer") });
            }
        }
        let (resting, checked) = {
            let s = self.w.state.lock().unwrap();
            (s.rest.get(&host).copied().unwrap_or(0.0) - self.w.now(), s.checked.contains(&host))
        };
        if resting > 0.0 && checked {
            return Ok(Free::Skip { checked: true, why: format!("{name} showed a CAPTCHA, so it is skipped for {}", mins_left(resting)) });
        }
        if resting > 0.0 {
            return Ok(Free::Skip { checked: false, why: format!("{name} asked me to slow down, so I'm leaving it alone for {}", mins_left(resting)) });
        }
        if !self.robots_ok(&u, self.w.now())? {
            return Ok(Free::Skip { checked: false, why: format!("{name}'s robots.txt asks bots not to use that page, so I don't") });
        }
        let t = self.w.now();
        let slot = {
            let mut s = self.w.state.lock().unwrap();
            let slot = t.max(s.next.get(&host).copied().unwrap_or(0.0));
            if !s.no_gap {
                s.next.insert(host.clone(), slot + GAP_MS[0] + js::round((self.w.rand)() * (GAP_MS[1] - GAP_MS[0])));
            }
            slot
        };
        if slot > t {
            (self.w.wait)(slot - t, &self.w.cut).map_err(Thrown::Error)?;
        }
        if let Some(t) = self.turn {
            t.fetch_add(1, Ordering::SeqCst);
        }
        let mut res = self.w.get(self.pw, &u, &[("user-agent", UA)], false)?;
        let html = if [200, 202, 403, 429].contains(&res.status) { res.text_or_empty() } else { String::new() };
        let now = self.w.now();
        let mut s = self.w.state.lock().unwrap();
        if res.status == 429 || res.status == 503 {
            s.checked.remove(&host);
            let after = js::str_number(res.header("retry-after").unwrap_or(""));
            let next = REST_MS[1].min(s.backoff.get(&host).copied().unwrap_or(REST_MS[0] / 2.0) * 2.0);
            s.backoff.insert(host.clone(), next);
            let wait = if after.is_finite() && after > 0.0 { (after * 1000.0).min(3_600_000.0) } else { 0.0 };
            s.rest.insert(host, now + wait.max(next));
        } else if blocked_page(res.status, &html) {
            s.checked.insert(host.clone());
            s.rest.insert(host, now + BLOCK_REST_MS);
        } else {
            s.checked.remove(&host);
            s.backoff.remove(&host);
        }
        Ok(Free::Got { status: res.status, ok: res.ok(), html })
    }

    /// web-search.js webSearch: searches under way at once are side by side.
    fn search(&self, cfg: &Value, query: &str, when: &str, person: bool) -> R<String> {
        let side_by_side = {
            let mut st = self.w.state.lock().unwrap();
            st.running += 1;
            st.running > 1
        };
        let out = self.once(cfg, query, when, person, side_by_side);
        self.w.state.lock().unwrap().running -= 1;
        out
    }

    /// web-search.js searchOnce: the free pages, and the backup services when they're on.
    fn once(&self, cfg: &Value, query: &str, when: &str, person: bool, side_by_side: bool) -> R<String> {
        let w = when.to_lowercase();
        let df = match w.as_str() {
            "day" => "d",
            "week" => "w",
            "month" => "m",
            "year" => "y",
            _ => "",
        };
        let q = js::trim(query).to_string();
        if q.is_empty() {
            return Ok("Give me some words to search for.".into());
        }
        let mut tried: Vec<String> = Vec::new();
        // Private web: the services turned on go first, since they only get the search words; side by side with
        // another search, the same (each takes a service of its own); the free pages come last.
        let backup = backup_on(cfg);
        let backup_first = backup && (self.pw.on || side_by_side);
        if backup_first {
            if let Some((id, list)) = self.ask_backups(cfg, &q, &w, &mut tried)? {
                return Ok(format!("(From {}, {}.)\n{}", service(id).name, if self.pw.on { "first because Private browsing is on" } else { "side by side with your other searches" }, result_lines(&list)));
            }
        }
        let enc = crate::files::encode_uri_component;
        let ddg_url = format!("https://html.duckduckgo.com/html/?q={}{}", enc(&q), if df.is_empty() { String::new() } else { format!("&df={df}") });
        let mojeek_url = format!("https://www.mojeek.com/search?q={}", enc(&q));
        let (mut list, mut why, mut blocked, mut skipped) = (Vec::new(), String::new(), Vec::<&str>::new(), Vec::<String>::new());
        let catch = |e: Thrown| -> R<String> {
            match e {
                Thrown::Error(m) if m == ABORTED || m == "Stopped." => thrown(m),
                Thrown::Error(m) => Ok(m),
                other => Err(other),
            }
        };
        match self.free_page("DuckDuckGo", &ddg_url) {
            Ok(Free::Skip { checked: true, .. }) if person => {
                blocked.push("DuckDuckGo");
                why = "DuckDuckGo showed a CAPTCHA".into();
            }
            Ok(Free::Skip { why: s, .. }) => {
                skipped.push(s.clone());
                why = s;
            }
            Ok(Free::Got { status, ok, html }) => {
                if blocked_page(status, &html) {
                    blocked.push("DuckDuckGo");
                        why = "DuckDuckGo showed a CAPTCHA".into();
                } else if ok {
                    match parse_ddg(&html) {
                        Ok(l) => list = l,
                        Err(m) => why = format!("DuckDuckGo: {m}"),
                    }
                } else {
                    why = format!("DuckDuckGo answered {status}");
                }
            }
            Err(e) => why = format!("DuckDuckGo: {}", catch(e)?),
        }
        if !list.is_empty() {
            return Ok(result_lines(&list));
        }
        match self.free_page("Mojeek", &mojeek_url) {
            Ok(Free::Skip { checked: true, .. }) if person => {
                blocked.push("Mojeek");
            }
            Ok(Free::Skip { why: s, .. }) => skipped.push(s),
            Ok(Free::Got { status, ok, html }) => {
                if blocked_page(status, &html) {
                    blocked.push("Mojeek");
                    } else if ok {
                    list = parse_mojeek(&html);
                }
            }
            Err(e) => {
                catch(e)?;
            }
        }
        if !list.is_empty() {
            return Ok(format!("(From Mojeek: {}{}.)\n{}", if why.is_empty() { "DuckDuckGo found nothing" } else { &why }, if df.is_empty() { "" } else { "; no date filter there" }, result_lines(&list)));
        }
        // The backup, only when it's on: the services in the chosen order that are ready and under their caps.
        if backup && !backup_first {
            if let Some((id, list)) = self.ask_backups(cfg, &q, &w, &mut tried)? {
                let s = service(id);
                let lead = if !blocked.is_empty() {
                    format!("the search pages are blocking this computer ({})", blocked.join(", "))
                } else if !why.is_empty() {
                    why.clone()
                } else {
                    "the free search pages found nothing".into()
                };
                return Ok(format!("(From {}, the backup search{}: {lead}{}.)\n{}", s.name, if s.keyless { " (no key)" } else { " with your key" }, if !w.is_empty() && !s.dates { "; no date filter there" } else { "" }, result_lines(&list)));
            }
        }
        // human-check.js: with "Let me finish robot checks" on, the first page's check would go to the person; there is
        // no browser window here, so whyNot says so and nothing is handed over.
        let mut seen = Vec::new();
        for s in &skipped {
            if !seen.contains(s) {
                seen.push(s.clone());
            }
        }
        let politely = if skipped.is_empty() { String::new() } else { format!(" {}.", seen.join("; ")) };
        if !blocked.is_empty() {
            let more = if !backup {
                " A search provider with your own API key can stand in: Settings, Tools, Search provider (each is off until you turn it on).".to_string()
            } else if !tried.is_empty() {
                format!(" The backup search didn't help: {}.", tried.join("; "))
            } else {
                " The search provider you turned on has no API key yet: Settings, Tools, Search provider.".to_string()
            };
            return Ok(format!("The search pages are blocking this computer right now ({} showed a CAPTCHA). CAPTCHAs are never bypassed.{politely}{more} fetch_page still works for a link you already have.", blocked.join(" and ")));
        }
        if !skipped.is_empty() && !backup {
            return Ok(format!("No results: the free search pages limit how often they can be used.{politely} A search provider with your own API key can stand in: Settings, Tools, Search provider."));
        }
        Ok(format!("No results (or the search pages changed). Try different words.{politely}{}", if tried.is_empty() { String::new() } else { format!(" The backup search: {}.", tried.join("; ")) }))
    }
}

// ---------- the backup search services (web-search.js) ----------

/// One backup search service: its id, name, the name its key is kept under, its free amount a month, whether it
/// takes a date filter, keyless (Firecrawl), and its daily allowance.
struct Service {
    id: &'static str,
    name: &'static str,
    key: &'static str,
    free: f64,
    dates: bool,
    keyless: bool,
    per_day: f64,
}

/// web-search.js SERVICES, in ORDER.
const SERVICES: [Service; 5] = [
    Service { id: "marginalia", name: "Marginalia", key: "MARGINALIA_API_KEY", free: 1000.0, dates: false, keyless: false, per_day: 0.0 },
    Service { id: "brave", name: "Brave Search", key: "BRAVE_SEARCH_API_KEY", free: 1000.0, dates: true, keyless: false, per_day: 0.0 },
    Service { id: "mojeek", name: "Mojeek", key: "MOJEEK_API_KEY", free: 1000.0, dates: true, keyless: false, per_day: 0.0 },
    Service { id: "tavily", name: "Tavily", key: "TAVILY_API_KEY", free: 1000.0, dates: true, keyless: false, per_day: 0.0 },
    Service { id: "firecrawl", name: "Firecrawl", key: "", free: 1500.0, dates: true, keyless: true, per_day: 50.0 },
];
const MAX_CAP: f64 = 100000.0;

fn service(id: &str) -> &'static Service {
    SERVICES.iter().find(|s| s.id == id).expect("a known service")
}

/// cleanSearchBackup: which services are on, in what order, and each one's monthly cap.
struct Backup {
    on: HashSet<&'static str>,
    order: Vec<&'static str>,
    caps: HashMap<&'static str, f64>,
}

fn clean_search_backup(x: Option<&Value>) -> Backup {
    let o = x.filter(|v| v.is_object());
    let field = |k: &str| o.and_then(|o| o.get(k));
    let on = SERVICES.iter().map(|s| s.id).filter(|id| field("use").and_then(|u| u.get(*id)) == Some(&Value::Bool(true))).collect();
    let mut order: Vec<&'static str> = Vec::new();
    for v in js::concat_list(field("order").filter(|v| js::truthy(Some(v)))) {
        if let Some(s) = SERVICES.iter().find(|s| v.as_str() == Some(s.id)) {
            if !order.contains(&s.id) {
                order.push(s.id);
            }
        }
    }
    for s in &SERVICES {
        if !order.contains(&s.id) {
            order.push(s.id);
        }
    }
    let caps = SERVICES
        .iter()
        .map(|s| {
            let n = js::round(js::number(field("caps").and_then(|c| c.get(s.id))));
            (s.id, if n.is_finite() && n >= 0.0 { n.min(MAX_CAP) } else { s.free })
        })
        .collect();
    Backup { on, order, caps }
}

/// backupOn.
fn backup_on(cfg: &Value) -> bool {
    SERVICES.iter().any(|s| cfg.pointer(&format!("/searchBackup/use/{}", s.id)) == Some(&Value::Bool(true)))
}

/// keyFor: the key handed in for this run (the Lab's cfg.searchBackup.keys), else the saved key or the environment's
/// (secret-box.js keyValue), else "". Firecrawl needs none ("keyless").
fn key_for(w: &Web, cfg: &Value, s: &Service) -> String {
    if s.keyless {
        return "keyless".into();
    }
    if let Some(Value::String(given)) = cfg.pointer(&format!("/searchBackup/keys/{}", s.id)) {
        if !js::trim(given).is_empty() {
            return js::trim(given).to_string();
        }
    }
    js::trim(&(w.key)(s.key)).to_string()
}

/// The month and the day of a time, as toISOString writes them.
fn month_day(ms: f64) -> (String, String) {
    let iso = js::iso_time(ms);
    (iso[..7].to_string(), iso[..10].to_string())
}

fn count_file(cfg: &Value) -> Option<PathBuf> {
    let d = js::string_or_empty(cfg.get("dataDir"));
    (!d.is_empty()).then(|| Path::new(&d).join("search-backup-count.json"))
}

/// counts: the month's count per service, the day's count and the services resting until tomorrow.
fn counts(cfg: &Value, now: f64) -> Value {
    let c: Value = count_file(cfg).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let (month, day) = month_day(now);
    let ok = c.get("month").and_then(Value::as_str) == Some(month.as_str()) && c.get("used").is_some_and(|u| js::truthy(Some(u)) && (u.is_object() || u.is_array()));
    let mut out = if ok { c } else { serde_json::json!({ "month": month, "used": {} }) };
    let fresh = out.get("day").and_then(Value::as_str) != Some(day.as_str()) || !out.get("today").is_some_and(|t| js::truthy(Some(t)) && (t.is_object() || t.is_array()));
    if fresh {
        out["day"] = Value::String(day);
        out["today"] = serde_json::json!({});
        out["resting"] = serde_json::json!({});
    }
    if !out.get("resting").is_some_and(|r| js::truthy(Some(r)) && (r.is_object() || r.is_array())) {
        out["resting"] = serde_json::json!({});
    }
    out
}

fn save_counts(cfg: &Value, c: &Value) {
    if let Some(f) = count_file(cfg) {
        let _ = std::fs::write(f, c.to_string());
    }
}

/// `x[id]` of a count; an array (a hand-edited file) has no such field.
fn count_of(c: &Value, field: &str, id: &str) -> f64 {
    js::number(c.get(field).and_then(|x| x.as_object()).and_then(|x| x.get(id)))
}

fn set_count(c: &mut Value, field: &str, id: &str, v: Value) {
    if let Some(o) = c.get_mut(field).and_then(Value::as_object_mut) {
        o.insert(id.to_string(), v);
    }
}

/// countOne: counted when asked, whatever comes back.
fn count_one(cfg: &Value, id: &str, now: f64) {
    let mut c = counts(cfg, now);
    let used = or_zero(count_of(&c, "used", id)) + 1.0;
    let today = or_zero(count_of(&c, "today", id)) + 1.0;
    set_count(&mut c, "used", id, js::num(used));
    set_count(&mut c, "today", id, js::num(today));
    save_counts(cfg, &c);
}

fn or_zero(n: f64) -> f64 {
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

/// restToday: a service that said "too many" rests until tomorrow.
fn rest_today(cfg: &Value, id: &str, now: f64) {
    let mut c = counts(cfg, now);
    set_count(&mut c, "resting", id, Value::Bool(true));
    save_counts(cfg, &c);
}

/// heldBack: why a service can't be asked now ("" when it can).
fn held_back(cfg: &Value, b: &Backup, s: &Service, now: f64) -> String {
    let c = counts(cfg, now);
    let cap = b.caps[s.id];
    if or_zero(count_of(&c, "used", s.id)) >= cap {
        return format!("{} is at its monthly cap ({})", s.name, js::num_text(cap));
    }
    if js::truthy(c.get("resting").and_then(|r| r.as_object()).and_then(|r| r.get(s.id))) {
        return format!("{} said it had enough for today", s.name);
    }
    if s.per_day > 0.0 && or_zero(count_of(&c, "today", s.id)) >= s.per_day {
        return format!("{} is at its {} a day", s.name, js::num_text(s.per_day));
    }
    String::new()
}

/// short: spaces squeezed, trimmed, cut to n.
fn short(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    js::slice(js::trim(&rep(r"\s+", "g", &s, " ")), n)
}

/// listOf: up to `max` results with an http or https link.
fn list_of(arr: Option<&Value>, map: impl Fn(&Value) -> Found, max: usize) -> Vec<Found> {
    js::concat_list(arr.filter(|v| js::truthy(Some(v)))).iter().map(map).filter(|r| test(r"^https?:\/\/", "", &r.url)).take(max).collect()
}

/// `a || b` on two answer fields.
fn either<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    if js::truthy(a) {
        a
    } else {
        b
    }
}

/// A service's own failure: its words, and whether it said "too many" (e.limit).
enum Asked {
    Got(Vec<Found>),
    Failed { why: String, limit: bool },
}

/// `await r.json()`: the answer as JSON, or the SyntaxError's words.
fn json_of(r: &mut Resp) -> Result<Value, String> {
    let t = r.text_or_empty();
    if js::trim(&t).is_empty() {
        return Err("Unexpected end of JSON input".into());
    }
    serde_json::from_str(&t).map_err(|_| "the answer isn't JSON".to_string())
}

impl Search<'_> {
    /// One backup request through webGet and fetchRetry, the key never on a command line.
    fn ask_service(&self, method: &str, url: &str, headers: &[(&str, &str)], body: &str, once: bool) -> R<Resp> {
        let u = Url::parse(url).ok_or(Thrown::Error("Invalid URL".into()))?;
        self.w.send(self.pw, method, &u, headers, body.as_bytes(), once)
    }

    /// web-search.js ASK: each service's search, as { title, url, snippet }.
    fn ask(&self, id: &str, query: &str, when: &str, key: &str, max: usize) -> R<Asked> {
        let enc = crate::files::encode_uri_component;
        let failed = |why: String| Ok(Asked::Failed { why, limit: false });
        macro_rules! json_or_fail {
            ($r:expr) => {
                match json_of(&mut $r) {
                    Ok(j) => j,
                    Err(e) => return failed(e),
                }
            };
        }
        let get = |x: &Value, k: &str| x.get(k).cloned();
        match id {
            "marginalia" => {
                let mut r = self.ask_service("GET", &format!("https://api2.marginalia-search.com/search?query={}&count={max}", enc(query)), &[("API-Key", key), ("accept", "application/json")], "", false)?;
                if !r.ok() {
                    return failed(format!("answered {}", r.status));
                }
                let j = json_or_fail!(r);
                Ok(Asked::Got(list_of(j.get("results"), |x| Found { title: short(get(x, "title").as_ref(), 200), url: js::string_or_empty(x.get("url")), snippet: short(get(x, "description").as_ref(), 400) }, max)))
            }
            "brave" => {
                let fresh = match when {
                    "day" => "&freshness=pd",
                    "week" => "&freshness=pw",
                    "month" => "&freshness=pm",
                    "year" => "&freshness=py",
                    _ => "",
                };
                let mut r = self.ask_service("GET", &format!("https://api.search.brave.com/res/v1/web/search?q={}&count={max}{fresh}", enc(query)), &[("X-Subscription-Token", key), ("accept", "application/json")], "", false)?;
                if !r.ok() {
                    return failed(format!("answered {}", r.status));
                }
                let j = json_or_fail!(r);
                // Brave marks the matching words in bold.
                let bare = |v: Option<&Value>| Value::String(rep("<[^>]+>", "g", &js::string_or_empty(v), ""));
                Ok(Asked::Got(list_of(j.pointer("/web/results"), |x| Found { title: short(Some(&bare(x.get("title"))), 200), url: js::string_or_empty(x.get("url")), snippet: short(Some(&bare(x.get("description"))), 400) }, max)))
            }
            "mojeek" => {
                let since = match when {
                    "day" | "month" | "year" => format!("&since={when}"),
                    _ => String::new(),
                };
                let mut r = self.ask_service("GET", &format!("https://www.mojeek.com/search?q={}&fmt=json&t={max}&api_key={}{since}", enc(query), enc(key)), &[("accept", "application/json")], "", false)?;
                if !r.ok() {
                    return failed(format!("answered {}", r.status));
                }
                let j = json_or_fail!(r);
                let status = j.pointer("/response/status");
                if js::truthy(status) && status != Some(&Value::String("OK".into())) {
                    return failed(short(status, 120));
                }
                Ok(Asked::Got(list_of(j.pointer("/response/results"), |x| Found { title: short(get(x, "title").as_ref(), 200), url: js::string_or_empty(x.get("url")), snippet: short(get(x, "desc").as_ref(), 400) }, max)))
            }
            "tavily" => {
                let mut body = serde_json::json!({ "query": query, "max_results": max, "search_depth": "basic" });
                if !when.is_empty() {
                    body["time_range"] = Value::String(when.to_string());
                }
                let auth = format!("Bearer {key}");
                let mut r = self.ask_service("POST", "https://api.tavily.com/search", &[("authorization", &auth), ("content-type", "application/json")], &body.to_string(), false)?;
                if !r.ok() {
                    return failed(format!("answered {}", r.status));
                }
                let j = json_or_fail!(r);
                Ok(Asked::Got(list_of(j.get("results"), |x| Found { title: short(get(x, "title").as_ref(), 200), url: js::string_or_empty(x.get("url")), snippet: short(get(x, "content").as_ref(), 400) }, max)))
            }
            _ => {
                // Firecrawl's keyless search: only the words (and the date filter) go out.
                let mut body = serde_json::json!({ "query": query, "limit": max });
                let tbs = match when {
                    "day" => "qdr:d",
                    "week" => "qdr:w",
                    "month" => "qdr:m",
                    "year" => "qdr:y",
                    _ => "",
                };
                if !tbs.is_empty() {
                    body["tbs"] = Value::String(tbs.into());
                }
                let mut r = self.ask_service("POST", "https://api.firecrawl.dev/v2/search", &[("content-type", "application/json"), ("accept", "application/json")], &body.to_string(), true)?;
                let j = json_of(&mut r).unwrap_or(Value::Null);
                let err = js::string_or_empty(j.get("error"));
                let limit_words = test("limit|quota|too many", "i", &err);
                if r.status == 429 || (!r.ok() && limit_words) {
                    return Ok(Asked::Failed { why: "said it had enough for today".into(), limit: true });
                }
                if !r.ok() {
                    return failed(format!("answered {}", r.status));
                }
                if js::truthy(Some(&j)) && j.get("success") == Some(&Value::Bool(false)) {
                    let why = if js::truthy(j.get("error")) { short(j.get("error"), 120) } else { "said no".into() };
                    return Ok(Asked::Failed { why, limit: limit_words });
                }
                let web = match j.get("data") {
                    Some(Value::Array(_)) => j.get("data"),
                    _ => j.pointer("/data/web"),
                };
                Ok(Asked::Got(list_of(
                    web,
                    |x| Found { title: short(either(x.get("title"), x.pointer("/metadata/title")), 200), url: js::string_or_empty(x.get("url")), snippet: short(either(x.get("description"), x.pointer("/metadata/description")), 400) },
                    max,
                )))
            }
        }
    }

    /// askBackups: the services turned on, in the chosen order (one already busy with a search side by side goes
    /// last), the first that answers with results; what happened goes in `tried`.
    fn ask_backups(&self, cfg: &Value, q: &str, w: &str, tried: &mut Vec<String>) -> R<Option<(&'static str, Vec<Found>)>> {
        let b = clean_search_backup(cfg.get("searchBackup"));
        let order: Vec<&'static str> = {
            let busy = &self.w.state.lock().unwrap().busy;
            b.order.iter().filter(|id| !busy.contains(*id)).chain(b.order.iter().filter(|id| busy.contains(*id))).copied().collect()
        };
        for id in order {
            if !b.on.contains(id) {
                continue;
            }
            let s = service(id);
            let k = key_for(self.w, cfg, s);
            if k.is_empty() {
                continue;
            }
            let held = held_back(cfg, &b, s, self.w.now());
            if !held.is_empty() {
                tried.push(held);
                continue;
            }
            count_one(cfg, id, self.w.now());
            self.w.state.lock().unwrap().busy.push(id);
            let got = self.ask(id, q, w, &k, 8);
            self.w.state.lock().unwrap().busy.retain(|x| *x != id);
            // A key, a status or a long answer never goes in what Bob says back.
            let plain = |why: &str| js::slice(js::trim(&rep(r"\s+", "g", &why.split(k.as_str()).collect::<Vec<_>>().join("…"), " ")), 120);
            match got {
                Ok(Asked::Got(list)) if !list.is_empty() => return Ok(Some((id, list))),
                Ok(Asked::Got(_)) => tried.push(format!("{} found nothing", s.name)),
                Ok(Asked::Failed { why, limit }) => {
                    if limit {
                        rest_today(cfg, id, self.w.now());
                    }
                    tried.push(format!("{} {}", s.name, plain(&why)));
                }
                Err(Thrown::Error(m)) if m == ABORTED || m == "Stopped." => return thrown(m),
                Err(Thrown::Error(m)) => tried.push(format!("{} {}", s.name, plain(&m))),
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }
}


// ---------- fetch_page ----------

enum Got {
    Text(String),
    Blocked(String),
    Says(String),
}

struct Page<'a> {
    w: &'a Web,
    pw: &'a PrivateWeb,
    cfg: &'a Value,
    part: Option<&'a Value>,
    find: Option<&'a Value>,
}

/// fetch_page's home-network refusal while the Browser Hand is on.
pub const HOME_BROWSER: &str = "I don't open addresses on the home network. The Browser Hand is on: browser_open can open this address.";

impl Page<'_> {
    fn piece(&self, text: &str) -> String {
        piece_of(text, self.part, self.find, MAX_PAGE, AGAIN)
    }

    /// tools.js readPage: redirects followed by hand, so every hop gets the home-network check.
    fn read(&self, address: &str) -> R<Got> {
        let mut u = Url::parse(address).ok_or(Thrown::Error("Invalid URL".into()))?;
        let mut hop = 0;
        let mut res = loop {
            if !matches!(u.scheme.as_str(), "http" | "https") {
                return thrown("Only http and https links.");
            }
            if is_private_host(u.hostname()) {
                // Lightsmith (Models issue 190): with the Browser Hand on, say which tool can open it. The refusal stays.
                let h = crate::hands::settings(self.cfg);
                if h["enabled"] == true && h["held"] != true && h["browser"]["on"] == true {
                    return thrown(HOME_BROWSER);
                }
                return thrown("I don't open addresses on the home network.");
            }
            let res = self.w.get(self.pw, &u, &[("user-agent", UA)], true)?;
            let next = if (300..400).contains(&res.status) { res.header("location").filter(|l| !l.is_empty()).map(str::to_string) } else { None };
            let Some(next) = next else { break res };
            if hop >= 5 {
                return thrown("That link redirects too many times.");
            }
            u = Url::join(&next, &u).ok_or(Thrown::Error("Invalid URL".into()))?;
            hop += 1;
        };
        let kind = res.header("content-type").unwrap_or("").to_string();
        if matches!(res.status, 401 | 403 | 429) {
            let body = res.capped(30000).unwrap_or_default();
            return Ok(Got::Blocked(page_block(res.status, &body)));
        }
        let doc = doc_kind(&kind, &u);
        if !doc.is_empty() {
            // Item 18: a PDF or Office document is read like one on the drive (doc-text.js), up to MAX_DOC_DOWNLOAD.
            let buf = res.bytes(MAX_DOC_DOWNLOAD)?;
            return Ok(match super::doc_text::doc_text_from(&buf, &doc) {
                Err(e) => Got::Says(format!("That link is a .{doc} file I couldn't read: {}", e.message)),
                Ok(w) if js::trim(&w).is_empty() => Got::Says(format!("That link is a .{doc} file with no text in it (perhaps only pictures of pages).")),
                Ok(w) => {
                    self.saw(res.status, &u, false, &w);
                    Got::Text(w)
                }
            });
        }
        if !test("text|html|json|xml", "", &kind) {
            return Ok(Got::Says(format!("That link is a {}, not a page or a document I read. I won't download it.", if kind.is_empty() { "file" } else { &kind })));
        }
        let raw = res.capped(MAX_PAGE_BYTES)?;
        let blocked = if test("html", "", &kind) { page_block(res.status, &raw) } else { String::new() };
        if !blocked.is_empty() {
            return Ok(Got::Blocked(blocked));
        }
        let plain = test(r"^(text/(plain|markdown|csv|x-|javascript|css)|application/(json|javascript|x-|xml|yaml|toml))", "i", &kind) || test(r"^(raw\.githubusercontent\.com|gist\.githubusercontent\.com)$", "i", u.hostname());
        self.saw(res.status, &u, test("html", "", &kind) && !plain, &raw);
        Ok(Got::Text(if plain { raw } else { main_text(&raw) }))
    }

    /// Notes a page that was there (not an error page) for whoever keeps them.
    fn saw(&self, status: u16, u: &Url, html: bool, text: &str) {
        if let Some(seen) = self.w.seen.as_ref().filter(|_| status == 200) {
            seen.lock().unwrap().push(Seen { url: u.href(), html, text: text.to_string() });
        }
    }

    /// tools.js elsewhere: the same facts from up to 3 other sources, never the blocked site again.
    fn elsewhere(&self, link: &str, why: &str) -> R<String> {
        let site = site_of(link);
        let lead = format!("{site} turned me away ({why}), and I don't get past those.");
        if !self.pw.other_sources {
            return Ok(format!("{lead} Try web_search for the same facts on another site."));
        }
        let mut tried: Vec<String> = Vec::new();
        let mut candidates: Vec<String> = Vec::new();
        let q = same_facts_query(link).map_err(Thrown::Error)?;
        if !q.is_empty() {
            let s = Search { w: self.w, pw: self.pw, turn: None };
            match s.search(self.cfg, &q, "", false) {
                Ok(found) => {
                    for m in all(r"^ {3}(https?://\S+)$", "gm", &found) {
                        if site_of(&m[1]) != site && self.w.state.lock().unwrap().blocked_why(&self.w.job, &m[1]).is_empty() {
                            candidates.push(m[1].clone());
                        }
                    }
                }
                Err(Thrown::Error(e)) if self.w.cut.is_cut() => return thrown(e),
                Err(Thrown::Error(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let mut order: Vec<String> = Vec::new();
        if let Some(c) = candidates.first() {
            order.push(c.clone());
        }
        order.push("archive".into());
        order.extend(candidates.iter().skip(1).take(2).cloned());
        for c in order {
            if tried.len() >= MAX_OTHER_SOURCES {
                break;
            }
            let mut address = c.clone();
            if c == "archive" {
                let ask = Url::parse(&archive_ask(link)).ok_or(Thrown::Error("Invalid URL".into()))?;
                match self.w.get(self.pw, &ask, &[("accept", "application/json")], false) {
                    Ok(mut r) => {
                        let j: Option<Value> = if r.ok() { serde_json::from_str(&r.text_or_empty()).ok() } else { None };
                        let snap = j.as_ref().and_then(|j| j.pointer("/archived_snapshots/closest"));
                        let url = snap.and_then(|s| s.get("url")).filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
                        if !(snap.map(|s| js::truthy(s.get("available"))).unwrap_or(false) && test(r"^https?://web\.archive\.org/", "", &url)) {
                            tried.push("the Internet Archive (no copy there)".into());
                            continue;
                        }
                        address = rep("^http:", "", &url, "https:");
                    }
                    Err(Thrown::Error(e)) if self.w.cut.is_cut() => return thrown(e),
                    Err(Thrown::Error(_)) => {
                        tried.push("the Internet Archive (no answer)".into());
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            let name = if c == "archive" { "the Internet Archive's copy".to_string() } else { site_of(&address) };
            match self.read(&address) {
                Ok(Got::Blocked(b)) => {
                    self.w.state.lock().unwrap().note_blocked(&self.w.job, &address, &b);
                    tried.push(format!("{name} (also turned me away)"));
                }
                Ok(Got::Says(_)) => tried.push(format!("{name} (nothing to read)")),
                Ok(Got::Text(t)) if js::len16(js::trim(&t)) < 200 => tried.push(format!("{name} (nothing to read)")),
                Ok(Got::Text(t)) => {
                    let skipped = if tried.is_empty() { String::new() } else { format!(". Skipped: {}", tried.join("; ")) };
                    return Ok(format!("({lead} So I read the same facts from {name} instead: {address}{skipped}.)\n{}", self.piece(&t)));
                }
                Err(Thrown::Error(e)) if self.w.cut.is_cut() => return thrown(e),
                Err(Thrown::Error(e)) => tried.push(format!("{name} ({})", js::slice(&e, 60))),
                Err(e) => return Err(e),
            }
        }
        let list = if tried.is_empty() { "to find another source, and found none".to_string() } else { tried.join("; ") };
        Ok(format!("{lead} I tried {list}. Try web_search with other words."))
    }
}

fn fetch_page(w: &Web, cfg: &Value, args: &Value) -> R<String> {
    let url_v = args.get("url");
    let given = js::trim(&match url_v {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    })
    .to_string();
    let mut url = js::string(url_v);
    if !test(r#"^https?://[^\s"'{}<>]+$"#, "i", &given) {
        match first(r#"https?://[^\s"'{}<>\\]+"#, "i", &given) {
            Some(m) => url = m[0].clone(),
            None => return thrown(format!("\"{}\" isn't a web link. Give just the address, like https://example.com/page.", js::slice(&given, 80))),
        }
    }
    let pw = PrivateWeb::of(cfg);
    let link = if pw.on { clean_link(&url) } else { url };
    let page = Page { w, pw: &pw, cfg, part: args.get("part"), find: args.get("find") };
    // human-check.js: no browser window here, so a page read through one (viaWindow) never comes, and a check is never
    // handed over (whyNot: "no browser window here"); the page counts as blocked, as with the switch off.
    let before = w.state.lock().unwrap().blocked_why(&w.job, &link);
    if !before.is_empty() {
        return page.elsewhere(&link, &before);
    }
    match page.read(&link)? {
        Got::Blocked(why) => {
            w.state.lock().unwrap().note_blocked(&w.job, &link, &why);
            page.elsewhere(&link, &why)
        }
        Got::Says(s) => Ok(s),
        Got::Text(t) => Ok(page.piece(&t)),
    }
}

/// Runs web_search or fetch_page. Ok(Err) is a thrown error ("Error: ..." in the loop).
pub fn run(w: &Web, cfg: &Value, name: &str, args: &Value) -> Built<Result<String, String>> {
    let out = match name {
        "fetch_page" => fetch_page(w, cfg, args),
        _ => {
            let pw = PrivateWeb::of(cfg);
            let s = Search { w, pw: &pw, turn: w.free.as_deref() };
            let q = if js::truthy(args.get("query")) { js::string(args.get("query")) } else { String::new() };
            let when = if js::truthy(args.get("when")) { js::string(args.get("when")) } else { String::new() };
            s.search(cfg, &q, &when, pw.human_check)
        }
    };
    match out {
        Ok(t) => Ok(Ok(t)),
        Err(Thrown::Error(m)) | Err(Thrown::Route(m)) => Ok(Err(m)),
        Err(Thrown::Un(u)) => Err(u),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::Opened;
    use serde_json::json;
    use std::path::PathBuf;

    struct Fake {
        routes: Mutex<Value>,
        used: Mutex<HashMap<String, usize>>,
        asked: Mutex<Vec<Value>>,
    }

    impl Fetch for Fake {
        fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
            self.send_web(method, url, headers, &[], cut)
        }
        fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], _cut: &Arc<Cut>) -> Result<Opened, String> {
            let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
            h.sort();
            let mut rec = vec![json!(method), json!(url), Value::Array(h.iter().map(|(k, v)| json!([k, v])).collect())];
            if !body.is_empty() {
                rec.push(json!(String::from_utf8_lossy(body)));
            }
            self.asked.lock().unwrap().push(Value::Array(rec));
            let routes = self.routes.lock().unwrap();
            let mut r = routes.get(url).cloned();
            if let Some(Value::Array(list)) = &r {
                let mut used = self.used.lock().unwrap();
                let i = used.entry(url.to_string()).or_insert(0);
                r = Some(list[(*i).min(list.len() - 1)].clone());
                *i += 1;
            }
            let r = r.unwrap_or_else(|| json!({ "status": 404, "headers": { "content-type": "text/plain" }, "body": "no such fake page" }));
            if let Some(t) = r.get("throw") {
                return Err(t.as_str().unwrap_or("").to_string());
            }
            let headers = r["headers"].as_object().map(|o| o.iter().map(|(k, v)| (k.to_lowercase(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
            // A body given as { b64 } is those bytes (a document).
            let body = match r["body"].get("b64").and_then(Value::as_str) {
                Some(b) => crate::agent::doc_text::from_base64(b),
                None => r["body"].as_str().unwrap_or("").as_bytes().to_vec(),
            };
            Ok(Opened { status: r["status"].as_u64().unwrap_or(0) as u16, headers, body: Box::new(std::io::Cursor::new(body)) })
        }
    }

    #[test]
    fn the_web_tools_match_node() {
        let p: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "golden", "web.json"].iter().collect();
        let g: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")).unwrap();
        let fake = Arc::new(Fake { routes: Mutex::new(json!({})), used: Mutex::new(HashMap::new()), asked: Mutex::new(Vec::new()) });
        let clock = Arc::new(Mutex::new(g["start"].as_f64().unwrap()));
        let waits = Arc::new(Mutex::new(Vec::<f64>::new()));
        let (c1, c2, w1) = (clock.clone(), clock.clone(), waits.clone());
        let state = Arc::new(Mutex::new(State::default()));
        // Node's dataDir for the backup search counts: a fresh folder, as gen-web.mjs makes one.
        let data = std::env::temp_dir().join(format!("ls-web-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let mut checked = 0;
        for c in g["cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            *clock.lock().unwrap() += c["advance"].as_f64().unwrap();
            *fake.routes.lock().unwrap() = c["routes"].clone();
            fake.used.lock().unwrap().clear();
            fake.asked.lock().unwrap().clear();
            waits.lock().unwrap().clear();
            let free = c["freeSearches"].as_u64().map(|n| Arc::new(AtomicU32::new(n as u32)));
            let (c1, c2, w1) = (c1.clone(), c2.clone(), w1.clone());
            let web = Web {
                fetch: fake.clone(),
                cut: Cut::new(),
                state: state.clone(),
                job: c["job"].as_str().unwrap().to_string(),
                free: free.clone(),
                now: Arc::new(move || *c1.lock().unwrap()),
                rand: Arc::new(|| 0.25),
                retry_rand: Arc::new(|| 0.5),
                wait: Arc::new(move |ms, _| {
                    w1.lock().unwrap().push(ms);
                    *c2.lock().unwrap() += ms;
                    Ok(())
                }),
                pause: Arc::new(|_, _| Ok(())),
                key: {
                    let env = c["env"].clone();
                    Arc::new(move |name: &str| env.get(name).and_then(Value::as_str).unwrap_or("").to_string())
                },
                seen: None,
            };
            let mut cfg = json!({ "webSearch": true, "dataDir": data.to_string_lossy() });
            if !c["privateWeb"].is_null() {
                cfg["privateWeb"] = c["privateWeb"].clone();
            }
            if !c["searchBackup"].is_null() {
                cfg["searchBackup"] = c["searchBackup"].clone();
            }
            let said = match run(&web, &cfg, c["tool"].as_str().unwrap(), &c["args"]) {
                Ok(Ok(t)) => json!({ "ok": t }),
                Ok(Err(m)) => json!({ "error": m }),
                Err(u) => panic!("{name}: {u}"),
            };
            // Deliberate difference from Bob (PORT.md, security): Node reads [::ffff:127.0.0.1] (this computer); Lightsmith
            // refuses it before asking anything.
            if name == "v4-mapped" {
                assert_eq!(c["said"]["ok"].as_str().map(|s| !s.is_empty()), Some(true), "{name}: Node read it");
                assert_eq!(said, json!({ "error": "I don't open addresses on the home network." }), "{name}: refused here");
                assert!(fake.asked.lock().unwrap().is_empty(), "{name}: nothing asked");
                checked += 1;
                continue;
            }
            let lightsmith = super::super::house::value_as_lightsmith;
            assert_eq!(said, lightsmith(&c["said"]), "{name}: what it said");
            assert_eq!(Value::Array(fake.asked.lock().unwrap().clone()), lightsmith(&c["asked"]), "{name}: what it asked");
            let node_waits: Vec<f64> = c["waits"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            assert_eq!(waits.lock().unwrap().clone(), node_waits, "{name}: its waits");
            if let Some(f) = free {
                assert_eq!(json!(f.load(Ordering::SeqCst)), c["freeAfter"], "{name}: free-page searches");
            }
            let counted: Value = std::fs::read_to_string(data.join("search-backup-count.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            assert_eq!(counted, c["counts"], "{name}: the backup search counts");
            checked += 1;
        }
        let _ = std::fs::remove_dir_all(&data);
        assert!(checked >= 60, "{checked} cases");
    }

    fn quiet_web(routes: Value) -> Web {
        let fake = Arc::new(Fake { routes: Mutex::new(routes), used: Mutex::new(HashMap::new()), asked: Mutex::new(Vec::new()) });
        Web { fetch: fake, cut: Cut::new(), state: Arc::new(Mutex::new(State::default())), job: String::new(), free: None, now: Arc::new(|| 0.0), rand: Arc::new(|| 0.0), retry_rand: Arc::new(|| 0.0), wait: Arc::new(|_, _| Ok(())), pause: Arc::new(|_, _| Ok(())), key: no_keys(), seen: None }
    }

    #[test]
    fn only_a_trial_searches_without_the_gap() {
        let page = json!({ "status": 200, "headers": { "content-type": "text/html" }, "body": "<a class=\"result__a\" href=\"https://lamps.example/\">Lamps</a><a class=\"result__snippet\" href=\"#\">Lamps.</a>" });
        for (state, gaps) in [(State::default(), 1), (State::no_gap(), 0)] {
            let mut w = quiet_web(json!({ "https://html.duckduckgo.com/html/?q=lamps": page, "https://html.duckduckgo.com/html/?q=oil": page }));
            let waits = Arc::new(Mutex::new(Vec::new()));
            let seen = waits.clone();
            w.state = Arc::new(Mutex::new(state));
            w.wait = Arc::new(move |ms, _| Ok(seen.lock().unwrap().push(ms)));
            for q in ["lamps", "oil"] {
                let said = run(&w, &json!({ "webSearch": true }), "web_search", &json!({ "query": q })).unwrap().unwrap();
                assert!(said.contains("lamps.example"), "{said}");
            }
            assert_eq!(waits.lock().unwrap().len(), gaps);
        }
    }

    /// private-web.js webGet without the desktop app: a route set means every request stops (fails closed), with the
    /// route's kind named, and nothing goes direct; the error is never caught along the way (e.route).
    #[test]
    fn a_private_web_route_fails_closed() {
        let pages = json!({ "https://docs.example/a": { "status": 200, "headers": { "content-type": "text/plain" }, "body": "words" } });
        let socks = json!({ "webSearch": true, "privateWeb": { "route": "socks5://127.0.0.1:9050" } });
        let proxy = json!({ "webSearch": true, "privateWeb": { "on": true, "route": "http://127.0.0.1:8080/" } });
        let socks_says = "Web requests through a SOCKS proxy (such as Tor) are not supported yet, so the request was stopped rather than sent directly. Settings, Tools, Proxy.";
        let proxy_says = "Web requests through a proxy are not supported yet, so the request was stopped rather than sent directly. Settings, Tools, Proxy.";
        for (cfg, says) in [(&socks, socks_says), (&proxy, proxy_says)] {
            for (tool, args) in [("fetch_page", json!({ "url": "https://docs.example/a" })), ("web_search", json!({ "query": "lamps" }))] {
                let w = quiet_web(pages.clone());
                assert_eq!(run(&w, cfg, tool, &args).unwrap(), Err(says.to_string()), "{tool}");
            }
        }
        // A route that isn't one (cleanPrivateWeb drops it): the request goes direct as usual.
        let w = quiet_web(pages);
        let odd = json!({ "webSearch": true, "privateWeb": { "route": "ftp://127.0.0.1:21" } });
        assert_eq!(run(&w, &odd, "fetch_page", &json!({ "url": "https://docs.example/a" })).unwrap(), Ok("words".to_string()));
    }

    /// Deliberate difference from Bob (PORT.md, security): IPv4 addresses inside IPv6 ones are checked as IPv4.
    #[test]
    fn home_network_addresses_inside_ipv6_are_refused() {
        for form in [
            "[::ffff:127.0.0.1]",
            "[::ffff:7f00:1]",
            "[0:0:0:0:0:ffff:7f00:1]",
            "[::FFFF:192.168.1.1]",
            "[::ffff:c0a8:101]",
            "[::ffff:10.0.0.1]",
            "[::ffff:a9fe:a9fe]",
            "[::127.0.0.1]",
            "[::7f00:1]",
            "[::c0a8:101]",
            "[::ffff:0:7f00:1]",
            "[::ffff:0:10.1.2.3]",
            "::ffff:127.0.0.1",
            "[::ffff:0.0.0.0]",
            "[::ffff:100.64.0.1]",
            "[::ffff:172.16.0.1]",
        ] {
            assert!(is_private_host(form), "{form}");
            let parsed = Url::parse(&format!("http://{form}/")).map(|u| u.hostname().to_string());
            if let Some(h) = parsed {
                assert!(is_private_host(&h), "{form} parsed as {h}");
            }
        }
        for public in ["[::ffff:8.8.8.8]", "[::ffff:808:808]", "[::808:808]", "[::ffff:0:808:808]", "[2001:db8::7f00:1]", "[64:ff9b::808:808]"] {
            assert!(!is_private_host(public), "{public}");
        }
        assert!(is_private_host("[::]") && is_private_host("[::1]"));
    }

    /// Models issue 190: with the Browser Hand on, the refusal says browser_open can open the address; it still refuses.
    #[test]
    fn a_home_address_points_to_the_browser_when_it_is_on() {
        let w = quiet_web(json!({}));
        let on = json!({ "webSearch": true, "hands": { "enabled": true, "browser": { "on": true } } });
        assert_eq!(run(&w, &on, "fetch_page", &json!({ "url": "http://stock.lan/" })).unwrap(), Err(HOME_BROWSER.to_string()));
        let held = json!({ "webSearch": true, "hands": { "enabled": true, "held": true, "browser": { "on": true } } });
        assert_eq!(run(&w, &held, "fetch_page", &json!({ "url": "http://192.168.1.20/" })).unwrap(), Err("I don't open addresses on the home network.".to_string()));
    }

    /// The check runs on the first address and on every redirect hop, whatever the IPv6 spelling.
    #[test]
    fn fetch_page_refuses_ipv4_inside_ipv6_on_every_hop() {
        let refused = "I don't open addresses on the home network.";
        let cfg = json!({ "webSearch": true });
        for target in ["http://[::ffff:127.0.0.1]:8080/admin", "http://[::ffff:7f00:1]/", "http://[::7f00:1]/", "http://[0:0:0:0:0:ffff:c0a8:0101]/router", "http://[::ffff:0:a00:1]/"] {
            let w = quiet_web(json!({}));
            assert_eq!(run(&w, &cfg, "fetch_page", &json!({ "url": target })).unwrap(), Err(refused.to_string()), "{target}");
            let w = quiet_web(json!({ "https://hop.example/": { "status": 302, "headers": { "location": target }, "body": "" } }));
            assert_eq!(run(&w, &cfg, "fetch_page", &json!({ "url": "https://hop.example/" })).unwrap(), Err(refused.to_string()), "hop to {target}");
            let w = quiet_web(json!({
                "https://hop.example/": { "status": 301, "headers": { "location": "https://two.example/x" }, "body": "" },
                "https://two.example/x": { "status": 307, "headers": { "location": target }, "body": "" }
            }));
            assert_eq!(run(&w, &cfg, "fetch_page", &json!({ "url": "https://hop.example/" })).unwrap(), Err(refused.to_string()), "second hop to {target}");
        }
        let w = quiet_web(json!({ "http://[::ffff:808:808]/": { "status": 200, "headers": { "content-type": "text/plain" }, "body": "public" } }));
        assert_eq!(run(&w, &cfg, "fetch_page", &json!({ "url": "http://[::ffff:8.8.8.8]/" })).unwrap(), Ok("public".to_string()));
    }

    #[test]
    fn stop_ends_a_pacing_wait() {
        let cut = Cut::new();
        cut.cut();
        assert_eq!(sleep(60_000.0, &cut), Err("Stopped.".to_string()));
        assert_eq!(sleep(0.0, &Cut::new()), Ok(()));
    }

    #[test]
    fn addresses_read_as_node_reads_them() {
        let u = Url::parse("HTTPS://Ex.Example:443/a/../b/./c?x=1 2#f").unwrap();
        assert_eq!(u.href(), "https://ex.example/b/c?x=1%202#f");
        assert_eq!(Url::join("../d", &u).unwrap().href(), "https://ex.example/d");
        assert_eq!(Url::join("http:e", &Url::parse("http://h.example/a/b").unwrap()).unwrap().href(), "http://h.example/a/e");
        assert_eq!(Url::parse("http://[::ffff:127.0.0.1]/").unwrap().hostname(), "[::ffff:7f00:1]");
        assert_eq!(Url::parse("http://[1:0:0:2:0:0:0:3]/").unwrap().hostname(), "[1:0:0:2::3]");
        assert_eq!(Url::parse("http://0300.0250.1/").unwrap().hostname(), "192.168.0.1");
        assert!(Url::parse("http://256.1.1.1/").is_none());
        assert!(is_private_host("[fe80::1]") && is_private_host("10.0.0.5") && !is_private_host("8.8.8.8"));
        assert_eq!(clean_link("https://a.example/p?utm_source=x&q=a+b%21"), "https://a.example/p?q=a+b%21");
        assert_eq!(clean_link("https://a.example/p?q=a%20b"), "https://a.example/p?q=a%20b");
        assert_eq!(clean_link("https://a.example/p?fbclid=1"), "https://a.example/p");
        assert_eq!(en(1234567), "1,234,567");
    }
}
