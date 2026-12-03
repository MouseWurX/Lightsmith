// The route table: the paths bob-core answers itself. Everything else goes to the brain untouched (proxy.rs).
//
// Moving a piece of Bob to Rust means adding a row here, behind its own switch (`on`), off by default, with a twin
// test showing the Rust answer equals the Node one; the Node route stays until the switch has been on for everyone.
// Rows live under /api/core/ only, a prefix the brain never uses (a test reads src/server.js to keep it that way), so a
// row can't shadow a brain route by accident. A row that takes over a brain route later must say so on purpose.
//
// Taking over on purpose: the Rust brain (lightsmith-brain) answers the route groups named in --rust, each ported
// with a parity test against Node (brain/tests/parity.rs). Off by default. It answers only while the home has no
// passcode lock and no people's profiles (Brain::may_answer): those doors stay Node's until the lock is ported.

use crate::Body;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{header, Request, Response, StatusCode};
use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PREFIX: &str = "/api/core/";
/// The Rust brain's groups whose routes may wait on another Bob over the network.
const TALKS: &[&str] = &["bob-net-talk", "bob-net-door", "bob-net-net"];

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

/// Whether GET /api/events is the Rust agent's (its group is on and the brain may answer now).
pub fn events_route(ctx: &Ctx, method: &str, path: &str) -> bool {
    method == "GET" && path == "/api/events" && ctx.rust.iter().any(|g| g == "agent") && ctx.brain.as_ref().is_some_and(|b| b.may_answer())
}

/// GET /api/events (src/server.js) from the Rust agent: Server-Sent Events, one frame per event as it happens, Bob's
/// state and the waiting cards first, the beat after 20 seconds of quiet. A thread of the brain's writes the frames;
/// when the window goes, the body is dropped, the thread sees it and stops, and the bus forgets the listener.
pub fn events(ctx: &Ctx, req: &Request<hyper::body::Incoming>) -> Response<Body> {
    if !host_ok(ctx, req) {
        return json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" }));
    }
    let brain = ctx.brain.as_ref().expect("events_route checked");
    let (first, rx) = brain.desk().events();
    let pipe = std::sync::Arc::new(std::sync::Mutex::new(Pipe::default()));
    let writer = pipe.clone();
    std::thread::spawn(move || {
        let mut write = |frame: String| {
            let mut p = writer.lock().unwrap();
            if p.gone {
                return false;
            }
            if !frame.is_empty() {
                p.frames.push_back(Bytes::from(frame));
                if let Some(w) = p.waker.take() {
                    w.wake();
                }
            }
            true
        };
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

/// The frames waiting to go out on one events connection.
#[derive(Default)]
struct Pipe {
    frames: std::collections::VecDeque<Bytes>,
    waker: Option<std::task::Waker>,
    /// The window went (hyper dropped the body).
    gone: bool,
}

/// An events body that never ends by itself.
struct SseBody(std::sync::Arc<std::sync::Mutex<Pipe>>);

impl hyper::body::Body for SseBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;
    fn poll_frame(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, Self::Error>>> {
        let mut p = self.0.lock().unwrap();
        match p.frames.pop_front() {
            Some(b) => std::task::Poll::Ready(Some(Ok(hyper::body::Frame::data(b)))),
            None => {
                p.waker = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        }
    }
}

impl Drop for SseBody {
    fn drop(&mut self) {
        self.0.lock().unwrap().gone = true;
    }
}

/// Node's refuseForeign (src/guard.js), its first half: the request names another site as its origin.
fn foreign(req: &Request<hyper::body::Incoming>) -> bool {
    let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let (origin, site, host) = (h("origin"), h("sec-fetch-site"), h("host"));
    (!origin.is_empty() && origin != format!("http://{host}") && origin != format!("https://{host}")) || (!site.is_empty() && site != "same-origin" && site != "none")
}

/// What Node's door (src/server.js, before any route) makes of this request: lightsmith_brain::door::see on its Host,
/// socket address and Cookie.
pub fn door_of(ctx: &Ctx, req: &Request<hyper::body::Incoming>, peer: &str) -> lightsmith_brain::door::Seen {
    // This computer's own Host is checked against the port bob-core listens on (it is the front door, whatever port
    // config.json names).
    if host_ok(ctx, req) && matches!(peer, "127.0.0.1" | "::1" | "::ffff:127.0.0.1") {
        return lightsmith_brain::door::Seen { local: true, ..Default::default() };
    }
    let Some(brain) = ctx.brain.as_ref() else { return Default::default() };
    let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let seen = lightsmith_brain::door::see(brain, &h("host"), peer, &h("cookie"));
    lightsmith_brain::door::Seen { local: false, ..seen }
}

/// What to do with a Rust route's request: answer it here, or hand it to Node (a call through the door that hasn't
/// signed in gets Node's login page).
pub enum Gate {
    Answer(Response<Body>),
    ToNode(Request<hyper::body::Incoming>),
}

/// Node's front gates (src/server.js), then the Rust handler. `peer` is the socket's address. A call from this
/// computer (Host and socket on its own address) is Node's isLocal; one through the open door is isRemote, and reaches
/// a Rust route only signed in, except the pairing door (/api/pair/*), which Node answers before the cookie check.
pub async fn rust_answer(ctx: &Ctx, r: &lightsmith_brain::Route, req: Request<hyper::body::Incoming>, peer: &str) -> Gate {
    let seen = door_of(ctx, &req, peer);
    if !seen.local && !seen.remote {
        return Gate::Answer(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" })));
    }
    let method = req.method().as_str().to_string();
    let x_bob = req.headers().get("x-bob").map(|v| v.as_bytes()) == Some(b"1");
    let pair_door = seen.remote && req.uri().path().starts_with("/api/pair/");
    if seen.remote && !seen.signed_in && !pair_door {
        return Gate::ToNode(req);
    }
    let is_foreign = method != "GET" && method != "HEAD" && foreign(&req);
    if !pair_door {
        if method == "POST" && !x_bob {
            return Gate::Answer(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "missing header" })));
        }
        // Node's refuseForeign (src/guard.js): Origin is this address, not marked as another site, and a body a plain
        // web form can't send (JSON, plain bytes, audio or a picture: OK_TYPES).
        if method != "GET" && method != "HEAD" {
            if is_foreign {
                return Gate::Answer(json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "refused (other website)" })));
            }
            let ct = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
            if !ok_type(&ct) {
                return Gate::Answer(json(StatusCode::UNSUPPORTED_MEDIA_TYPE, &serde_json::json!({ "error": "refused (content type)" })));
            }
        }
    }
    let mut call = lightsmith_brain::Call::get(&req.uri().to_string());
    call.path = req.uri().path().to_string();
    call.query = lightsmith_brain::parse_query(req.uri().query().unwrap_or(""));
    call.method = method;
    call.local = seen.local;
    call.remote = seen.remote;
    call.peer = peer.to_string();
    call.x_bob = x_bob;
    // The pairing door's refuseForeign also refuses a body a web form can send.
    call.foreign = is_foreign || (pair_door && call.method != "GET" && call.method != "HEAD" && !ok_type(&req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase()));
    call.privacy_ok = req.headers().get("x-bob-privacy-ok").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    call.content_type = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if call.method == "POST" {
        let Ok(bytes) = req.into_body().collect().await.map(|b| b.to_bytes()) else {
            return Gate::Answer(json(StatusCode::BAD_REQUEST, &serde_json::json!({ "error": "bad body" })));
        };
        call.body = serde_json::from_slice(&bytes).ok();
        call.raw = bytes.to_vec();
    }
    let brain = ctx.brain.as_ref().expect("rust_route checked");
    brain.activity(&call.method, &call.path);
    // A route that asks another Bob waits on him (a hello, a pairing, a carried chat): it runs on a thread of its own,
    // so the front door's one thread keeps answering everyone else meanwhile.
    if TALKS.contains(&r.group) {
        let (twin, handle) = (brain.twin(), r.handle);
        return Gate::Answer(match tokio::task::spawn_blocking(move || handle(&twin, &call)).await {
            Ok(reply) => answer(reply),
            Err(_) => json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "the route stopped" })),
        });
    }
    let reply = (r.handle)(brain, &call);
    Gate::Answer(answer(reply))
}

/// A handler's answer as it goes out: JSON with send()'s headers, or raw bytes with their own type and headers.
/// Node packs text answers with gzip when the browser asks for it (pack-send.js); these go out unpacked, which every
/// browser takes the same.
pub fn answer(reply: lightsmith_brain::Reply) -> Response<Body> {
    let code = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let Some(raw) = reply.raw.map(|r| *r) else { return json(code, &reply.body) };
    let mut b = Response::builder().status(code).header(header::CONTENT_TYPE, raw.content_type.as_str());
    for (k, v) in &raw.headers {
        match (header::HeaderName::from_bytes(k.as_bytes()), header::HeaderValue::from_str(v)) {
            (Ok(k), Ok(v)) => b = b.header(k, v),
            _ => return json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "bad header" })),
        }
    }
    b.body(Full::new(Bytes::from(raw.bytes)).map_err(|never| match never {}).boxed()).unwrap_or_else(|_| json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({ "error": "bad header" })))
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
