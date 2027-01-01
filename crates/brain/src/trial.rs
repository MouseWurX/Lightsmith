// Questions run through the app's own chat loop on a real llama-server, with the web, the clock and Lightwell taken from
// a file, and the answers marked. Nothing reaches the internet: pages come from the file, or from a program on this
// computer (`Saved`), and only the tools in `TOOLS` run. Used by examples/lookup_trial.rs (docs/lookup-trial.md) and by the self-improvement run (improve_run.rs).

use crate::agent::live::{Desk, Link, Setup};
use crate::agent::stream::{split_url, Wait};
use crate::agent::{web, Can, Env, Os};
use crate::outside::{read_head, Cut, Fetch, Opened, Outside, WebReply};
use crate::lightwell_browse::LINKS;
use crate::{config, knowledge, library, lightwell, lightwell_tree, looked_up, Home, Machine};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The tools that run: they reach the file's web and the case's own profile, no more. Any other is offered as the app offers it, and answers that it isn't available.
pub const TOOLS: &[&str] = &["lookup", "web_search", "fetch_page", "use_tools", "calculate", "notice_board", "remember", "bob_help", "use_skill"];
/// The Browser Hand's tools, for lesson runs: they run only when TRIAL_BROWSER names the browser (with TRIAL_BROWSER_ARGS
/// pointing it at this computer's own pages), so a case never reaches the internet through the computer's own browser.
pub const BROWSER_TOOLS: &[&str] = &["browser_open", "browser_read", "browser_act"];
const DAY: i64 = 86_400_000;

type Res<T> = Result<T, String>;

pub fn read(p: &str) -> Res<String> {
    std::fs::read_to_string(p).map(|t| t.trim_start_matches('\u{feff}').to_string()).map_err(|e| format!("{p}: {e}"))
}

// ---- the case file ---------------------------------------------------------------------------------------------------

struct Turn {
    text: String,
    at: i64,
    offline: bool,
}

pub struct Case {
    pub id: String,
    /// The skill it practises ("" when it doesn't say), for the self-improvement sets.
    pub skill: String,
    /// The story it shares with others ("" when it stands alone): together they are one piece of evidence.
    pub group: String,
    /// How its answer is marked (`right`), when it says.
    pub check: Option<Value>,
    /// The case as it was written.
    pub line: String,
    turns: Vec<Turn>,
    pages: Vec<Value>,
    entries: Vec<Value>,
    facts: Vec<Value>,
    /// The links.jsonl and tree.jsonl of the case's packs.
    links: Vec<Value>,
    tree: Vec<Value>,
    beside: Beside,
    /// Its turns are asked in one chat, not each in a chat of its own.
    same_chat: bool,
}

/// What of the note beside a message the model gets to see: the case's "beside".
#[derive(Clone, Copy, Default, PartialEq)]
enum Beside {
    #[default]
    All,
    NoLinks,
    Nothing,
}

/// "2026-12-23" (noon) or "2026-12-23T09:26:00Z", in milliseconds since 1970, UTC.
fn moment(s: &str) -> Res<i64> {
    let bad = || format!("a date is 2026-12-23 or 2026-12-23T09:26:00Z, not {s:?}");
    let n = |t: Option<&str>| t.and_then(|x| x.parse::<i64>().ok()).ok_or_else(bad);
    let (y, m, d) = (n(s.get(..4))?, n(s.get(5..7))?, n(s.get(8..10))?);
    let clock = if s.len() == 10 { 12 * 3600 } else { n(s.get(11..13))? * 3600 + n(s.get(14..16))? * 60 + n(s.get(17..19).or(Some("0")))? };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || (s.len() != 10 && !s.ends_with('Z')) {
        return Err(bad());
    }
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let (era, yoe) = (y2.div_euclid(400), y2.rem_euclid(400));
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * m2 + 2) / 5 + d - 1 - 719_468;
    Ok(days * DAY + clock * 1000)
}

/// Every key must be known: a misspelt one would otherwise change what is tested without a word.
fn known(v: &Value, what: &str, keys: &[&str]) -> Res<()> {
    let o = v.as_object().ok_or(format!("{what} must be an object"))?;
    o.keys().find(|k| !keys.contains(&k.as_str())).map_or(Ok(()), |k| Err(format!("{what} has an unknown key {k:?}")))
}

fn need<'a>(v: &'a Value, what: &str, k: &str) -> Res<&'a str> {
    v[k].as_str().filter(|s| !s.trim().is_empty()).ok_or(format!("{what} needs {k:?}"))
}

fn list(v: &Value, k: &str) -> Res<Vec<Value>> {
    match &v[k] {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => Ok(a.clone()),
        _ => Err(format!("{k:?} must be a list")),
    }
}

/// The cases in a file's text, one JSON object a line; `name` is the file's, for the errors.
pub fn cases(text: &str, name: &str) -> Res<Vec<Case>> {
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(n, line)| {
        serde_json::from_str(line).map_err(|e| e.to_string()).and_then(|v| Case::from_json(&v)).map_err(|e| format!("{name} line {}: {e}", n + 1))
    }).collect()
}

impl Case {
    /// It brings its own web pages.
    pub fn has_pages(&self) -> bool {
        !self.pages.is_empty()
    }
    pub fn question(&self) -> &str {
        &self.turns[0].text
    }
    pub fn from_json(v: &Value) -> Res<Case> {
        known(v, "a case", &["id", "date", "question", "turns", "same_chat", "offline", "pages", "entries", "facts", "links", "tree", "expect", "note", "beside", "skill", "check", "group"])?;
        let id = need(v, "a case", "id")?.to_string();
        let (date, offline) = (moment(need(v, "a case", "date")?)?, v["offline"] == true);
        let mut turns = Vec::new();
        for t in if v["turns"].is_null() { vec![v["question"].clone()] } else { list(v, "turns")? } {
            turns.push(match &t {
                Value::String(s) => Turn { text: s.clone(), at: date, offline },
                _ => {
                    known(&t, "a turn", &["question", "date", "offline"])?;
                    Turn { text: need(&t, "a turn", "question")?.into(), at: t["date"].as_str().map_or(Ok(date), moment)?, offline: t["offline"].as_bool().unwrap_or(offline) }
                }
            });
        }
        if turns.is_empty() || turns.iter().any(|t| t.text.trim().is_empty()) {
            return Err("a case needs \"question\" or \"turns\"".into());
        }
        let (pages, entries, facts) = (list(v, "pages")?, list(v, "entries")?, list(v, "facts")?);
        for p in &pages {
            known(p, "a page", &["url", "title", "text", "html", "snippet", "search", "status", "read"])?;
            need(p, "a page", "url")?;
            if p["html"].is_null() == p["text"].is_null() {
                return Err("a page needs \"text\" or \"html\"".into());
            }
        }
        for f in &facts {
            if !f["thing"].is_null() {
                known(f, "a fact row", &["thing", "property", "value", "unit", "scope", "source", "pack", "path"])?;
                need(f, "a fact row", "property")?;
                need(f, "a fact row", "value")?;
                continue;
            }
            known(f, "a fact", &["id", "title", "text", "source", "date", "pack", "path"])?;
            need(f, "a fact", "title")?;
            need(f, "a fact", "text")?;
        }
        let check = Some(v["check"].clone()).filter(|c| !c.is_null());
        if let Some(c) = &check {
            check_ok(c)?;
        }
        let beside = match &v["beside"] {
            Value::Null => Beside::All,
            b if b == "no links" => Beside::NoLinks,
            b if b == "nothing" => Beside::Nothing,
            b => return Err(format!("\"beside\" is \"no links\" or \"nothing\", not {b}")),
        };
        Ok(Case { same_chat: v["same_chat"] == true, beside, links: list(v, "links")?, tree: list(v, "tree")?, id, line: v.to_string(), group: v["group"].as_str().unwrap_or("").to_string(), skill: v["skill"].as_str().unwrap_or("").to_string(), check, turns, pages, entries: record(&entries)?, facts })
    }
}

/// The entries as Lightwell keeps them. What two say of each other makes the status: `agrees` and `disagrees` hold the
/// addresses of other entries of the case.
fn record(entries: &[Value]) -> Res<Vec<Value>> {
    let id = |url: &str| format!("case-{}", entries.iter().position(|e| e["url"] == url).unwrap_or(usize::MAX));
    let mut out = Vec::new();
    for e in entries {
        known(e, "an entry", &["url", "title", "heading", "passage", "digest", "read", "checkAgain", "status", "agrees", "disagrees"])?;
        let (url, passage) = (need(e, "an entry", "url")?, need(e, "an entry", "passage")?);
        moment(need(e, "an entry", "read")?)?;
        if let Some(c) = e["checkAgain"].as_str().filter(|c| !c.is_empty()) {
            moment(c)?;
        }
        let mut others = Vec::new();
        for (k, agrees) in [("agrees", true), ("disagrees", false)] {
            for u in list(e, k)? {
                let u = u.as_str().unwrap_or("");
                if u == url || !entries.iter().any(|x| x["url"] == u) {
                    return Err(format!("{k:?} names {u:?}, which is no other entry of the case"));
                }
                others.push(json!({ "id": id(u), "url": u, "agrees": agrees }));
            }
        }
        let status = if others.iter().any(|o| o["agrees"] == false) { "disputed" } else if others.is_empty() { "unverified" } else { "confirmed" };
        if e["status"].as_str().is_some_and(|s| s != status) {
            return Err(format!("the entry {url} says {}, but its \"agrees\" and \"disagrees\" make it {status}", e["status"]));
        }
        if others.is_empty() && entries.iter().any(|x| ["agrees", "disagrees"].iter().any(|k| x[*k].as_array().is_some_and(|l| l.iter().any(|u| u == url)))) {
            return Err(format!("another entry names {url}, so it must name that one too"));
        }
        let site = split_url(&url.replacen("https://", "http://", 1)).map(|s| s.0).unwrap_or_default();
        out.push(json!({ "url": url, "title": need(e, "an entry", "title")?, "origin": site, "cites": [], "parts": [{
            "id": id(url), "heading": e["heading"].as_str().unwrap_or(""), "digest": e["digest"].as_str().unwrap_or(passage), "passage": passage,
            "read": e["read"], "checkAgain": e["checkAgain"].as_str().unwrap_or(""), "others": others }] }));
    }
    Ok(out)
}

// ---- the web, from the file ------------------------------------------------------------------------------------------

struct CaseWeb {
    pages: Vec<Value>,
    /// Every request goes here instead of to `pages`.
    saved: Option<Saved>,
    /// Why `saved` gave no answer, once it hasn't: to the app that looks like a site that is down, so the run must stop.
    broken: Mutex<Option<String>>,
    offline: AtomicBool,
    asked: Mutex<Vec<String>>,
}

fn safe(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl CaseWeb {
    /// Every page not marked `"search": false`, in the file's order, as DuckDuckGo lays its results out.
    fn results(&self) -> String {
        let one = |p: &Value| {
            let text = p["snippet"].as_str().or(p["text"].as_str()).map(str::to_string).unwrap_or_else(|| web::main_text(p["html"].as_str().unwrap_or("")));
            let short: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
            format!("<div><a rel=\"nofollow\" class=\"result__a\" href=\"{}\">{}</a><a class=\"result__snippet\" href=\"#\">{}</a></div>", safe(p["url"].as_str().unwrap_or("")), safe(p["title"].as_str().unwrap_or("")), safe(&short))
        };
        format!("<html><body>{}</body></html>", self.pages.iter().filter(|p| p["search"] != false).map(one).collect::<String>())
    }
}

/// A program on this computer that answers for every site, from pages it saved (docs/lookup-trial.md, "Saved pages").
#[derive(Clone, Debug)]
pub struct Saved {
    at: Vec<SocketAddr>,
    host: String,
    path: String,
}

impl Saved {
    /// `http://127.0.0.1:PORT` or `http://localhost:PORT`, with a path if it has one. Nothing is looked up by name, so no
    /// other computer hears of it.
    pub fn at(address: &str) -> Res<Saved> {
        let bad = || format!("the saved pages come from an address on this computer, such as http://127.0.0.1:8090, not {address}");
        let (name, port, path) = split_url(address).filter(|_| !address.contains(['?', '#', '\r', '\n', ' '])).ok_or_else(bad)?;
        let ips = match name.as_str() {
            "localhost" => vec![IpAddr::from(Ipv4Addr::LOCALHOST), IpAddr::from(Ipv6Addr::LOCALHOST)],
            n => vec![n.parse::<IpAddr>().ok().filter(IpAddr::is_loopback).ok_or_else(bad)?],
        };
        Ok(Saved { at: ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect(), host: format!("{name}:{port}"), path })
    }
    fn connect(&self) -> Res<TcpStream> {
        self.at.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(5)).ok()).ok_or(format!("nothing answers at {}", self.host))
    }
    /// Whether something listens there.
    pub fn there(&self) -> Res<()> {
        self.connect().map(|_| ())
    }
    fn ask(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Res<Opened> {
        let s = self.connect()?;
        let stop = s.try_clone().map_err(|e| e.to_string())?;
        cut.on_cut(move || {
            let _ = stop.shutdown(Shutdown::Both);
        });
        let wanted: String = url.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
        let kind: String = headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        // HTTP/1.0: the answer comes in one piece and the connection ends with it.
        let head = format!("{method} {}/?url={wanted} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n{kind}Content-Length: {}\r\n\r\n", self.path, self.host, body.len());
        (&s).write_all(&[head.as_bytes(), body].concat()).map_err(|e| e.to_string())?;
        let mut r = BufReader::new(s);
        let (status, mut headers) = read_head(&mut r).map_err(|_| format!("{} gave no answer for {url}", self.host))?;
        let header = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if header("transfer-encoding").is_some_and(|v| !v.eq_ignore_ascii_case("identity")) {
            return Err(format!("{} sent its answer in pieces (Transfer-Encoding) to an HTTP/1.0 request", self.host));
        }
        let mut body = Vec::new();
        // Neither a HEAD nor these have a body, whatever length they name.
        if method != "HEAD" && status != 204 && status != 304 {
            match header("content-length").and_then(|n| n.parse::<u64>().ok()) {
                Some(n) => {
                    r.take(n).read_to_end(&mut body).map_err(|e| e.to_string())?;
                    if (body.len() as u64) < n {
                        return Err(format!("{} sent {} of {n} bytes for {url}", self.host, body.len()));
                    }
                }
                None => drop(r.read_to_end(&mut body).map_err(|e| e.to_string())?),
            }
        }
        headers.retain(|(k, _)| !["content-length", "connection", "transfer-encoding"].contains(&k.as_str()));
        if !headers.iter().any(|(k, _)| k == "content-type") {
            headers.push(("content-type".into(), "text/html; charset=utf-8".into()));
        }
        Ok(Opened { status, headers, body: Box::new(std::io::Cursor::new(body)) })
    }
}

impl Fetch for CaseWeb {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Res<Opened> {
        self.send_web(method, url, headers, &[], cut)
    }
    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cut: &Arc<Cut>) -> Res<Opened> {
        self.asked.lock().unwrap().push(url.to_string());
        if self.offline.load(Ordering::SeqCst) {
            return Err("fetch failed".into());
        }
        if let Some(s) = &self.saved {
            return s.ask(method, url, headers, body, cut).map_err(|why| {
                // The app gave up waiting: that is as it would be with the site itself.
                if !cut.is_cut() {
                    self.broken.lock().unwrap().get_or_insert(why);
                }
                "fetch failed".into()
            });
        }
        let same = |a: &str| a.trim_end_matches('/') == url.trim_end_matches('/');
        let (status, body) = match self.pages.iter().find(|p| p["url"].as_str().is_some_and(same)) {
            Some(p) => (p["status"].as_u64().unwrap_or(200) as u16, p["html"].as_str().map(str::to_string).unwrap_or_else(|| {
                let title = safe(p["title"].as_str().unwrap_or(""));
                let text: String = p["text"].as_str().unwrap_or("").split("\n\n").map(|t| format!("<p>{}</p>", safe(t))).collect();
                format!("<html><head><title>{title}</title></head><body><h1>{title}</h1>{text}</body></html>")
            })),
            None if url.starts_with("https://html.duckduckgo.com/") => (200, self.results()),
            None => (404, "No such page.".into()),
        };
        Ok(Opened { status, headers: vec![("content-type".into(), "text/html; charset=utf-8".into())], body: Box::new(std::io::Cursor::new(body.into_bytes())) })
    }
}

/// No programs and no other way out.
pub(crate) struct Nothing;

impl Outside for Nothing {
    fn run(&self, _file: &str, _args: &[String], _timeout: Duration) -> Option<String> {
        None
    }
    fn get(&self, _url: &str, _headers: &[(String, String)]) -> Res<WebReply> {
        Err("fetch failed".into())
    }
}

// ---- the model server ------------------------------------------------------------------------------------------------

/// A port on this computer that hands every request on to the model server, less what the case's "beside" leaves out, and keeps a copy of the chat ones:
/// the loop speaks to this computer only, and the copies hold each tool call whole.
pub struct Door {
    pub port: u16,
    to: std::net::SocketAddr,
    host: String,
    base: String,
    sent: Arc<Mutex<Vec<Value>>>,
    /// The tokens the server wrote, as its replies count them.
    wrote: Arc<AtomicU64>,
    /// The replies as they came.
    replies: Arc<Mutex<Vec<u8>>>,
    /// The sampling seed for what goes through, plus one; 0: as the app sends it.
    seed: Arc<AtomicU64>,
    beside: Arc<Mutex<Beside>>,
    /// Where the chat is written down as it goes, instead of `sent` and `replies`: a long job's would fill the memory.
    pub(crate) log: Arc<Mutex<Option<ChatLog>>>,
}

/// A whole chat as the model saw and wrote it, one JSON line for each message as it comes: what each request adds
/// (a tool result once, as it first came), and each reply with its reasoning and tool calls.
pub(crate) struct ChatLog {
    file: std::fs::File,
    from: Instant,
    seen: HashSet<String>,
    pub requests: u64,
    /// Why it couldn't be written, once it couldn't.
    pub broken: Option<String>,
}

impl ChatLog {
    pub fn new(file: std::fs::File) -> ChatLog {
        ChatLog { file, from: Instant::now(), seen: HashSet::new(), requests: 0, broken: None }
    }
    fn line(&mut self, mut v: Value) {
        v["request"] = json!(self.requests);
        v["seconds"] = json!((self.from.elapsed().as_secs_f64() * 10.0).round() / 10.0);
        if let Err(e) = writeln!(self.file, "{v}").and_then(|_| self.file.flush()) {
            self.broken.get_or_insert(format!("the chat couldn't be written down: {e}"));
        }
    }
    fn asked(&mut self, r: &Value) {
        self.requests += 1;
        let names: Vec<&Value> = r["tools"].as_array().into_iter().flatten().map(|t| &t["function"]["name"]).collect();
        if self.seen.insert(format!("tools {names:?}")) {
            self.line(json!({ "tools": names }));
        }
        for m in r["messages"].as_array().into_iter().flatten() {
            let key = match (m["role"].as_str(), m["tool_call_id"].as_str()) {
                // Written down when it came.
                (Some("assistant"), _) => continue,
                (Some("tool"), Some(id)) => format!("tool {id}"),
                _ => m.to_string(),
            };
            if self.seen.insert(key) {
                self.line(m.clone());
            }
        }
    }
    fn replied(&mut self, raw: &str) {
        let v = reply_of(raw);
        // A helper's calls may bear the ids of the main chat's: what this one is answered is new.
        for id in v["tool_calls"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()) {
            self.seen.remove(&format!("tool {id}"));
        }
        self.line(v);
    }
}

/// A reply (server-sent events, or one piece of JSON) as one message. `finish` null: it was stopped before its end.
fn reply_of(raw: &str) -> Value {
    let body = raw.split_once("\r\n\r\n").map_or(raw, |x| x.1);
    let events: Vec<Value> = if body.contains("data: ") {
        body.lines().filter_map(|l| serde_json::from_str(l.strip_prefix("data: ")?).ok()).collect()
    } else {
        body.find('{').zip(body.rfind('}')).and_then(|(a, z)| serde_json::from_str(body.get(a..=z)?).ok()).into_iter().collect()
    };
    let (mut thought, mut text, mut finish, mut calls) = (String::new(), String::new(), Value::Null, Vec::<(String, String, String)>::new());
    for c in events.iter().map(|v| &v["choices"][0]) {
        let d = if c["delta"].is_object() { &c["delta"] } else { &c["message"] };
        thought += d["reasoning_content"].as_str().unwrap_or("");
        text += d["content"].as_str().unwrap_or("");
        for (i, t) in d["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let i = t["index"].as_u64().map_or(i, |n| n as usize).min(1000);
            calls.resize(calls.len().max(i + 1), Default::default());
            calls[i].0 += t["id"].as_str().unwrap_or("");
            calls[i].1 += t["function"]["name"].as_str().unwrap_or("");
            calls[i].2 += t["function"]["arguments"].as_str().unwrap_or("");
        }
        if !c["finish_reason"].is_null() {
            finish = c["finish_reason"].clone();
        }
    }
    let mut out = json!({ "role": "assistant", "reasoning": thought, "content": text, "finish": finish });
    if !calls.is_empty() {
        out["tool_calls"] = calls.into_iter().map(|(id, name, arguments)| json!({ "id": id, "name": name, "arguments": arguments })).collect();
    }
    if events.is_empty() {
        out["error"] = json!(body.chars().take(2000).collect::<String>());
    }
    out
}

impl Door {
    /// `slot`: which of the server's slots (`-np`) this door's requests go to. The loop always asks for slot 0, so
    /// with one door for each slot several questions are answered at once, each keeping its own prompt cache.
    pub fn open(server: &str, slot: usize) -> Res<Door> {
        let (name, port, path) = split_url(server.trim_end_matches('/')).ok_or("the server is a plain http address, such as http://127.0.0.1:8080")?;
        let to = (name.trim_matches(['[', ']']), port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or(format!("can't find {name}"))?;
        let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let door = Door { port: l.local_addr().map_err(|e| e.to_string())?.port(), to, host: format!("{name}:{port}"), base: path.trim_end_matches("/v1").to_string(), sent: Arc::default(), wrote: Arc::default(), replies: Arc::default(), seed: Arc::default(), beside: Arc::default(), log: Arc::default() };
        let (host, base, sent, wrote, replies, seed, beside, log) = (door.host.clone(), door.base.clone(), door.sent.clone(), door.wrote.clone(), door.replies.clone(), door.seed.clone(), door.beside.clone(), door.log.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (host, base, sent, wrote, replies, seed, beside, log) = (host.clone(), base.clone(), sent.clone(), wrote.clone(), replies.clone(), seed.load(Ordering::SeqCst), *beside.lock().unwrap(), log.clone());
                std::thread::spawn(move || pass(s, to, &host, &base, (slot, seed, beside), &sent, &wrote, &replies, &log));
            }
        });
        Ok(door)
    }
    /// `path`'s answer as JSON.
    pub fn json(&self, path: &str) -> Res<Value> {
        serde_json::from_str(&self.get(path)?).map_err(|e| e.to_string())
    }
    pub fn healthy(&self) -> bool {
        self.json("/health").is_ok_and(|h| h["status"] == "ok")
    }
    fn get(&self, path: &str) -> Res<String> {
        let mut s = TcpStream::connect_timeout(&self.to, Duration::from_secs(5)).map_err(|e| format!("can't reach {}: {e}", self.host))?;
        // HTTP/1.0: the answer comes in one piece and the connection ends with it.
        write!(s, "GET {}{path} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n", self.base, self.host).map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw).to_string();
        text.split_once("\r\n\r\n").map(|x| x.1.to_string()).ok_or(format!("{} gave no answer to {path}", self.host))
    }
}

/// The tokens the server wrote since this was last asked.
impl Door {
    pub(crate) fn tokens(&self) -> u64 {
        self.wrote.swap(0, Ordering::SeqCst)
    }
}

/// One request through the door. The loop sends one on each connection, and closes it to stop the reply.
#[allow(clippy::too_many_arguments)]
fn pass(mut from: TcpStream, to: std::net::SocketAddr, host: &str, base: &str, (slot, seed, beside): (usize, u64, Beside), sent: &Mutex<Vec<Value>>, wrote: &AtomicU64, replies: &Mutex<Vec<u8>>, log: &Mutex<Option<ChatLog>>) -> Option<()> {
    let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
    let (head, mut body) = loop {
        let n = from.read(&mut buf).ok().filter(|n| *n > 0)?;
        raw.extend_from_slice(&buf[..n]);
        let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&raw[..at]).to_string();
        let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
        while raw.len() < at + 4 + len {
            let n = from.read(&mut buf).ok().filter(|n| *n > 0)?;
            raw.extend_from_slice(&buf[..n]);
        }
        break (head, raw[at + 4..at + 4 + len].to_vec());
    };
    let mut lines = head.lines();
    let (method, path) = lines.next()?.split_once(' ')?;
    if path.starts_with("/v1/chat/completions") {
        if beside != Beside::All {
            body = leave_out(&body, beside)?;
        }
        let mut asked: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if (slot > 0 || seed > 0) && asked.is_object() {
            asked["id_slot"] = json!(slot);
            if seed > 0 {
                asked["seed"] = json!(seed - 1);
            }
            body = asked.to_string().into_bytes();
        }
        match log.lock().unwrap().as_mut() {
            Some(l) => l.asked(&asked),
            None => sent.lock().unwrap().push(asked),
        }
    }
    let own = ["host:", "content-length:"];
    let rest: String = lines.filter(|l| !own.iter().any(|h| l.to_ascii_lowercase().starts_with(h))).map(|l| format!("{l}\r\n")).collect();
    let mut far = TcpStream::connect_timeout(&to, Duration::from_secs(5)).ok()?;
    far.write_all(format!("{method} {base}{path}\r\nHost: {host}\r\nContent-Length: {}\r\n{rest}\r\n", body.len()).as_bytes()).ok()?;
    far.write_all(&body).ok()?;
    // The loop hanging up ends the reply at the server too, also while it is still reading the prompt.
    let (mut near, far2) = (from.try_clone().ok()?, far.try_clone().ok()?);
    std::thread::spawn(move || {
        let mut b = [0u8; 64];
        while near.read(&mut b).is_ok_and(|n| n > 0) {}
        let _ = far2.shutdown(Shutdown::Both);
    });
    let (mut tail, chat): (Vec<u8>, _) = (Vec::new(), path.starts_with("/v1/chat/completions"));
    let logged = chat && log.lock().unwrap().is_some();
    let mut whole = Vec::new();
    while let Some(n) = far.read(&mut buf).ok().filter(|n| *n > 0) {
        // The end of the reply says how many tokens it took.
        tail.extend_from_slice(&buf[..n]);
        let cut = tail.len().saturating_sub(8192);
        tail.drain(..cut);
        if logged {
            whole.extend_from_slice(&buf[..n]);
        } else if chat {
            replies.lock().unwrap().extend_from_slice(&buf[..n]);
        }
        if from.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    if logged {
        if let Some(l) = log.lock().unwrap().as_mut() {
            l.replied(&String::from_utf8_lossy(&whole));
        }
    }
    let tail = String::from_utf8_lossy(&tail);
    if let Some((_, n)) = tail.rsplit_once("\"predicted_n\":") {
        let n: String = n.trim_start().chars().take_while(char::is_ascii_digit).collect();
        wrote.fetch_add(n.parse().unwrap_or(0), Ordering::SeqCst);
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = far.shutdown(Shutdown::Both);
    Some(())
}

/// A chat request without the note the app put beside the message, or without the note's links. Only those characters go:
/// the rest reaches the server byte for byte.
fn leave_out(body: &[u8], beside: Beside) -> Option<Vec<u8>> {
    let mut out = String::from_utf8(body.to_vec()).ok()?;
    for note in notes(&serde_json::from_slice(body).ok()?) {
        let links: String = note.lines().skip_while(|l| *l != LINKS).enumerate().take_while(|(i, l)| *i == 0 || l.starts_with("- ")).map(|(_, l)| format!("\n{l}")).collect();
        let gone = if beside == Beside::Nothing { note } else { links };
        if !gone.is_empty() {
            let written = json!(gone).to_string();
            out = out.replacen(&written[1..written.len() - 1], "", 1);
        }
    }
    Some(out.into_bytes())
}

/// The model server as the loop sees it: one model, always loaded.
pub(crate) struct Fixed {
    pub port: u16,
    pub ctx: u64,
}

impl Link for Fixed {
    fn ensure(&self, _model: &str, _ctx: Option<u64>, _loading: &mut dyn FnMut(u64, Option<String>)) -> Res<()> {
        Ok(())
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn ctx(&self) -> u64 {
        self.ctx
    }
    fn wait(&self) -> Wait {
        Wait::default()
    }
}

// ---- one run ---------------------------------------------------------------------------------------------------------

/// A profile of its own in the temp folder, gone afterwards.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How the questions are asked.
#[derive(Clone)]
pub struct How {
    /// Settings on top of a fresh profile's.
    pub settings: Value,
    /// The name the app words its requests for, such as qwen3.6:27b.
    pub model: String,
    pub effort: String,
    /// The context each question has.
    pub ctx: u64,
    /// The longest one question may take.
    pub most: Duration,
    /// Skill files (their whole text) in the profile's skills folder, with Skills switched on; None: Skills off, or as
    /// `settings` says.
    pub skills: Option<Vec<String>>,
    /// The sampling seed, so a question can be asked again with another. The app's own temperature stays.
    pub seed: Option<u64>,
    /// Also gives each turn's `messages`, as the model saw and wrote them, and the tools' `schemas`.
    pub whole: bool,
    /// Where every web request goes instead of to the cases' own pages.
    pub web: Option<Saved>,
}

/// One case, from a fresh profile: what was asked, called and answered, `right` when the case says how to check, and
/// `tokens`, what the model wrote.
pub fn run(case: &Case, saving: bool, how: &How, door: &Door) -> Res<Value> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let How { settings, model, effort, ctx, most, skills, seed, whole, web: saved } = how;
    let (ctx, most) = (*ctx, *most);
    door.wrote.store(0, Ordering::SeqCst);
    door.seed.store(seed.map_or(0, |s| s + 1), Ordering::SeqCst);
    let err = |e: std::io::Error| e.to_string();
    let root = Temp(std::env::temp_dir().join(format!("lookup-trial-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst))));
    let _ = std::fs::remove_dir_all(&root.0);
    let home_dir = root.0.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob/sessions")).map_err(err)?;
    let mut cfg = json!({ "host": "127.0.0.1", "engine": "llamacpp", "llamacpp": { "ctx": ctx }, "readRoots": [], "projects": {}, "webSearch": true });
    for (k, v) in settings.as_object().into_iter().flatten() {
        cfg[k] = v.clone();
    }
    cfg["models"] = json!({ "bob": model });
    cfg["rememberLookups"] = json!(saving);
    if let Some(files) = skills {
        cfg[crate::skills::SWITCH] = json!(true);
        let dir = home_dir.join("skills");
        std::fs::create_dir_all(&dir).map_err(err)?;
        for (i, text) in files.iter().enumerate() {
            std::fs::write(dir.join(format!("{i}.md")), text).map_err(err)?;
        }
    }
    let config_file = root.0.join("config.json");
    std::fs::write(&config_file, cfg.to_string()).map_err(err)?;
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let mut machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    // A lesson run's browser (browser_hand.rs Real): the only keys taken from this program's own surroundings.
    for k in ["TRIAL_BROWSER", "TRIAL_BROWSER_ARGS"] {
        if let Ok(v) = std::env::var(k) {
            machine.env.insert(k.into(), v);
        }
    }

    let lib = library::dir(&home);
    std::fs::create_dir_all(&lib).map_err(err)?;
    let today = |ms: i64| crate::agent::run_tools::ymd(ms);
    if !case.entries.is_empty() {
        looked_up::put(&lib, &case.entries, &today(case.turns[0].at))?;
    }
    let (rows, passages): (Vec<&Value>, Vec<&Value>) = case.facts.iter().partition(|f| !f["thing"].is_null());
    let pack = |id: &str, name: &str, lines: Vec<Value>| -> Res<()> {
        let meta = library::Pack::from_json(&json!({ "id": id, "name": name, "kind": "reference" })).expect("a valid id");
        let n = lines.len() as u64;
        let built = library::build(&lib, &meta, lines.iter().map(Value::to_string), &today(case.turns[0].at))?;
        if built.facts != n {
            return Err(format!("{}: {} of {n} facts went in: {:?}", case.id, built.facts, built.problems));
        }
        Ok(())
    };
    let lines = |v: &mut dyn Iterator<Item = Value>| v.map(|l| format!("{l}\n")).collect::<String>();
    let numbered = |(i, mut f): (usize, Value)| {
        if f["id"].is_null() {
            f["id"] = json!(format!("fact-{i}"));
        }
        f
    };
    // Each pack the facts name, or the one for those that name none.
    fn by_pack<'a>(of: Vec<&'a Value>, or: &str) -> Vec<(String, Vec<&'a Value>)> {
        let mut packs: Vec<(String, Vec<&Value>)> = Vec::new();
        for f in of {
            let name = f["pack"].as_str().unwrap_or(or);
            match packs.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1.push(f),
                None => packs.push((name.to_string(), vec![f])),
            }
        }
        packs
    }
    let mut dirs: Vec<String> = Vec::new();
    for (name, passages) in by_pack(passages, "Reference facts") {
        // Not the id of a pack of fact rows with the same name.
        let id = if name == "Reference facts" { "case-reference".to_string() } else { format!("text-{}", lightwell::key_of(&name).replace(' ', "-")) };
        let filed = |f: &Value| {
            let mut f = f.clone();
            if let Some(path) = f.as_object_mut().and_then(|o| o.remove("path")) {
                f["topic"] = path;
            }
            f
        };
        pack(&id, &name, passages.into_iter().map(filed).enumerate().map(numbered).collect())?;
        dirs.push(id);
    }
    for (name, rows) in &by_pack(rows, "Case facts") {
        let id = lightwell::key_of(name).replace(' ', "-");
        let entries: Vec<_> = rows.iter().filter_map(|r| Some((lightwell::entry_of(r)?, &r["path"]))).collect();
        pack(&id, name, entries.iter().map(|(e, _)| json!({ "title": e.thing, "text": e.line(), "source": e.source })).enumerate().map(numbered).collect())?;
        let line = |(e, path): &(crate::library_facts::Entry, &Value)| {
            let mut v = e.to_json();
            if path.is_string() {
                v["path"] = (*path).clone();
            }
            v
        };
        std::fs::write(lib.join(&id).join("facts.jsonl"), lines(&mut entries.iter().map(line))).map_err(err)?;
        dirs.push(id);
    }
    // The case's tree and links go beside every pack: each takes the lines about what it has.
    for dir in dirs.iter().map(|p| lib.join(p)).collect::<Vec<_>>() {
        for (file, of) in [(lightwell::LINKS_FILE, &case.links), (lightwell_tree::TREE_FILE, &case.tree)] {
            if !of.is_empty() {
                std::fs::write(dir.join(file), lines(&mut of.iter().cloned())).map_err(err)?;
            }
        }
    }
    // Read before the first message, as it is in an app that has been open a while.
    lightwell_tree::ready(&lib, Duration::from_secs(60));

    let web_ = Arc::new(CaseWeb { pages: case.pages.clone(), saved: saved.clone(), broken: Mutex::default(), offline: AtomicBool::new(false), asked: Mutex::default() });
    // The case's clock runs on from its moment as the real one does.
    let (from, base) = (Instant::now(), Arc::new(AtomicI64::new(0)));
    let (h, m, dir, clock) = (home.clone(), machine.clone(), home_dir.display().to_string(), base.clone());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h, &m), home: h.clone(), os: Os::Linux, home_dir: dir.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: Some(ctx), meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m.clone()) })),
        link: Arc::new(Fixed { port: door.port, ctx }),
        now: Box::new(move || clock.load(Ordering::SeqCst) + from.elapsed().as_millis() as i64),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    desk.set_web(web_.clone(), Arc::new(Mutex::new(web::State::no_gap())));
    desk.set_outside(Arc::new(Nothing));
    let browser = machine.env.get("TRIAL_BROWSER").is_some_and(|b| !b.is_empty());
    let only: Vec<&str> = TOOLS.iter().chain(if browser { BROWSER_TOOLS } else { &[] }).copied().collect();
    desk.set_only_tools(&only);
    let events = desk.subscribe();

    // The skill files that came into play.
    let own: Vec<crate::skills::Skill> = skills.iter().flatten().filter_map(|t| crate::skills::parse(t)).collect();
    let mut loaded = std::collections::BTreeSet::new();
    let mut turns = Vec::new();
    for (i, t) in case.turns.iter().enumerate() {
        base.store(t.at - from.elapsed().as_millis() as i64, Ordering::SeqCst);
        web_.offline.store(t.offline, Ordering::SeqCst);
        web_.asked.lock().unwrap().clear();
        door.sent.lock().unwrap().clear();
        door.replies.lock().unwrap().clear();
        *door.beside.lock().unwrap() = case.beside;
        let began = Instant::now();
        // Each in a chat of its own, so nothing is remembered but what Lightwell holds, unless the case says otherwise.
        let r = desk.chat(&json!({ "sessionId": format!("trial-{}", if case.same_chat { 0 } else { i }), "text": t.text, "effort": effort }));
        let id = r.body["turnId"].as_str().ok_or(format!("{}: the question wasn't taken: {}", case.id, r.body))?.to_string();
        let (mut answer, mut error, mut stopped) = (String::new(), Value::Null, false);
        loop {
            if !stopped && began.elapsed() > most {
                (stopped, error) = (true, json!("stopped: over the time limit"));
                desk.stop();
            }
            if stopped && began.elapsed() > most + Duration::from_secs(60) {
                return Err(format!("{}: the question didn't stop", case.id));
            }
            let Ok(ev) = events.recv_timeout(Duration::from_millis(100)) else { continue };
            if ev["turnId"] != json!(id) {
                continue;
            }
            match ev["type"].as_str() {
                Some("final") => answer = ev["text"].as_str().unwrap_or("").to_string(),
                Some("error") if error.is_null() => error = ev.get("text").or(ev.get("message")).or(ev.get("error")).cloned().unwrap_or(ev.clone()),
                Some("done") => break,
                _ => {}
            }
        }
        desk.wait_for_turns(Duration::from_secs(60));
        looked_up::settle();
        if let Some(why) = web_.broken.lock().unwrap().take() {
            return Err(format!("{}: the saved pages: {why}", case.id));
        }
        let sent = std::mem::take(&mut *door.sent.lock().unwrap());
        let replies = String::from_utf8_lossy(&std::mem::take(&mut *door.replies.lock().unwrap())).to_string();
        let (thought, cut) = thoughts(&replies);
        let tools = calls(&sent);
        let names = |r: &Value| r["tools"].as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).collect::<Vec<_>>();
        let marks = signs(case.check.as_ref().unwrap_or(&Value::Null), &answer, &thought, &tools.iter().filter_map(|t| t["name"].as_str()).collect::<Vec<_>>(), &sent.iter().flat_map(names).collect::<Vec<_>>(), cut || stopped);
        loaded.extend(own.iter().filter(|s| sent.iter().flat_map(|r| r["messages"].as_array().into_iter().flatten()).any(|m| m["content"].as_str().is_some_and(|c| c.contains(&s.body)))).map(|s| s.name.clone()));
        let offered: Vec<Value> = sent.first().and_then(|r| r["tools"].as_array()).into_iter().flatten().map(|t| t["function"]["name"].clone()).collect();
        let seconds = (began.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        turns.push(json!({ "question": t.text, "date": today(t.at), "tools": tools, "signs": marks, "offered": offered, "given": given(&sent), "answer": answer, "error": error, "web": *web_.asked.lock().unwrap(), "requests": sent.len(), "thoughtless": thoughtless(&replies), "seconds": seconds }));
        if let Some(t) = turns.last_mut().filter(|_| *whole) {
            t["schemas"] = sent.first().map_or(Value::Null, |r| r["tools"].clone());
            t["messages"] = json!(talk(&sent, t["answer"].as_str().unwrap_or("")));
        }
    }
    let kept = std::fs::read_to_string(lib.join("looked-up/entries.jsonl")).unwrap_or_default();
    let kept: Vec<Value> = kept.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let right = case.check.as_ref().map(|c| {
        let t = turns.last().unwrap_or(&Value::Null);
        let called: Vec<&str> = t["tools"].as_array().into_iter().flatten().filter_map(|x| x["name"].as_str()).collect();
        t["error"].is_null() && right(c, t["answer"].as_str().unwrap_or(""), &called)
    });
    // The case's browser goes with the case (browser_hand.rs keeps one open between calls).
    crate::agent::browser_hand::close_browser();
    Ok(json!({ "id": case.id, "saving": saving, "right": right, "tokens": door.wrote.load(Ordering::SeqCst), "turns": turns, "skills": loaded, "lightwell": kept }))
}

/// What the app looked up itself and put beside the message before the model answered, or "".
fn given(sent: &[Value]) -> String {
    sent.first().map(notes).and_then(|mut n| n.pop()).unwrap_or_default()
}

/// What the app put beside each of the user's messages in a request, "" where it put nothing: earlier messages keep
/// their notes.
fn notes(request: &Value) -> Vec<String> {
    let text = |m: &Value| match &m["content"] {
        Value::String(s) => s.clone(),
        c => c.as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
    };
    let note = |t: String| {
        let t = &t[t.find(knowledge::GIVEN_START)?..];
        let t = t.split(crate::agent::request::TURN_NOTE_END).next()?;
        Some(t.split(&format!("\n\n{}", crate::lightwell_browse::MAP_HEAD)).next()?.to_string())
    };
    let all: Vec<&Value> = request["messages"].as_array().into_iter().flatten().collect();
    // The note is in the message, or a message of its own just before it (a model that isn't on this computer).
    let at = |i: usize| i.checked_sub(1).map(|b| all[b]).filter(|m| m["role"] == "system").into_iter().chain([all[i]]);
    (0..all.len()).filter(|i| all[*i]["role"] == "user").map(|i| at(i).map(text).find_map(note).unwrap_or_default()).collect()
}

#[cfg(test)]
#[test]
fn the_note_beside_a_message_ends_before_the_message() {
    let note = |fact: &str| json!({ "role": "system", "content": format!("Current date and time for Sam: 9:26.\n\n{} {fact}", knowledge::GIVEN_START) });
    let say = |role: &str, t: &str| json!({ "role": role, "content": t });
    let mut messages = vec![say("system", "A"), note("Old."), say("user", "before"), say("assistant", "ok"), note("One fact."), say("user", "the question")];
    crate::agent::request::note_in_message(&mut messages);
    assert_eq!(given(&[json!({ "messages": messages })]), format!("{} One fact.", knowledge::GIVEN_START));
    messages.truncate(3);
    messages.push(say("user", "no note"));
    assert_eq!(given(&[json!({ "messages": messages })]), "");
}

/// What the model thought in its replies (server-sent events), and whether one was cut off at the token limit.
fn thoughts(replies: &str) -> (String, bool) {
    let mut out = (String::new(), false);
    for v in replies.lines().filter_map(|l| serde_json::from_str::<Value>(l.strip_prefix("data: ")?).ok()) {
        let c = &v["choices"][0];
        out.0 += c["delta"]["reasoning_content"].as_str().unwrap_or("");
        out.1 |= c["finish_reason"] == "length";
    }
    out
}

/// How many of the replies (server-sent events, one `[DONE]` each) wrote no reasoning at all (Models handoff 202).
fn thoughtless(replies: &str) -> usize {
    replies.split("data: [DONE]").filter(|r| r.contains("data: ")).filter(|r| thoughts(r).0.trim().is_empty()).count()
}

#[cfg(test)]
#[test]
fn replies_that_wrote_no_reasoning_are_counted() {
    let think = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"So 42\"}}]}\n\ndata: [DONE]\n";
    let bare = "data: {\"choices\":[{\"delta\":{\"content\":\"42\"}}]}\n\ndata: [DONE]\n";
    assert_eq!(thoughtless(&format!("{think}{bare}{bare}")), 2);
}

/// The signs on a wrong reply that say what kind of trouble it is in, by their names in the Models project's fixes.json.
fn signs(check: &Value, answer: &str, thought: &str, called: &[&str], offered: &[String], cut: bool) -> Vec<&'static str> {
    if right(check, answer, called) {
        return vec![];
    }
    let mut out = Vec::new();
    let plain: String = answer.chars().filter(|c| !matches!(c, '*' | '`' | '$')).collect();
    let words = |k: &str| check[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
    // The right answer stands in `t`, by a lenient reading.
    let there = |t: &str| match check["kind"].as_str() {
        Some("number") => {
            let want = check["answer"].as_f64().unwrap_or(f64::NAN);
            t.split(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ',' | '-')).filter_map(|w| w.trim_matches(['.', ',']).replace(',', "").parse::<f64>().ok()).any(|n| (n - want).abs() <= check["tolerance"].as_f64().unwrap_or(0.0) + want.abs() * 1e-9)
        }
        Some("text") => words("accept").iter().any(|w| whole(&one_line(t), &one_line(w))) && !words("reject").iter().any(|w| whole(&one_line(t), &one_line(w))),
        _ => false,
    };
    // A letter or a small number stands in most thoughts by chance.
    let telling = check["kind"] == "text" || check["answer"].as_f64().is_some_and(|n| n.abs() >= 20.0 || n.fract() != 0.0);
    let last = plain.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    if there(last) || check["kind"] == "choice" && letter(&plain, false).is_some_and(|l| check["answer"] == json!(l)) {
        out.push("broken form");
    } else if telling && there(thought) {
        out.push("found then lost");
    }
    if called.iter().any(|t| !offered.iter().any(|o| o == t)) || words("never").iter().any(|t| called.contains(t)) {
        out.push("wrong tool use");
    }
    if answer.trim().is_empty() && !cut || crate::lab_fit::looping(answer) || crate::lab_fit::looping(thought) {
        out.push("stuck");
    } else if cut {
        out.push("out of room");
    } else if out.is_empty() {
        out.push("clean but wrong");
    }
    out
}

/// The whole exchange: the last request's messages, each tool result as it first came, and the answer.
fn talk(sent: &[Value], answer: &str) -> Vec<Value> {
    let list = |r: &Value| r["messages"].as_array().cloned().unwrap_or_default();
    let mut out = sent.last().map(list).unwrap_or_default();
    for m in out.iter_mut().filter(|m| m["role"] == "tool" && !m["tool_call_id"].is_null()) {
        if let Some(first) = sent.iter().flat_map(list).find(|x| x["role"] == "tool" && x["tool_call_id"] == m["tool_call_id"]) {
            *m = first;
        }
    }
    out.push(json!({ "role": "assistant", "content": answer }));
    out
}

/// The tool calls in the requests, in order, each with what it was answered. A call shows once the next request carries
/// it, and an old answer may be shortened in later ones, so the first showing counts.
fn calls(sent: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    let args_of = |c: &Value| {
        let args = &c["function"]["arguments"];
        args.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(args.clone())
    };
    let key = |c: &Value| format!("{} {} {}", c["id"], c["function"]["name"], args_of(c));
    // What the first request carries is from earlier turns of the chat.
    for c in sent.first().and_then(|r| r["messages"].as_array()).into_iter().flatten().filter_map(|m| m["tool_calls"].as_array()).flatten() {
        seen.insert(key(c));
    }
    for r in sent {
        let none = Vec::new();
        let list = r["messages"].as_array().unwrap_or(&none);
        for (i, m) in list.iter().enumerate() {
            for c in m["tool_calls"].as_array().unwrap_or(&none) {
                let args = args_of(c);
                if !seen.insert(key(c)) {
                    continue;
                }
                let answer = list[i + 1..].iter().take_while(|x| x["role"] == "tool").find(|x| x["tool_call_id"] == c["id"]).map(|x| x["content"].clone()).unwrap_or(Value::Null);
                out.push(json!({ "name": c["function"]["name"], "arguments": args, "result": answer }));
            }
        }
    }
    out
}

// ---- marking ---------------------------------------------------------------------------------------------------------

/// Whether a case's `check` can be used; every key must be known (docs/lookup-trial.md has the format).
fn check_ok(c: &Value) -> Res<()> {
    known(c, "a check", &["kind", "answer", "tolerance", "accept", "reject", "must", "never"])?;
    let words = |k: &str| list(c, k).and_then(|l| if l.iter().all(|x| x.as_str().is_some_and(|s| !s.trim().is_empty())) { Ok(l.len()) } else { Err(format!("{k:?} must be a list of words")) });
    let (accept, _, must, never) = (words("accept")?, words("reject")?, words("must")?, words("never")?);
    for k in ["must", "never"] {
        if let Some(t) = list(c, k)?.iter().filter_map(Value::as_str).find(|t| !TOOLS.contains(t) && !BROWSER_TOOLS.contains(t)) {
            return Err(format!("{k:?} names {t}, a tool that doesn't run here"));
        }
    }
    match c["kind"].as_str() {
        Some("number") if c["answer"].is_number() && (c["tolerance"].is_null() || c["tolerance"].as_f64().is_some_and(|t| t >= 0.0)) => Ok(()),
        Some("number") => Err("a number check needs \"answer\", a number".into()),
        Some("choice") if c["answer"].as_str().is_some_and(|a| a.len() == 1 && ("A"..="J").contains(&a)) => Ok(()),
        Some("choice") => Err("a choice check needs \"answer\", a letter from A to J".into()),
        Some("text") if accept > 0 => Ok(()),
        Some("text") => Err("a text check needs \"accept\"".into()),
        Some("tools") if must + never > 0 => Ok(()),
        Some("tools") => Err("a tools check needs \"must\" or \"never\"".into()),
        k => Err(format!("a check's kind is number, choice, text or tools, not {k:?}")),
    }
}

/// Whether an answer passes its check. The line after the last "Answer:" is read, or the whole reply when there is none.
pub fn right(c: &Value, answer: &str, called: &[&str]) -> bool {
    let has = |k: &str| c[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
    if has("must").iter().any(|t| !called.contains(t)) || has("never").iter().any(|t| called.contains(t)) {
        return false;
    }
    let plain: String = answer.replace('\u{2212}', "-").chars().filter(|c| !matches!(c, '*' | '`' | '$')).collect();
    let marked = plain.to_ascii_lowercase().rfind("answer:").map(|i| plain[i + 7..].lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(""));
    let text = marked.unwrap_or(&plain);
    match c["kind"].as_str() {
        Some("number") => {
            let (want, off) = (c["answer"].as_f64().unwrap_or(f64::NAN), c["tolerance"].as_f64().unwrap_or(0.0));
            last_number(text).is_some_and(|n| (n - want).abs() <= off + want.abs() * 1e-9)
        }
        Some("choice") => letter(text, marked.is_some()).is_some_and(|l| c["answer"] == json!(l)),
        Some("text") => {
            let t = one_line(text);
            has("accept").iter().any(|w| whole(&t, &one_line(w))) && !has("reject").iter().any(|w| whole(&t, &one_line(w)))
        }
        _ => true,
    }
}

fn one_line(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `w` in `t` with no letter or digit against either end.
fn whole(t: &str, w: &str) -> bool {
    t.match_indices(w).any(|(i, _)| !t[..i].chars().next_back().is_some_and(char::is_alphanumeric) && !t[i + w.len()..].chars().next().is_some_and(char::is_alphanumeric))
}

fn last_number(t: &str) -> Option<f64> {
    static R: OnceLock<[regex::Regex; 2]> = OnceLock::new();
    let [frac, num] = R.get_or_init(|| {
        [regex::Regex::new(r"\\[dt]?frac\{([^{}]*)\}\{([^{}]*)\}").unwrap(), regex::Regex::new(r"(-?(?:\d[\d,]*(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?)(?:\s*/\s*(\d+(?:\.\d+)?))?").unwrap()]
    });
    let t = frac.replace_all(t, "$1/$2");
    let m = num.captures_iter(&t).last()?;
    let n = |i: usize| m.get(i).and_then(|x| x.as_str().replace(',', "").parse::<f64>().ok());
    Some(n(1)? / n(2).unwrap_or(1.0))
}

/// The letter picked: the first thing on an "Answer:" line, else the last letter in brackets or standing alone.
fn letter(t: &str, marked: bool) -> Option<String> {
    static R: OnceLock<[regex::Regex; 3]> = OnceLock::new();
    let [first, boxed, alone] = R.get_or_init(|| [r"^\W*([A-J])\b", r"[({]([A-J])[)}]", r"\b([A-J])\b"].map(|r| regex::Regex::new(r).unwrap()));
    let last = |r: &regex::Regex| r.captures_iter(t).last().map(|c| c[1].to_string());
    first.captures(t).filter(|_| marked || t.trim().len() < 5).map(|c| c[1].to_string()).or_else(|| last(boxed)).or_else(|| last(alone))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_chat_is_written_down_once_with_its_reasoning() {
        let f = std::env::temp_dir().join(format!("chat-log-{}.jsonl", std::process::id()));
        let mut l = ChatLog::new(std::fs::File::create(&f).unwrap());
        let (sys, job) = (json!({ "role": "system", "content": "S" }), json!({ "role": "user", "content": "Do it" }));
        l.asked(&json!({ "messages": [sys, job] }));
        l.replied("HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Hm\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"run_command\",\"arguments\":\"{\\\"cmd\\\"\"}}]}}]}\n\ndata: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\":1}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n");
        let call = json!({ "role": "assistant", "tool_calls": [] });
        l.asked(&json!({ "messages": [sys, job, call, { "role": "tool", "tool_call_id": "c1", "content": "the whole output" }] }));
        // Later the old output is shortened: it is in the log whole already.
        l.asked(&json!({ "messages": [sys, job, call, { "role": "tool", "tool_call_id": "c1", "content": "short" }] }));
        l.replied("HTTP/1.1 500 Oops\r\n\r\nno memory");
        let lines: Vec<Value> = std::fs::read_to_string(&f).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let _ = std::fs::remove_file(&f);
        assert_eq!(lines.len(), 6, "{lines:?}");
        assert_eq!((&lines[3]["reasoning"], &lines[3]["finish"], lines[3]["tool_calls"][0]["arguments"].as_str()), (&json!("Hm"), &json!("tool_calls"), Some("{\"cmd\":1}")));
        assert_eq!(lines[4]["content"], "the whole output");
        assert_eq!((lines[5]["error"].as_str(), &lines[5]["finish"], &lines[5]["request"]), (Some("no memory"), &Value::Null, &json!(3)));
    }

    use super::*;

    #[test]
    fn answers_are_marked_as_the_format_says() {
        let n = |a: f64, t: f64| json!({ "kind": "number", "answer": a, "tolerance": t });
        for (c, answer, ok) in [
            (n(399.5, 0.01), "17% of 2,350 is worked out so.\n\n**Answer: 399.50**\n\nThat took 3 steps.", true),
            (n(399.5, 0.01), "Answer: 400", false),
            (n(1234.5, 0.0), "It comes to $1,234.5 dollars", true),
            (n(-3.0, 0.0), "Answer: \u{2212}3", true),
            (n(0.375, 1e-6), "Answer: $\\frac{3}{8}$", true),
            (n(200000.0, 0.0), "Answer: 2e5", true),
            (n(5.0, 0.0), "I can't say.", false),
            (json!({ "kind": "choice", "answer": "C" }), "B looks right at first.\nAnswer: (C) Argon", true),
            (json!({ "kind": "choice", "answer": "C" }), "**C**", true),
            (json!({ "kind": "choice", "answer": "C" }), "A gas is needed, so it is (C).", true),
            (json!({ "kind": "choice", "answer": "C" }), "Answer: B", false),
            (json!({ "kind": "text", "accept": ["16:10", "4:10 pm"] }), "Answer:  4:10   PM", true),
            (json!({ "kind": "text", "accept": ["cat"] }), "Answer: concatenate", false),
            (json!({ "kind": "text", "accept": ["paris"], "reject": ["london"] }), "Paris or London", false),
        ] {
            assert_eq!(right(&c, answer, &[]), ok, "{c} {answer:?}");
        }
        let t = json!({ "kind": "tools", "must": ["calculate"], "never": ["remember"] });
        assert!(right(&t, "", &["calculate"]) && !right(&t, "", &[]) && !right(&t, "", &["calculate", "remember"]));
    }

    #[test]
    fn a_wrong_reply_shows_what_is_wrong_with_it() {
        let n = json!({ "kind": "number", "answer": 42 });
        let tools = vec!["calculate".to_string()];
        let is = |c: &Value, a: &str, t: &str, called: &[&str], cut: bool| signs(c, a, t, called, &tools, cut);
        assert_eq!(is(&n, "Answer: 42", "", &["made_up"], false), Vec::<&str>::new());
        assert_eq!(is(&n, "Answer: 41", "It is 41.", &[], false), ["clean but wrong"]);
        assert_eq!(is(&n, "Answer: 41", "So 42. Or 41?", &["calculate"], false), ["found then lost"]);
        assert_eq!(is(&n, "Answer: 42 boxes in 6 days", "", &["made_up"], false), ["broken form", "wrong tool use"]);
        assert_eq!((is(&n, "", "", &[], false), is(&n, "", "Then I", &[], true)), (vec!["stuck"], vec!["out of room"]));
        assert_eq!(is(&n, &"The same line is said over and over again. ".repeat(20), "", &[], true), ["stuck"]);
        assert_eq!(is(&json!({ "kind": "tools", "never": ["calculate"] }), "Done.", "", &["calculate"], false), ["wrong tool use"]);
        let sse = "HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"reasoning_content\":\"So 42\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n";
        assert_eq!(thoughts(sse), ("So 42".to_string(), true));
    }

    #[test]
    fn a_check_that_cant_be_used_is_an_error() {
        let c = |check: Value| cases(&json!({ "id": "a", "date": "2026-12-26", "question": "q", "check": check }).to_string(), "p").map(|c| c.len());
        assert_eq!(c(json!({ "kind": "choice", "answer": "C" })), Ok(1));
        for bad in [json!({ "kind": "number", "answer": "4" }), json!({ "kind": "choice", "answer": "K" }), json!({ "kind": "text" }), json!({ "kind": "tools", "must": ["run_command"] }), json!({ "kind": "text", "accept": ["x"], "tolerence": 1 })] {
            assert!(c(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_case_can_hide_the_note_beside_a_message_or_its_links() {
        let note = format!("{} Use it.\n1. Iron: \"a metal\"\n{LINKS}\n- Steel (used in)", knowledge::GIVEN_START);
        let body = |note: &str| json!({ "messages": [{ "role": "user", "content": format!("What is iron?\n\n{note}\n\n{} two packs", crate::lightwell_browse::MAP_HEAD) }] }).to_string();
        let left = |b| String::from_utf8(leave_out(body(&note).as_bytes(), b).unwrap()).unwrap();
        assert_eq!(left(Beside::NoLinks), body(&note.replace(&format!("\n{LINKS}\n- Steel (used in)"), "")));
        assert_eq!(left(Beside::Nothing), body(""));
        assert!(Case::from_json(&json!({ "id": "a", "date": "2026-12-26", "question": "b", "beside": "none" })).is_err());
    }

    #[test]
    fn with_a_saved_web_every_request_goes_to_this_computer() {
        for bad in ["https://127.0.0.1:1", "http://example.com:80", "http://10.0.0.5:80", "http://127.0.0.1@example.com:80", "http://127.0.0.1:1/?a", "http://127.0.0.1.example.com:80"] {
            assert!(Saved::at(bad).is_err(), "{bad}");
        }
        for good in ["http://127.0.0.1:9", "http://localhost:9/pages"] {
            assert!(Saved::at(good).is_ok(), "{good}");
        }
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let saved = Saved::at(&format!("http://127.0.0.1:{}/pages", l.local_addr().unwrap().port())).unwrap();
        let served = std::thread::spawn(move || {
            let answers = ["HTTP/1.0 403 Forbidden\r\n\r\n<p>No entry</p>", "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n", "HTTP/1.0 200 OK\r\nContent-Length: 9\r\n\r\nshort"];
            answers.map(|a| {
                let (mut s, _) = l.accept().unwrap();
                let (mut raw, mut b) = (Vec::new(), [0u8; 4096]);
                let got = loop {
                    let n = s.read(&mut b).unwrap();
                    raw.extend_from_slice(&b[..n]);
                    let t = String::from_utf8_lossy(&raw).to_string();
                    let done = t.split_once("\r\n\r\n").is_some_and(|(h, body)| h.contains(&format!("Content-Length: {}", body.len())));
                    if done || n == 0 {
                        break t;
                    }
                };
                s.write_all(a.as_bytes()).unwrap();
                got
            })
        });
        // The case's own page of the same address isn't used.
        let web = CaseWeb { pages: vec![json!({ "url": "https://a.example/x", "text": "own" })], saved: Some(saved), broken: Mutex::default(), offline: AtomicBool::new(false), asked: Mutex::default() };
        let cut = Cut::new();
        let mut o = web.open_web("GET", "https://a.example/x?q=two words&n=1", &[("cookie".into(), "secret".into())], &cut).unwrap();
        let mut body = String::new();
        o.body.read_to_string(&mut body).unwrap();
        assert_eq!((o.status, body.as_str(), o.header("content-type")), (403, "<p>No entry</p>", Some("text/html; charset=utf-8")));
        let o = web.send_web("POST", "https://b.example/", &[("Content-Type".into(), "text/plain".into())], b"q=1", &cut).unwrap();
        assert_eq!((o.status, o.header("location")), (302, Some("/b")));
        assert!(web.broken.lock().unwrap().is_none());
        // Half an answer is the program's fault, not a site's, and ends the run; so is no answer.
        assert!(web.open("GET", "https://c.example/", &[], &cut).is_err());
        assert!(web.broken.lock().unwrap().take().unwrap().contains("5 of 9 bytes"));
        let got = served.join().unwrap();
        assert!(got[0].starts_with("GET /pages/?url=https%3A%2F%2Fa.example%2Fx%3Fq%3Dtwo%20words%26n%3D1 HTTP/1.0\r\n") && !got[0].contains("secret"), "{}", got[0]);
        assert!(got[1].starts_with("POST /pages/?url=https%3A%2F%2Fb.example%2F HTTP/1.0\r\n") && got[1].ends_with("\r\n\r\nq=1") && got[1].contains("Content-Type: text/plain"), "{}", got[1]);
        assert!(web.open("GET", "https://c.example/", &[], &cut).is_err());
        assert!(web.broken.lock().unwrap().is_some());
        // Offline stays offline.
        web.broken.lock().unwrap().take();
        web.offline.store(true, Ordering::SeqCst);
        assert!(web.open("GET", "https://c.example/", &[], &cut).is_err() && web.broken.lock().unwrap().is_none());
    }

    #[test]
    fn a_second_question_in_one_chat_counts_only_its_own_calls() {
        let call = |id: &str| json!({ "role": "assistant", "tool_calls": [{ "id": id, "function": { "name": "lookup", "arguments": "{\"query\":\"iron\"}" } }] });
        let answer = |id: &str| json!({ "role": "tool", "tool_call_id": id, "content": id });
        let first = vec![json!({ "role": "user", "content": "a" }), call("1"), answer("1"), json!({ "role": "user", "content": "b" })];
        let second: Vec<Value> = first.iter().cloned().chain([call("2"), answer("2")]).collect();
        let got = calls(&[json!({ "messages": first }), json!({ "messages": second })]);
        assert_eq!(got, [json!({ "name": "lookup", "arguments": { "query": "iron" }, "result": "2" })]);
        assert!(Case::from_json(&json!({ "id": "a", "date": "2026-12-26", "turns": ["b", "c"], "same_chat": true })).unwrap().same_chat);
    }
}
