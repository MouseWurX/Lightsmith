//! Runs questions through the app's own chat loop on a real llama-server, with the web, the clock and Lightwell taken
//! from a file. Nothing reaches the internet: pages come from the file, and only the tools in `TOOLS` run.
//!
//!     cargo run --release -p lightsmith-brain --example lookup_trial -- <server> <cases.jsonl> <results.jsonl> [options]
//!
//!     <server>            http://127.0.0.1:8080, or another computer's address (plain http)
//!     --saving on|off|both  "Remember what it looks up" (both runs each case twice, each from the start; the default)
//!     --model NAME        the name the app words its requests for, such as qwen3.6:27b (default: what the server says)
//!     --effort low|medium|high|extreme   (default low)
//!     --minutes N         stop a question after N minutes (default 30)
//!     --settings FILE     settings.json keys to add to a fresh profile
//!     --only ID           one case
//!
//! The case file and the results are described in docs/lookup-trial.md.

use lightsmith_brain::agent::live::{Desk, Link, Setup};
use lightsmith_brain::agent::stream::{split_url, Wait};
use lightsmith_brain::lightwell_browse::LINKS;
use lightsmith_brain::agent::{web, Can, Env, Os};
use lightsmith_brain::outside::{Cut, Fetch, Opened, Outside, WebReply};
use lightsmith_brain::{config, knowledge, library, lightwell, lightwell_tree, looked_up, Home, Machine};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The tools that run: they reach the file's web and the case's own profile, no more. Any other is offered as the app offers it, and answers that it isn't available.
const TOOLS: &[&str] = &["lookup", "web_search", "fetch_page", "use_tools", "calculate", "notice_board", "remember", "bob_help"];
const DAY: i64 = 86_400_000;

type Res<T> = Result<T, String>;

fn main() -> Res<()> {
    let (mut plain, mut opts) = (Vec::new(), Map::new());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.strip_prefix("--") {
            Some(k) if ["saving", "model", "effort", "minutes", "settings", "only"].contains(&k) => {
                opts.insert(k.into(), json!(args.next().ok_or(format!("--{k} needs a value"))?));
            }
            Some(k) => return Err(format!("no option --{k}")),
            None => plain.push(a),
        }
    }
    let [server, cases, results] = plain.as_slice() else { return Err("use: <server> <cases.jsonl> <results.jsonl> [options]".into()) };
    let opt = |k: &str| opts.get(k).and_then(Value::as_str);
    let saving: &[bool] = match opt("saving").unwrap_or("both") {
        "on" => &[true],
        "off" => &[false],
        "both" => &[false, true],
        x => return Err(format!("--saving is on, off or both, not {x}")),
    };
    let effort = opt("effort").unwrap_or("low");
    if !["low", "medium", "high", "extreme"].contains(&effort) {
        return Err(format!("--effort is low, medium, high or extreme, not {effort}"));
    }
    let minutes: u64 = opt("minutes").unwrap_or("30").parse().map_err(|_| "--minutes is a number")?;
    let settings: Value = opt("settings").map_or(Ok(json!({})), |f| serde_json::from_str(&read(f)?).map_err(|e| format!("{f}: {e}")))?;
    let mut list = Vec::new();
    for (n, line) in read(cases)?.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let case = serde_json::from_str(line).map_err(|e| e.to_string()).and_then(|v| Case::from_json(&v)).map_err(|e| format!("{cases} line {}: {e}", n + 1))?;
        if opt("only").is_none_or(|id| id == case.id) {
            list.push(case);
        }
    }

    let door = Door::open(server)?;
    let ask = |path: &str| door.get(path).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()));
    if ask("/health")?["status"] != "ok" {
        return Err(format!("{server} isn't ready: /health doesn't say ok"));
    }
    let model = match opt("model") {
        Some(m) => m.to_string(),
        None => ask("/v1/models")?["data"][0]["id"].as_str().ok_or("the server names no model; give --model")?.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
    };
    let ctx = ask("/props").ok().and_then(|p| p["default_generation_settings"]["n_ctx"].as_u64()).unwrap_or(32768);
    eprintln!("{} cases on {model}, {ctx} tokens of context", list.len());

    let mut out = std::fs::File::create(results).map_err(|e| format!("{results}: {e}"))?;
    for case in &list {
        for &on in saving {
            let began = Instant::now();
            let mut row = run(case, on, &settings, &model, effort, ctx, &door, Duration::from_secs(minutes * 60))?;
            row["model"] = json!(model);
            row["effort"] = json!(effort);
            // Written as it goes, so a run that is stopped keeps what it has.
            writeln!(out, "{row}").and_then(|_| out.flush()).map_err(|e| format!("{results}: {e}"))?;
            eprintln!("{} saving {}: {:.0} s", case.id, if on { "on" } else { "off" }, began.elapsed().as_secs_f32());
        }
    }
    Ok(())
}

fn read(p: &str) -> Res<String> {
    std::fs::read_to_string(p).map(|t| t.trim_start_matches('\u{feff}').to_string()).map_err(|e| format!("{p}: {e}"))
}

// ---- the case file ---------------------------------------------------------------------------------------------------

struct Turn {
    text: String,
    at: i64,
    offline: bool,
}

struct Case {
    id: String,
    turns: Vec<Turn>,
    pages: Vec<Value>,
    entries: Vec<Value>,
    facts: Vec<Value>,
    /// The links.jsonl and tree.jsonl of the case's packs.
    links: Vec<Value>,
    tree: Vec<Value>,
    beside: Beside,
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

impl Case {
    fn from_json(v: &Value) -> Res<Case> {
        known(v, "a case", &["id", "date", "question", "turns", "offline", "pages", "entries", "facts", "links", "tree", "expect", "note", "beside"])?;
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
                known(f, "a fact row", &["thing", "property", "value", "unit", "scope", "source"])?;
                need(f, "a fact row", "property")?;
                need(f, "a fact row", "value")?;
                continue;
            }
            known(f, "a fact", &["id", "title", "text", "source", "date"])?;
            need(f, "a fact", "title")?;
            need(f, "a fact", "text")?;
        }
        let beside = match &v["beside"] {
            Value::Null => Beside::All,
            b if b == "no links" => Beside::NoLinks,
            b if b == "nothing" => Beside::Nothing,
            b => return Err(format!("\"beside\" is \"no links\" or \"nothing\", not {b}")),
        };
        Ok(Case { beside, id, turns, pages, entries: record(&entries)?, facts, links: list(v, "links")?, tree: list(v, "tree")? })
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

impl Fetch for CaseWeb {
    fn open(&self, _method: &str, url: &str, _headers: &[(String, String)], _cut: &Arc<Cut>) -> Res<Opened> {
        self.asked.lock().unwrap().push(url.to_string());
        if self.offline.load(Ordering::SeqCst) {
            return Err("fetch failed".into());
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
    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], _body: &[u8], cut: &Arc<Cut>) -> Res<Opened> {
        self.open(method, url, headers, cut)
    }
}

/// No programs and no other way out.
struct Nothing;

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
struct Door {
    port: u16,
    to: std::net::SocketAddr,
    host: String,
    base: String,
    sent: Arc<Mutex<Vec<Value>>>,
    beside: Arc<Mutex<Beside>>,
}

impl Door {
    fn open(server: &str) -> Res<Door> {
        let (name, port, path) = split_url(server.trim_end_matches('/')).ok_or("the server is a plain http address, such as http://127.0.0.1:8080")?;
        let to = (name.trim_matches(['[', ']']), port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or(format!("can't find {name}"))?;
        let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let door = Door { port: l.local_addr().map_err(|e| e.to_string())?.port(), to, host: format!("{name}:{port}"), base: path.trim_end_matches("/v1").to_string(), sent: Arc::default(), beside: Arc::default() };
        let (host, base, sent, beside) = (door.host.clone(), door.base.clone(), door.sent.clone(), door.beside.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (host, base, sent, beside) = (host.clone(), base.clone(), sent.clone(), beside.clone());
                std::thread::spawn(move || pass(s, to, &host, &base, &sent, *beside.lock().unwrap()));
            }
        });
        Ok(door)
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

/// One request through the door. The loop sends one on each connection, and closes it to stop the reply.
fn pass(mut from: TcpStream, to: std::net::SocketAddr, host: &str, base: &str, sent: &Mutex<Vec<Value>>, beside: Beside) -> Option<()> {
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
        sent.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
    }
    let ours = |l: &str| ["host:", "content-length:"].iter().any(|h| l.to_ascii_lowercase().starts_with(h));
    let rest: String = lines.filter(|l| !ours(l)).map(|l| format!("{l}\r\n")).collect();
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
    while let Some(n) = far.read(&mut buf).ok().filter(|n| *n > 0) {
        if from.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = far.shutdown(Shutdown::Both);
    Some(())
}

/// A chat request without the note the app put beside the message, or without the note's links. Only those characters go:
/// the rest reaches the server byte for byte.
fn leave_out(body: &[u8], beside: Beside) -> Option<Vec<u8>> {
    let mut out = String::from_utf8(body.to_vec()).ok()?;
    let note = given(&[serde_json::from_slice(body).ok()?]);
    let links: String = note.lines().skip_while(|l| *l != LINKS).enumerate().take_while(|(i, l)| *i == 0 || l.starts_with("- ")).map(|(_, l)| format!("\n{l}")).collect();
    let gone = if beside == Beside::Nothing { note } else { links };
    if !gone.is_empty() {
        let written = json!(gone).to_string();
        out = out.replacen(&written[1..written.len() - 1], "", 1);
    }
    Some(out.into_bytes())
}

/// The model server as the loop sees it: one model, always loaded.
struct Fixed {
    port: u16,
    ctx: u64,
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

#[allow(clippy::too_many_arguments)]
fn run(case: &Case, saving: bool, settings: &Value, model: &str, effort: &str, ctx: u64, door: &Door, most: Duration) -> Res<Value> {
    let err = |e: std::io::Error| e.to_string();
    let root = Temp(std::env::temp_dir().join(format!("lookup-trial-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let home_dir = root.0.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob/sessions")).map_err(err)?;
    let mut cfg = json!({ "host": "127.0.0.1", "engine": "llamacpp", "llamacpp": { "ctx": ctx }, "readRoots": [], "projects": {}, "webSearch": true });
    for (k, v) in settings.as_object().into_iter().flatten() {
        cfg[k] = v.clone();
    }
    cfg["models"] = json!({ "bob": model });
    cfg["rememberLookups"] = json!(saving);
    let config_file = root.0.join("config.json");
    std::fs::write(&config_file, cfg.to_string()).map_err(err)?;
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };

    let lib = library::dir(&home);
    std::fs::create_dir_all(&lib).map_err(err)?;
    let today = |ms: i64| lightsmith_brain::agent::run_tools::ymd(ms);
    if !case.entries.is_empty() {
        looked_up::put(&lib, &case.entries, &today(case.turns[0].at))?;
    }
    let (rows, passages): (Vec<&Value>, Vec<&Value>) = case.facts.iter().partition(|f| !f["thing"].is_null());
    let mut pack = |id: &str, name: &str, lines: Vec<Value>| -> Res<()> {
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
    if !passages.is_empty() {
        pack("case-reference", "Reference facts", passages.into_iter().cloned().enumerate().map(numbered).collect())?;
    }
    if !rows.is_empty() {
        let entries: Vec<_> = rows.iter().filter_map(|r| lightwell::entry_of(r)).collect();
        pack("case-facts", "Case facts", entries.iter().map(|e| json!({ "title": e.thing, "text": e.line(), "source": e.source })).enumerate().map(numbered).collect())?;
        std::fs::write(lib.join("case-facts/facts.jsonl"), lines(&mut entries.iter().map(|e| e.to_json()))).map_err(err)?;
    }
    // The case's tree and links go beside both packs: each takes the lines about what it has.
    for dir in ["case-reference", "case-facts"].map(|p| lib.join(p)).iter().filter(|d| d.is_dir()) {
        for (file, of) in [(lightwell::LINKS_FILE, &case.links), (lightwell_tree::TREE_FILE, &case.tree)] {
            if !of.is_empty() {
                std::fs::write(dir.join(file), lines(&mut of.iter().cloned())).map_err(err)?;
            }
        }
    }
    // Read before the first message, as it is in an app that has been open a while.
    lightwell_tree::ready(&lib, Duration::from_secs(60));

    let web_ = Arc::new(CaseWeb { pages: case.pages.clone(), offline: AtomicBool::new(false), asked: Mutex::default() });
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
    desk.set_web(web_.clone(), Arc::new(Mutex::new(web::State::default())));
    desk.set_outside(Arc::new(Nothing));
    desk.set_only_tools(TOOLS);
    let events = desk.subscribe();

    let mut turns = Vec::new();
    for (i, t) in case.turns.iter().enumerate() {
        base.store(t.at - from.elapsed().as_millis() as i64, Ordering::SeqCst);
        web_.offline.store(t.offline, Ordering::SeqCst);
        web_.asked.lock().unwrap().clear();
        door.sent.lock().unwrap().clear();
        *door.beside.lock().unwrap() = case.beside;
        let began = Instant::now();
        // Each in a chat of its own, so nothing is remembered but what Lightwell holds.
        let r = desk.chat(&json!({ "sessionId": format!("trial-{i}"), "text": t.text, "effort": effort }));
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
        let sent = std::mem::take(&mut *door.sent.lock().unwrap());
        let offered: Vec<Value> = sent.first().and_then(|r| r["tools"].as_array()).into_iter().flatten().map(|t| t["function"]["name"].clone()).collect();
        let seconds = (began.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        turns.push(json!({ "question": t.text, "date": today(t.at), "tools": calls(&sent), "offered": offered, "given": given(&sent), "answer": answer, "error": error, "web": *web_.asked.lock().unwrap(), "requests": sent.len(), "seconds": seconds }));
    }
    let kept = std::fs::read_to_string(lib.join("looked-up/entries.jsonl")).unwrap_or_default();
    let kept: Vec<Value> = kept.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    Ok(json!({ "id": case.id, "saving": saving, "turns": turns, "lightwell": kept }))
}

/// What the app looked up itself and put beside the message before the model answered, or "".
fn given(sent: &[Value]) -> String {
    let text = |m: &Value| match &m["content"] {
        Value::String(s) => s.clone(),
        c => c.as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
    };
    let all = sent.first().and_then(|r| r["messages"].as_array()).into_iter().flatten();
    all.map(text).find_map(|t| t.find(knowledge::GIVEN_START).map(|i| t[i..].split(&format!("\n\n{}", lightsmith_brain::lightwell_browse::MAP_HEAD)).next().unwrap_or("").to_string())).unwrap_or_default()
}

/// The tool calls in the requests, in order, each with what it was answered. A call shows once the next request carries
/// it, and an old answer may be shortened in later ones, so the first showing counts.
fn calls(sent: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for r in sent {
        let none = Vec::new();
        let list = r["messages"].as_array().unwrap_or(&none);
        for (i, m) in list.iter().enumerate() {
            for c in m["tool_calls"].as_array().unwrap_or(&none) {
                let args = &c["function"]["arguments"];
                let args = args.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(args.clone());
                if !seen.insert(format!("{} {} {args}", c["id"], c["function"]["name"])) {
                    continue;
                }
                let answer = list[i + 1..].iter().take_while(|x| x["role"] == "tool").find(|x| x["tool_call_id"] == c["id"]).map(|x| x["content"].clone()).unwrap_or(Value::Null);
                out.push(json!({ "name": c["function"]["name"], "arguments": args, "result": answer }));
            }
        }
    }
    out
}
