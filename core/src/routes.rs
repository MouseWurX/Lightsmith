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

/// Node's front gates (src/server.js), then the Rust handler. Only callers on this computer's own address reach here
/// (bob-core listens on 127.0.0.1), so Node's isLocal holds when the Host is right.
pub async fn rust_answer(ctx: &Ctx, r: &lightsmith_brain::Route, req: Request<hyper::body::Incoming>) -> Response<Body> {
    if !host_ok(ctx, &req) {
        return json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" }));
    }
    let method = req.method().as_str().to_string();
    if method == "POST" && req.headers().get("x-bob").map(|v| v.as_bytes()) != Some(b"1") {
        return json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "missing header" }));
    }
    // Node's refuseForeign (src/guard.js): Origin is this address, not marked as another site, and a body a plain web
    // form can't send. The Rust routes take JSON only, so only JSON passes here.
    if method != "GET" && method != "HEAD" {
        let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let (origin, site, host) = (h("origin"), h("sec-fetch-site"), h("host"));
        let foreign = (!origin.is_empty() && origin != format!("http://{host}") && origin != format!("https://{host}"))
            || (!site.is_empty() && site != "same-origin" && site != "none");
        if foreign {
            return json(StatusCode::FORBIDDEN, &serde_json::json!({ "error": "refused (other website)" }));
        }
        let ct = h("content-type");
        if !(ct == "application/json" || ct.starts_with("application/json;") || ct.starts_with("application/json ")) {
            return json(StatusCode::UNSUPPORTED_MEDIA_TYPE, &serde_json::json!({ "error": "refused (content type)" }));
        }
    }
    let mut call = lightsmith_brain::Call::get(&req.uri().to_string());
    call.path = req.uri().path().to_string();
    call.query = lightsmith_brain::parse_query(req.uri().query().unwrap_or(""));
    call.method = method;
    call.privacy_ok = req.headers().get("x-bob-privacy-ok").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if call.method == "POST" {
        let Ok(bytes) = req.into_body().collect().await.map(|b| b.to_bytes()) else {
            return json(StatusCode::BAD_REQUEST, &serde_json::json!({ "error": "bad body" }));
        };
        call.body = serde_json::from_slice(&bytes).ok();
    }
    let brain = ctx.brain.as_ref().expect("rust_route checked");
    let reply = (r.handle)(brain, &call);
    if let (Some(f), Some(text)) = (&reply.file, reply.body.as_str()) {
        // A file (a chat saved as Markdown or JSON): its own type and headers, as Node's send(res, 200, body, type, extra).
        let mut b = Response::builder().status(StatusCode::from_u16(reply.status).unwrap_or(StatusCode::OK)).header(header::CONTENT_TYPE, f.content_type.as_str()).header(header::CACHE_CONTROL, "no-store").header("x-content-type-options", "nosniff");
        for (k, v) in &f.headers {
            b = b.header(k.as_str(), v.as_str());
        }
        if let Ok(resp) = b.body(Full::new(Bytes::from(text.to_string())).map_err(|never| match never {}).boxed()) {
            return resp;
        }
    }
    json(StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), &reply.body)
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
    fn rows_are_found_only_when_on() {
        assert!(find(&ctx(false), "GET", "/api/core/health").is_some());
        assert!(find(&ctx(false), "POST", "/api/core/health").is_none());
        assert!(find(&ctx(false), "GET", "/api/core/health/x").is_none());
        assert!(find(&ctx(false), "GET", "/api/core/plugins").is_none(), "plugins are off unless BOB_CORE_PLUGINS=1");
        assert!(find(&ctx(true), "GET", "/api/core/plugins").is_some());
        assert!(find(&ctx(true), "GET", "/api/status").is_none());
    }
}
