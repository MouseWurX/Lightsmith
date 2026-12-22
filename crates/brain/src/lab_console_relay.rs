// The Forge console's relay (Bob's src/lab-console.js startRelay and relayOne): tool, then the Lab, then the server,
// with every request and reply on the record. It listens on this computer only (127.0.0.1, a free port) and sends each
// request on to where the console points now: the model loaded here, the chat's own model, a rented GPU's door, or a
// target typed as an https link. Keys in headers pass through to the server and never show; bodies are scrubbed.
//
// A chat reply goes into the Chat as it comes: the console's own into its waiting turn, a tool's into a turn of its
// own. With "Hold each request", a tool's POST, PUT, PATCH or DELETE waits until the owner sends it (as fixed) or
// drops it (499). Calls to a model server have a connect time limit only, never a whole-request limit.

use crate::js;
use crate::lab_console::{cut, pretty, Console, Pending};
use serde_json::{json, Map, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const CONNECT: Duration = Duration::from_secs(10);
/// How often a read in progress looks up to see whether it was stopped (not a time limit).
const POLL: Duration = Duration::from_millis(250);

/// startRelay: the relay's address, started on first use.
pub fn start(c: &Console) -> Result<String, String> {
    if let Some(r) = c.lock().relay.as_ref() {
        return Ok(r.url.clone());
    }
    let l = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let url = format!("http://127.0.0.1:{port}");
    {
        let mut st = c.lock();
        if let Some(r) = st.relay.as_ref() {
            return Ok(r.url.clone());
        }
        st.relay = Some(crate::lab_console::Relay { url: url.clone(), port, stop: stop.clone() });
    }
    let me: Weak<Console> = Arc::downgrade(&c.arc());
    std::thread::spawn(move || {
        for s in l.incoming() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(s) = s else { continue };
            let Some(con) = me.upgrade() else { break };
            std::thread::spawn(move || {
                let mut s = s;
                if let Err(e) = relay_one(&con, &mut s) {
                    let body = json!({ "error": e }).to_string();
                    let _ = write!(s, "HTTP/1.1 502 Bad Gateway\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                }
            });
        }
    });
    Ok(url)
}

/// A request as it came: method, path and query, headers, body.
struct Req {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn find(h: &[u8], pat: &[u8]) -> Option<usize> {
    h.windows(pat.len()).position(|w| w == pat)
}

/// The head of an HTTP message (to the blank line), and what came after it.
fn read_head(s: &mut dyn Read) -> Result<(String, Vec<u8>), String> {
    let mut buf = vec![];
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).into_owned();
            return Ok((head, buf[i + 4..].to_vec()));
        }
        if buf.len() > 256 * 1024 {
            return Err("The request's head is too long.".into());
        }
        match s.read(&mut chunk) {
            Ok(0) => return Err("The connection closed before the request was whole.".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn header_list(head: &str) -> (String, Vec<(String, String)>) {
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("").to_string();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    (first, headers)
}

fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn read_request(s: &mut TcpStream) -> Result<Req, String> {
    let (head, mut rest) = read_head(s)?;
    let (first, headers) = header_list(&head);
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let url = parts.next().unwrap_or("/").to_string();
    let chunked = header(&headers, "transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked"));
    let len = header(&headers, "content-length").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    let mut chunk = [0u8; 8192];
    if chunked {
        let mut d = Dechunk::default();
        let mut body = vec![];
        d.feed(&rest, &mut body);
        while !d.done {
            match s.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => d.feed(&chunk[..n], &mut body),
                Err(e) => return Err(e.to_string()),
            }
        }
        return Ok(Req { method, url, headers, body });
    }
    while rest.len() < len {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => rest.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(e.to_string()),
        }
    }
    rest.truncate(len);
    Ok(Req { method, url, headers, body: rest })
}

/// A chunked body, taken apart as it comes.
#[derive(Default)]
pub(crate) struct Dechunk {
    buf: Vec<u8>,
    /// Bytes left in the chunk being read, and whether its closing \r\n is still to come.
    left: usize,
    tail: bool,
    pub done: bool,
}

impl Dechunk {
    pub fn feed(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.buf.extend_from_slice(data);
        loop {
            if self.done {
                return;
            }
            if self.left > 0 {
                let n = self.left.min(self.buf.len());
                if n == 0 {
                    return;
                }
                out.extend(self.buf.drain(..n));
                self.left -= n;
                if self.left == 0 {
                    self.tail = true;
                }
                continue;
            }
            if self.tail {
                if self.buf.len() < 2 {
                    return;
                }
                self.buf.drain(..2);
                self.tail = false;
                continue;
            }
            let Some(i) = find(&self.buf, b"\r\n") else { return };
            let line = String::from_utf8_lossy(&self.buf[..i]).into_owned();
            self.buf.drain(..i + 2);
            let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
            if size == 0 {
                self.done = true;
                return;
            }
            self.left = size;
        }
    }
}

/// A connection to the server: plain, or TLS for an https target.
trait Conn: Read + Write + Send {
    fn set_poll(&self, d: Option<Duration>);
}
impl Conn for TcpStream {
    fn set_poll(&self, d: Option<Duration>) {
        let _ = self.set_read_timeout(d);
    }
}
impl Conn for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn set_poll(&self, d: Option<Duration>) {
        let _ = self.sock.set_read_timeout(d);
    }
}

/// Where an address points: https or not, the host, the port, and the path in front of each request's.
fn parse_url(u: &str) -> Result<(bool, String, u16, String), String> {
    let (tls, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("{u} isn't a web address."));
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h.to_string(), p.parse().map_err(|_| "That port isn't a number.".to_string())?),
        _ => (hostport.to_string(), if tls { 443 } else { 80 }),
    };
    Ok((tls, host, port, path))
}

fn connect(tls: bool, host: &str, port: u16) -> Result<Box<dyn Conn>, String> {
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("fetch failed: {e}"))?.collect();
    let mut last = "fetch failed".to_string();
    let tcp = addrs.iter().find_map(|a| match TcpStream::connect_timeout(a, CONNECT) {
        Ok(s) => Some(s),
        Err(e) => {
            last = format!("fetch failed: {e}");
            None
        }
    });
    let tcp = tcp.ok_or(last)?;
    if !tls {
        return Ok(Box::new(tcp));
    }
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider)).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.with_root_certificates(roots).with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| format!("{host} isn't a server name."))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    Ok(Box::new(rustls::StreamOwned::new(conn, tcp)))
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        499 => "Client Closed Request",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

fn answer(s: &mut TcpStream, status: u16, body: &Value) {
    let b = body.to_string();
    let _ = write!(s, "HTTP/1.1 {status} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", reason(status), b.len());
}

/// Whether the tool gave up on its request (its connection closed).
fn gone(s: &TcpStream) -> bool {
    if s.set_nonblocking(true).is_err() {
        return false;
    }
    let mut b = [0u8; 1];
    let r = matches!(s.peek(&mut b), Ok(0));
    let _ = s.set_nonblocking(false);
    r
}

fn push(c: &Console, text: &str, kind: &'static str) {
    c.push("traffic", text, true, kind);
}

fn log(c: &Console, pairs: &[(&str, Value)]) {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert((*k).into(), v.clone());
    }
    c.traffic_log(m);
}

/// relayOne: one request from a tool (or the console itself), on the record both ways.
fn relay_one(c: &Arc<Console>, s: &mut TcpStream) -> Result<(), String> {
    let req = read_request(s)?;
    let target = c.target_url();
    let mut body = String::from_utf8_lossy(&req.body).into_owned();
    let mine = header(&req.headers, "x-lab-console") == Some("1");
    let id = {
        let mut st = c.lock();
        st.req_seq += 1;
        st.req_seq
    };
    let who = if mine { "you" } else { "a tool" };
    if target.is_empty() {
        answer(s, 503, &json!({ "error": "No server is loaded in the Lab console." }));
        push(c, &format!("\u{2192} #{id} {} {} from {who}: no server to send it to", req.method, req.url), "error");
        return Ok(());
    }
    let headers: Vec<(String, String)> = req.headers.iter().filter(|(k, _)| !["host", "connection", "content-length", "x-lab-console", "accept-encoding", "transfer-encoding"].contains(&k.as_str())).cloned().collect();
    let keyed = headers.iter().any(|(k, _)| {
        let k = k.to_ascii_lowercase();
        k.contains("auth") || k.contains("token") || k.contains("key")
    });
    push(c, &format!("\u{2192} #{id} {} {} from {who}{}", req.method, req.url, if keyed { " (with a key, hidden)" } else { "" }), "sent");
    if !body.is_empty() {
        push(c, &cut(&pretty(&body)), "sent");
    }
    log(c, &[("id", json!(id)), ("dir", json!("sent")), ("method", json!(req.method)), ("url", json!(req.url)), ("headers", crate::lab_console::hide_headers(&headers)), ("body", json!(body))]);
    let holding = c.lock().hold;
    if holding && !mine && ["POST", "PUT", "PATCH", "DELETE"].contains(&req.method.as_str()) {
        c.lock().pending.insert(id, Pending { id, method: req.method.clone(), url: req.url.clone(), body: body.clone(), decided: None });
        push(c, &format!("#{id} is held. Read it, fix it, then Send or Drop."), "note");
        let (send, fixed, given_up) = loop {
            let st = c.lock();
            if let Some((send, fixed)) = st.pending.get(&id).and_then(|p| p.decided.clone()) {
                break (send, fixed, false);
            }
            let (st, _) = c.decided.wait_timeout(st, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner());
            if st.pending.get(&id).is_some_and(|p| p.decided.is_some()) {
                continue;
            }
            drop(st);
            if gone(s) {
                break (false, None, true);
            }
        };
        c.lock().pending.remove(&id);
        if !send {
            push(c, &format!("#{id} {}.", if given_up { "was given up by the tool" } else { "dropped" }), "note");
            if !given_up {
                answer(s, 499, &json!({ "error": "Dropped in the Lab console." }));
            }
            return Ok(());
        }
        let same = |a: &str, b: &str| match (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => a == b,
        };
        if let Some(f) = fixed.filter(|f| !same(f, &body)) {
            body = f;
            push(c, &format!("\u{2192} #{id} sent as edited:"), "sent");
            push(c, &cut(&pretty(&body)), "sent");
            log(c, &[("id", json!(id)), ("dir", json!("sent-edited")), ("method", json!(req.method)), ("url", json!(req.url)), ("body", json!(body))]);
        }
    }
    let t0 = Instant::now();
    // The console's own chat request can be stopped by the Chat's Stop.
    let abort = if mine { c.lock().reply.as_ref().map(|r| r.abort.clone()) } else { None };
    let fail = |e: String, s: &mut TcpStream| {
        push(c, &format!("\u{2190} #{id} failed: {e}"), "error");
        log(c, &[("id", json!(id)), ("dir", json!("back")), ("error", json!(e))]);
        answer(s, 502, &json!({ "error": e }));
    };
    let (tls, host, port, base) = match parse_url(&target) {
        Ok(x) => x,
        Err(e) => {
            fail(e, s);
            return Ok(());
        }
    };
    let mut up = match connect(tls, &host, port) {
        Ok(u) => u,
        Err(e) => {
            fail(e, s);
            return Ok(());
        }
    };
    let get = ["GET", "HEAD"].contains(&req.method.as_str());
    let mut head = format!("{} {}{} HTTP/1.1\r\nhost: {}\r\n", req.method, base, req.url, if (tls && port == 443) || (!tls && port == 80) { host.clone() } else { format!("{host}:{port}") });
    for (k, v) in &headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !get {
        head.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    head.push_str("connection: close\r\n\r\n");
    if let Err(e) = up.write_all(head.as_bytes()).and_then(|_| if get { Ok(()) } else { up.write_all(body.as_bytes()) }).and_then(|_| up.flush()) {
        fail(format!("fetch failed: {e}"), s);
        return Ok(());
    }
    up.set_poll(Some(POLL));
    let stopped = || abort.as_ref().is_some_and(|a| a.load(Ordering::SeqCst));
    // The server's head.
    let mut buf = vec![];
    let mut chunk = [0u8; 16384];
    let (status, rh, mut rest) = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            let (first, hs) = header_list(&String::from_utf8_lossy(&buf[..i]));
            let status: u16 = first.split_whitespace().nth(1).and_then(|x| x.parse().ok()).unwrap_or(502);
            break (status, hs, buf[i + 4..].to_vec());
        }
        if stopped() {
            fail("This operation was aborted".into(), s);
            return Ok(());
        }
        match up.read(&mut chunk) {
            Ok(0) => {
                fail("fetch failed: the server closed the connection".into(), s);
                return Ok(());
            }
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(e) => {
                fail(format!("fetch failed: {e}"), s);
                return Ok(());
            }
        }
    };
    let ct = header(&rh, "content-type").unwrap_or("application/json").to_string();
    let chunked = header(&rh, "transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked"));
    let length = header(&rh, "content-length").and_then(|n| n.parse::<usize>().ok());
    let mut out_head = format!("HTTP/1.1 {status} {}\r\ncontent-type: {ct}\r\n", reason(status));
    if chunked {
        out_head.push_str("transfer-encoding: chunked\r\n");
    } else if let Some(n) = length {
        out_head.push_str(&format!("content-length: {n}\r\n"));
    }
    out_head.push_str("connection: close\r\n\r\n");
    let mut client_ok = s.write_all(out_head.as_bytes()).is_ok();
    let sse = ct.to_ascii_lowercase().contains("event-stream");
    push(c, &format!("\u{2190} #{id} {status}{}", if sse { ", streaming" } else { "" }), "back");
    // A chat reply goes in the Chat as it comes.
    let is_chat = status < 300 && (req.url.contains("chat") || req.url.contains("completion"));
    let turn = if !is_chat {
        None
    } else if mine {
        c.lock().reply.as_ref().map(|r| r.turn)
    } else {
        let mut st = c.lock();
        if st.setup["toolReplies"] != json!(false) {
            Some(Console::say_in(&mut st, "brain", "", &format!("#{id}"), true))
        } else {
            None
        }
    };
    let mut reader = Reading { c: c.clone(), turn, said: String::new(), thinking: false, calls: Vec::new(), line: String::new() };
    let mut raw: Vec<u8> = vec![];
    let mut dech = Dechunk::default();
    let mut total = rest.len();
    let take = |bytes: &[u8], raw: &mut Vec<u8>, reader: &mut Reading, dech: &mut Dechunk| {
        let mut plain = vec![];
        if chunked {
            dech.feed(bytes, &mut plain);
        } else {
            plain.extend_from_slice(bytes);
        }
        if sse {
            reader.sse(&String::from_utf8_lossy(&plain));
        }
        raw.extend(plain);
    };
    if client_ok && !rest.is_empty() {
        client_ok = s.write_all(&rest).is_ok();
    }
    take(&std::mem::take(&mut rest), &mut raw, &mut reader, &mut dech);
    let mut cut_off = None;
    loop {
        if (chunked && dech.done) || length.is_some_and(|n| total >= n) {
            break;
        }
        if stopped() || !client_ok {
            cut_off = Some("This operation was aborted".to_string());
            break;
        }
        match up.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                client_ok = s.write_all(&chunk[..n]).and_then(|_| s.flush()).is_ok();
                take(&chunk[..n], &mut raw, &mut reader, &mut dech);
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(e) => {
                cut_off = Some(e.to_string());
                break;
            }
        }
    }
    let _ = s.flush();
    if let Some(e) = cut_off {
        push(c, &format!("\u{2190} #{id} cut off: {e}"), "error");
    }
    let raw = String::from_utf8_lossy(&raw).into_owned();
    if !sse && is_chat {
        if let Ok(j) = serde_json::from_str::<Value>(&raw) {
            let m = j.pointer("/choices/0/message").cloned().unwrap_or(json!({}));
            reader.model(m.get("reasoning_content").and_then(Value::as_str).unwrap_or(""), true);
            let content = m.get("content").and_then(Value::as_str).filter(|x| !x.is_empty()).or_else(|| j.get("content").and_then(Value::as_str)).unwrap_or("");
            reader.model(content, false);
            if let Some(tc) = m.get("tool_calls").and_then(Value::as_array) {
                reader.calls = tc.iter().map(|k| (js::string_or_empty(k.get("id")), js::string_or_empty(k.pointer("/function/name")), js::string_or_empty(k.pointer("/function/arguments")))).collect();
            }
        }
    }
    let calls: Vec<Value> = reader.calls.iter().enumerate().map(|(i, (cid, name, args))| json!({ "id": if cid.is_empty() { format!("call_{id}_{i}") } else { cid.clone() }, "name": name, "args": js::slice(args, 20000) })).collect();
    {
        let mut st = c.lock();
        if let Some(n) = turn {
            if let Some(t) = Console::turn(&mut st, n) {
                t["calls"] = json!(calls);
                t["live"] = json!(false);
                if reader.said.is_empty() && !reader.thinking && calls.is_empty() && status >= 300 {
                    t["who"] = json!("error");
                }
            }
            st.talk_rev += 1;
        }
    }
    for k in &calls {
        push(c, &format!("[calls {}({})]", js::string(k.get("name")), js::slice(k["args"].as_str().unwrap_or(""), 2000)), "back");
    }
    push(c, &if sse { cut(if reader.said.is_empty() { &raw } else { &reader.said }) } else { cut(&pretty(&raw)) }, "back");
    push(c, &format!("\u{2190} #{id} done in {:.1} s, {} KB", t0.elapsed().as_secs_f64(), (raw.len() as f64 / 102.4).round() / 10.0), "back");
    log(c, &[("id", json!(id)), ("dir", json!("back")), ("status", json!(status)), ("body", json!(raw))]);
    if mine {
        let mut st = c.lock();
        if let Some(r) = st.reply.as_mut() {
            r.text = reader.said.clone();
            r.calls = calls;
        }
    }
    // The tool's connection closes only now, so the console's own ask sees the reply on record when it returns.
    let _ = s.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// The reply as it streams: words and reasoning into the Chat's turn, tool calls gathered.
struct Reading {
    c: Arc<Console>,
    turn: Option<u64>,
    said: String,
    thinking: bool,
    calls: Vec<(String, String, String)>,
    line: String,
}

impl Reading {
    fn model(&mut self, t: &str, think: bool) {
        if t.is_empty() {
            return;
        }
        if think {
            self.thinking = true;
        } else {
            self.said.push_str(t);
        }
        if let Some(n) = self.turn {
            let mut st = self.c.lock();
            if let Some(turn) = Console::turn(&mut st, n) {
                let k = if think { "think" } else { "text" };
                turn[k] = json!(format!("{}{t}", turn[k].as_str().unwrap_or("")));
            }
            st.talk_rev += 1;
        }
    }

    fn sse(&mut self, s: &str) {
        self.line.push_str(s);
        let mut parts: Vec<String> = self.line.split('\n').map(String::from).collect();
        self.line = parts.pop().unwrap_or_default();
        for l in parts {
            let l = l.trim();
            let Some(d) = l.strip_prefix("data:") else { continue };
            let d = d.trim_start();
            if d == "[DONE]" {
                continue;
            }
            let Ok(j) = serde_json::from_str::<Value>(d) else { continue };
            let delta = j.pointer("/choices/0/delta").cloned().unwrap_or(json!({}));
            self.model(delta.get("reasoning_content").and_then(Value::as_str).unwrap_or(""), true);
            let content = delta.get("content").and_then(Value::as_str).filter(|x| !x.is_empty()).or_else(|| j.get("content").and_then(Value::as_str)).unwrap_or("");
            self.model(content, false);
            for tc in delta.get("tool_calls").and_then(Value::as_array).cloned().unwrap_or_default() {
                let k = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                while self.calls.len() <= k {
                    self.calls.push(Default::default());
                }
                let slot = &mut self.calls[k];
                if let Some(i) = tc.get("id").and_then(Value::as_str).filter(|x| !x.is_empty()) {
                    slot.0 = i.into();
                }
                if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str) {
                    slot.1.push_str(n);
                }
                if let Some(a) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                    slot.2.push_str(a);
                }
            }
        }
    }
}

/// A request from the console itself through the relay (x-lab-console: 1), read to its end. The status, or why it
/// failed. `chat`: the Chat's own ask (stopped by the Chat's Stop through the relay).
pub fn request(relay: &str, method: &str, path: &str, body: Option<&str>, _chat: bool) -> Result<u16, String> {
    let (_, host, port, _) = parse_url(relay)?;
    let mut s = TcpStream::connect_timeout(&(host.as_str(), port).to_socket_addrs_one()?, CONNECT).map_err(|e| format!("fetch failed: {e}"))?;
    let b = body.unwrap_or("");
    let mut head = format!("{method} {path} HTTP/1.1\r\nhost: {host}:{port}\r\ncontent-type: application/json\r\nx-lab-console: 1\r\nconnection: close\r\n");
    if method != "GET" {
        head.push_str(&format!("content-length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    if method != "GET" {
        s.write_all(b.as_bytes()).map_err(|e| e.to_string())?;
    }
    let mut got = vec![];
    s.read_to_end(&mut got).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&got);
    let status = text.split_whitespace().nth(1).and_then(|x| x.parse().ok()).ok_or("fetch failed: no answer")?;
    Ok(status)
}

trait OneAddr {
    fn to_socket_addrs_one(&self) -> Result<std::net::SocketAddr, String>;
}
impl OneAddr for (&str, u16) {
    fn to_socket_addrs_one(&self) -> Result<std::net::SocketAddr, String> {
        use std::net::ToSocketAddrs;
        self.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or_else(|| "No address.".to_string())
    }
}

/// ask: a request from the server side, through the relay, so it's on the record like any other.
pub fn ask(c: &Console, method: &str, path: &str, body: Option<String>) -> Result<Value, String> {
    if c.target_url().is_empty() {
        return Err("No server is loaded. load <brain> first, or target <link>.".into());
    }
    let relay = start(c)?;
    let status = request(&relay, method, path, body.as_deref(), false)?;
    Ok(json!({ "status": status }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunked_body_comes_apart_in_any_pieces() {
        let whole = b"5\r\nHello\r\n6\r\n there\r\n0\r\n\r\n";
        for step in 1..whole.len() {
            let mut d = Dechunk::default();
            let mut out = vec![];
            for piece in whole.chunks(step) {
                d.feed(piece, &mut out);
            }
            assert_eq!(out, b"Hello there");
            assert!(d.done);
        }
    }

    #[test]
    fn addresses_are_read_with_their_path() {
        assert_eq!(parse_url("https://abc-8001.proxy.example.net").unwrap(), (true, "abc-8001.proxy.example.net".into(), 443, String::new()));
        assert_eq!(parse_url("http://127.0.0.1:5999/v1/").unwrap(), (false, "127.0.0.1".into(), 5999, "/v1".into()));
        assert!(parse_url("ftp://x").is_err());
    }
}
