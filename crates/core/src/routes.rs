// The route table: the paths bob-core answers itself. Everything else goes to the brain untouched (proxy.rs).
//
// Moving a piece of Bob to Rust means adding a row here, behind its own switch (`on`), off by default, with a twin
// test showing the Rust answer equals the Node one; the Node route stays until the switch has been on for everyone.
// Rows live under /api/core/ only, a prefix the brain never uses (a test reads src/server.js to keep it that way), so a
// row can't shadow a brain route by accident. A row that takes over a brain route later must say so on purpose.
//
// Taking over on purpose: the Rust brain (lightsmith-brain) answers the route groups named in --rust, each ported
// with a parity test against Node (crates/brain/tests/parity.rs). Off by default. With a Node brain behind, it answers only
// while the home has no passcode lock and no people's profiles (Brain::may_answer): those doors are Node's then. With
// none, `lock_door` and `unlock` here are that door (crates/brain/src/people.rs).

use crate::Body;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{header, Request, Response, StatusCode};
use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PREFIX: &str = "/api/core/";

/// What a handler may know: set once at start.
pub struct Ctx {
    pub port: u16,
    pub home: Option<PathBuf>,
    pub plugins: bool,
    /// Route groups the Rust brain answers (--rust).
    pub rust: Vec<String>,
    /// The Rust brain, when any group is on.
    pub brain: Option<lightsmith_brain::Brain>,
}

pub struct Route {
    pub method: &'static str,
    pub path: &'static str,
    /// Whether this row is switched on (a row that is off passes through to the brain, as if it weren't here).
    pub on: fn(&Ctx) -> bool,
    pub handle: fn(&Ctx, &Request<hyper::body::Incoming>) -> Response<Body>,
}

pub const ROUTES: &[Route] = &[
    Route { method: "GET", path: "/api/core/health", on: |_| true, handle: health },
    Route { method: "GET", path: "/api/core/plugins", on: |c| c.plugins, handle: plugins },
];

pub fn find(ctx: &Ctx, method: &str, path: &str) -> Option<&'static Route> {
    if !path.starts_with(PREFIX) {
        return None; // the common case: one comparison and on to the brain
    }
    ROUTES.iter().find(|r| r.path == path && r.method == method && (r.on)(ctx))
}

/// The Rust brain's row for this request, when its group is on and the brain may answer now.
pub fn rust_route(ctx: &Ctx, method: &str, path: &str) -> Option<&'static lightsmith_brain::Route> {
    let brain = ctx.brain.as_ref()?;
    let r = lightsmith_brain::find(&ctx.rust, method, path)?;
    brain.may_answer().then_some(r)
}

/// With no Node behind bob-core (--brain none, --window): a request no Rust route answers gets a plain 501 naming it.
pub fn not_here(_: &Ctx, method: &str, path: &str) -> Response<Body> {
    json(StatusCode::NOT_IMPLEMENTED, &serde_json::json!({ "error": format!("Not in Lightsmith yet: {method} {path}") }))
}

/// The passcode lock and the people on this computer, in front of every route (people.rs `door`), when no Node brain is
/// there to be that door. None lets the request on. bob-core's own rows (/api/core/health) say nothing private; the
/// file search and the plugin list do wait behind it.
pub fn lock_door(ctx: &Ctx, req: &Request<hyper::body::Incoming>, local: bool) -> Option<Response<Body>> {
    let brain = ctx.brain.as_ref().filter(|b| lightsmith_brain::people::owns_the_door(b))?;
    let path = req.uri().path();
    if path == "/api/core/health" || (local && unlocks(ctx, req)) {
        return None;
    }
    if local && !host_ok(ctx, req) {
        return Some(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" })));
    }
    let cookies = req.headers().get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let reply = lightsmith_brain::people::door(brain, req.method().as_str(), path, local, lightsmith_brain::people::lock_token(cookies))?;
    let mut out = answer(reply);
    if out.status() == StatusCode::UNAUTHORIZED {
        out.headers_mut().insert(LOCKED, header::HeaderValue::from_static("1"));
    }
    Some(out)
}

/// Set on an answer refused by the passcode lock, so the window shows its lock screen (crates/talk/src/lock.rs).
pub const LOCKED: &str = "x-lightsmith-locked";

/// The lock screen's own calls (POST /unlock, and "Forgot it?" under /unlock/): only when this brain is the door.
pub fn unlocks(ctx: &Ctx, req: &Request<hyper::body::Incoming>) -> bool {
    let (method, path) = (req.method().as_str(), req.uri().path());
    (method == "POST" && path == "/unlock" || lightsmith_brain::lock_reset::is_step(method, path)) && ctx.brain.as_ref().is_some_and(lightsmith_brain::people::owns_the_door)
}

/// POST /unlock { who, code }: the owner's passcode or a person's own. The same gates as every other write.
pub async fn unlock(ctx: &Ctx, req: Request<hyper::body::Incoming>) -> Response<Body> {
    if let Some(no) = gates(ctx, &req, true) {
        return no;
    }
    let (method, path) = (req.method().as_str().to_string(), req.uri().path().to_string());
    let bytes = match http_body_util::Limited::new(req.into_body(), 4096).collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return json(StatusCode::BAD_REQUEST, &serde_json::json!({ "error": "bad body" })),
    };
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let text = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (who, code) = (text("who"), text("code"));
    let brain = ctx.brain.as_ref().expect("unlocks checked").twin();
    if path != "/unlock" {
        return beside(move || lightsmith_brain::lock_reset::at_the_door(&brain, &method, &path, &body)).await;
    }
    // Checking a passcode is slow on purpose (scrypt), so it runs beside the front door.
    beside(move || lightsmith_brain::people::unlock(&brain, if who.is_empty() { lightsmith_brain::people::MAIN } else { &who }, &code)).await
}

/// Runs a slow answer on a thread of its own, so every other request goes on meanwhile.
async fn beside(f: impl FnOnce() -> lightsmith_brain::Reply + Send + 'static) -> Response<Body> {
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => answer(r),
        Err(_) => json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "That stopped before it finished. The details are in the log." })),
    }
}

/// Routes that zip or unzip a whole home, wait for a picked file, check a passcode or ask the small brain.
const SLOW: &[&str] = &["/api/backup/", "/api/checkins", "/api/users/switch", "/api/everyday/profiles"];

/// Lists that read every model on the disk: slow the first time after the computer starts, and they only read.
const SLOW_LISTS: &[&str] = &["/api/models", "/api/roles", "/api/hardware"];

fn slow(method: &str, path: &str) -> bool {
    method == "GET" && SLOW_LISTS.contains(&path) || method == "POST" && SLOW.iter().any(|s| if s.ends_with('/') { path.starts_with(s) } else { path == *s })
}

/// Whether GET /api/events is the Rust agent's (its group is on and the brain may answer now).
pub fn events_route(ctx: &Ctx, method: &str, path: &str) -> bool {
    method == "GET" && path == "/api/events" && ctx.rust.iter().any(|g| g == "agent") && ctx.brain.as_ref().is_some_and(|b| b.may_answer())
}

/// GET /api/events (src/server.js) from the Rust agent: Server-Sent Events, one frame per event as it happens, Bob's
/// state and the waiting cards first, the beat after 20 seconds of quiet. A thread of the brain's writes the frames;
/// when the window goes, the body is dropped, the thread sees it and stops, and the bus forgets the listener.
/// `local`: from this computer (checked here); through the door for phones (door.rs checked it).
pub fn events(ctx: &Ctx, req: &Request<hyper::body::Incoming>, local: bool) -> Response<Body> {
    if local && !host_ok(ctx, req) {
        return json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" }));
    }
    let brain = ctx.brain.as_ref().expect("events_route checked");
    let (mut first, rx) = brain.desk().events();
    // A file or model another device offered while no window was open. Only this computer's window may answer it.
    if local && ctx.rust.iter().any(|g| g == "mesh") {
        first.extend(brain.mesh_files().inbox.waiting());
    }
    let pipe = std::sync::Arc::<Line>::default();
    let writer = pipe.clone();
    std::thread::spawn(move || {
        // When the brain ends it (someone else is in, or the lock closed), the window's connection ends and it asks again.
        let _ends = Ends(writer.clone());
        let mut write = |frame: String| push(&writer, frame.into_bytes());
        lightsmith_brain::agent::live::pump_events(first, rx, std::time::Duration::from_secs(20), &mut write);
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONNECTION, "keep-alive")
        .body(SseBody(pipe).map_err(|never| match never {}).boxed())
        .expect("fixed headers")
}

/// How much a streamed answer holds for a slow caller before its writer waits.
const PIPE_FULL: usize = 4 << 20;

/// One piece handed to a streamed answer, waiting while the caller is slow to take what is queued; false once the
/// caller has gone.
fn push(line: &Line, piece: Vec<u8>) -> bool {
    let mut p = line.pipe.lock().unwrap();
    while !p.gone && p.waiting > PIPE_FULL {
        p = line.room.wait(p).unwrap();
    }
    if p.gone {
        return false;
    }
    if !piece.is_empty() {
        p.waiting += piece.len();
        p.frames.push_back(Bytes::from(piece));
        if let Some(w) = p.waker.take() {
            w.wake();
        }
    }
    true
}

/// Marks a streamed answer finished however its writer ends (a panic too), so the caller never waits on a dead one.
struct Ends(std::sync::Arc<Line>);

impl Drop for Ends {
    fn drop(&mut self) {
        let mut p = self.0.pipe.lock().unwrap_or_else(|e| e.into_inner());
        p.ended = true;
        if let Some(w) = p.waker.take() {
            w.wake();
        }
    }
}

/// The queue between a streamed answer's writer and its connection.
#[derive(Default)]
struct Line {
    pipe: std::sync::Mutex<Pipe>,
    /// The connection took a piece, or went.
    room: std::sync::Condvar,
}

/// The frames waiting to go out on one events connection.
#[derive(Default)]
struct Pipe {
    frames: std::collections::VecDeque<Bytes>,
    /// Their size together.
    waiting: usize,
    waker: Option<std::task::Waker>,
    /// The window went (hyper dropped the body).
    gone: bool,
    /// The writer finished (a streamed answer, or events the brain closed).
    ended: bool,
}

/// A body sent as it is made: it ends when its writer does.
struct SseBody(std::sync::Arc<Line>);

impl hyper::body::Body for SseBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;
    fn poll_frame(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, Self::Error>>> {
        let mut p = self.0.pipe.lock().unwrap();
        match p.frames.pop_front() {
            Some(b) => {
                p.waiting -= b.len();
                self.0.room.notify_all();
                std::task::Poll::Ready(Some(Ok(hyper::body::Frame::data(b))))
            }
            None if p.ended => std::task::Poll::Ready(None),
            None => {
                p.waker = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        }
    }
}

impl Drop for SseBody {
    fn drop(&mut self) {
        self.0.pipe.lock().unwrap().gone = true;
        self.0.room.notify_all();
    }
}

/// Node's front gates (src/server.js): the Host, the x-bob header, no other website's page and no form's body.
fn gates(ctx: &Ctx, req: &Request<hyper::body::Incoming>, local: bool) -> Option<Response<Body>> {
    if local && !host_ok(ctx, req) {
        return Some(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" })));
    }
    let method = req.method().as_str();
    if method == "POST" && req.headers().get("x-bob").map(|v| v.as_bytes()) != Some(b"1") {
        return Some(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "missing header" })));
    }
    // Node's refuseForeign (src/guard.js): Origin is this address, not marked as another site, and a body a plain web
    // form can't send (JSON, plain bytes, audio or a picture: OK_TYPES).
    if method != "GET" && method != "HEAD" {
        let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let (origin, site, host) = (h("origin"), h("sec-fetch-site"), h("host"));
        let foreign = (!origin.is_empty() && origin != format!("http://{host}") && origin != format!("https://{host}"))
            || (!site.is_empty() && site != "same-origin" && site != "none");
        if foreign {
            return Some(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "refused (other website)" })));
        }
        if !ok_type(&h("content-type")) {
            return Some(json(StatusCode::UNSUPPORTED_MEDIA_TYPE, &serde_json::json!({ "error": "refused (content type)" })));
        }
    }
    None
}

/// Node's front gates (src/server.js), then the Rust handler. Only callers on this computer's own address reach here
/// (bob-core listens on 127.0.0.1), so Node's isLocal holds when the Host is right.
/// `local`: from this computer (its Host checked here); a request through the door (door.rs checked its Host, address
/// and passcode cookie) is not local, so routes that change this computer's settings refuse it.
/// `ends`: the caller's address and the one of this computer it came in on.
pub async fn rust_answer(ctx: &std::sync::Arc<Ctx>, r: &'static lightsmith_brain::Route, req: Request<hyper::body::Incoming>, local: bool, ends: (std::net::IpAddr, std::net::IpAddr)) -> Response<Body> {
    if let Some(no) = gates(ctx, &req, local) {
        return no;
    }
    let method = req.method().as_str().to_string();
    let mut call = lightsmith_brain::Call::get(&req.uri().to_string());
    call.path = req.uri().path().to_string();
    call.query = lightsmith_brain::parse_query(req.uri().query().unwrap_or(""));
    call.method = method;
    call.local = local;
    (call.from, call.at) = (ends.0.to_canonical().to_string(), ends.1.to_canonical().to_string());
    call.privacy_ok = req.headers().get("x-bob-privacy-ok").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    call.file_name = req.headers().get("x-file-name").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    call.content_type = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    call.origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    call.hook_key = req.headers().get("x-bob-hook").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if call.method == "POST" {
        let Ok(bytes) = req.into_body().collect().await.map(|b| b.to_bytes()) else {
            return json(StatusCode::BAD_REQUEST, &serde_json::json!({ "error": "bad body" }));
        };
        call.body = serde_json::from_slice(&bytes).ok();
        call.raw = bytes.to_vec();
    }
    let brain = ctx.brain.as_ref().expect("rust_route checked");
    brain.activity(&call.method, &call.path);
    if slow(&call.method, &call.path) || lightsmith_brain::may_wait(&call.path) {
        let c = ctx.clone();
        let done = tokio::task::spawn_blocking(move || (r.handle)(c.brain.as_ref().expect("rust_route checked"), &call)).await;
        return done.map(answer).unwrap_or_else(|_| json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "That stopped before it finished. The details are in the log." })));
    }
    answer((r.handle)(brain, &call))
}

/// A handler's answer as it goes out: JSON with send()'s headers, or raw bytes with their own type and headers.
/// Node packs text answers with gzip when the browser asks for it (pack-send.js); these go out unpacked, which every
/// browser takes the same.
pub fn answer(reply: lightsmith_brain::Reply) -> Response<Body> {
    let code = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let stream = reply.stream;
    let Some(raw) = reply.raw.map(|r| *r) else { return json(code, &reply.body) };
    let mut b = Response::builder().status(code).header(header::CONTENT_TYPE, raw.content_type.as_str());
    for (k, v) in &raw.headers {
        match (header::HeaderName::from_bytes(k.as_bytes()), header::HeaderValue::from_str(v)) {
            (Ok(k), Ok(v)) => b = b.header(k, v),
            _ => return json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "bad header" })),
        }
    }
    let body = match stream {
        Some(st) => {
            let pipe = std::sync::Arc::<Line>::default();
            let ends = Ends(pipe.clone());
            std::thread::spawn(move || st.run(&mut |piece| push(&ends.0, piece)));
            SseBody(pipe).map_err(|never| match never {}).boxed()
        }
        None => Full::new(Bytes::from(raw.bytes)).map_err(|never| match never {}).boxed(),
    };
    b.body(body).unwrap_or_else(|_| json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "bad header" })))
}

/// guard.js OK_TYPES: /^(application\/json|application\/octet-stream|audio\/[\w.+-]+|image\/[\w.+-]+)(\s*;.*)?$/i, on a
/// Content-Type already in lower case.
pub fn ok_type(ct: &str) -> bool {
    let sub = |rest: &str| -> Option<usize> {
        let n = rest.bytes().take_while(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(c)).count();
        (n > 0).then_some(n)
    };
    let end = if let Some(r) = ct.strip_prefix("application/json") {
        Some(ct.len() - r.len())
    } else if let Some(r) = ct.strip_prefix("application/octet-stream") {
        Some(ct.len() - r.len())
    } else if let Some(r) = ct.strip_prefix("audio/").or_else(|| ct.strip_prefix("image/")) {
        sub(r).map(|n| ct.len() - r.len() + n)
    } else {
        None
    };
    let Some(end) = end else { return false };
    let rest = &ct[end..];
    // JavaScript's \s, then ";" and anything (. stops at a line end).
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    rest.is_empty() || (rest.starts_with(';') && !rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

/// The brain's own rule (src/server.js localHosts): only pages on this computer's own address. A web page elsewhere
/// that points its name at 127.0.0.1 (DNS rebinding) is refused. Requests passed to the brain keep their Host, so the
/// brain checks those itself.
pub fn host_ok(ctx: &Ctx, req: &Request<hyper::body::Incoming>) -> bool {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let p = ctx.port;
    host == format!("127.0.0.1:{p}") || host == format!("localhost:{p}") || host == format!("[::1]:{p}")
}

/// Same headers as the brain's send() (src/server.js).
pub fn json(code: StatusCode, v: &serde_json::Value) -> Response<Body> {
    Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        .body(Full::new(Bytes::from(v.to_string())).map_err(|never| match never {}).boxed())
        .expect("fixed headers")
}

fn health(_: &Ctx, _: &Request<hyper::body::Incoming>) -> Response<Body> {
    json(StatusCode::OK, &serde_json::json!({ "ok": true, "core": VERSION }))
}

fn plugins(ctx: &Ctx, _: &Request<hyper::body::Incoming>) -> Response<Body> {
    json(StatusCode::OK, &crate::plugins::listing(ctx.home.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(plugins: bool) -> Ctx {
        Ctx { port: 7777, home: None, plugins, rust: vec![], brain: None }
    }

    #[test]
    fn routes_live_under_the_core_prefix_only() {
        for r in ROUTES {
            assert!(r.path.starts_with(PREFIX), "{} would shadow the brain", r.path);
        }
    }

    #[test]
    fn the_brain_never_uses_the_core_prefix() {
        // The brain's own source, when this crate sits in Bob's app/light folder (app/src/server.js). In the Lightsmith
        // repository the brain is not beside it, so there is nothing to check.
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let Ok(server) = std::fs::read_to_string(here.join("../../src/server.js")) else { return };
        assert!(!server.contains("/api/core"), "src/server.js now has an /api/core route: bob-core would shadow it");
    }

    #[test]
    fn a_raw_answer_goes_out_with_its_own_type_and_headers() {
        let r = answer(lightsmith_brain::Reply::bytes(200, "image/png", vec![0x89, b'P', b'N', b'G', 0, 255]).header("Cache-Control", "private, max-age=86400"));
        assert_eq!(r.status(), StatusCode::OK);
        let h = |n: &str| r.headers().get(n).map(|v| v.to_str().unwrap().to_string());
        assert_eq!(h("content-type").as_deref(), Some("image/png"));
        assert_eq!(h("cache-control").as_deref(), Some("private, max-age=86400"), "Node's extra replaces send()'s own");
        assert_eq!(h("x-content-type-options").as_deref(), Some("nosniff"));
        let body = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(r.into_body().collect()).unwrap().to_bytes();
        assert_eq!(&body[..], &[0x89, b'P', b'N', b'G', 0, 255]);
        let r = answer(lightsmith_brain::Reply::bytes_with_head(200, "text/csv; charset=utf-8", b"a".to_vec(), &[("content-disposition", "attachment; filename=\"x.csv\""), ("cache-control", "no-store")]));
        assert!(r.headers().get("x-content-type-options").is_none(), "a writeHead of its own has only its own headers");
        assert_eq!(r.headers().get("content-disposition").unwrap(), "attachment; filename=\"x.csv\"");
        let r = answer(lightsmith_brain::Reply::err(404, "not found"));
        assert_eq!(r.headers().get("content-type").unwrap(), "application/json");
    }

    #[test]
    fn a_streamed_answer_goes_out_in_pieces_and_ends_with_its_writer() {
        let run = |r| tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async { answer(r).into_body().collect().await }).unwrap().to_bytes();
        let r = lightsmith_brain::Reply::stream("text/event-stream", |write| {
            assert!(write(b"data: 1\n\n".to_vec()));
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(write(b"data: 2\n\n".to_vec()));
        });
        assert_eq!(answer(r.clone()).headers().get("content-type").unwrap(), "text/event-stream");
        let r = lightsmith_brain::Reply::stream("application/x-ndjson", |write| {
            write(b"{}\n".to_vec());
            write(b"[]\n".to_vec());
        });
        assert_eq!(&run(r)[..], b"{}\n[]\n");
        // Other statuses and headers go out as given; a slow caller holds the writer back.
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = sent.clone();
        let r = answer(lightsmith_brain::Reply::stream_with_head(206, "application/octet-stream", &[("content-length", "20971520")], move |write| {
            for _ in 0..20 {
                write(vec![7; 1 << 20]);
                n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }));
        assert_eq!((r.status(), r.headers().get("content-length").unwrap().to_str().unwrap()), (StatusCode::PARTIAL_CONTENT, "20971520"));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(sent.load(std::sync::atomic::Ordering::SeqCst) <= 6, "only a few MB wait for a slow caller");
        let all = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(r.into_body().collect()).unwrap().to_bytes();
        assert_eq!(all.len(), 20 << 20);
        // The caller went: the writer is told, and stops.
        let (tx, rx) = std::sync::mpsc::channel();
        let r = lightsmith_brain::Reply::stream("text/event-stream", move |write| {
            while write(b": ping\n\n".to_vec()) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = tx.send(());
        });
        drop(answer(r));
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the writer stopped");
    }

    #[test]
    fn content_types_pass_as_guard_js_lets_them() {
        for ok in ["application/json", "application/json; charset=utf-8", "application/json ;x", "application/octet-stream", "audio/webm", "audio/webm;codecs=opus", "image/png", "audio/x-wav", "image/svg+xml"] {
            assert!(ok_type(ok), "{ok}");
        }
        for bad in ["", "text/plain", "application/jsonx", "audio/", "audio/webm x", "multipart/form-data", "application/x-www-form-urlencoded", "image/png;\nx"] {
            assert!(!ok_type(bad), "{bad}");
        }
    }

    #[test]
    fn rows_are_found_only_when_on() {
        assert!(find(&ctx(false), "GET", "/api/core/health").is_some());
        assert!(find(&ctx(false), "POST", "/api/core/health").is_none());
        assert!(find(&ctx(false), "GET", "/api/core/health/x").is_none());
        assert!(find(&ctx(false), "GET", "/api/core/plugins").is_none(), "plugins are off unless BOB_CORE_PLUGINS=1");
        assert!(find(&ctx(true), "GET", "/api/core/plugins").is_some());
        assert!(find(&ctx(true), "GET", "/api/status").is_none());
    }
}
