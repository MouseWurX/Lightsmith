// The route table: the paths bob-core answers itself. Everything else goes to the brain untouched (proxy.rs).
//
// Moving a piece of Bob to Rust means adding a row here, behind its own switch (`on`), off by default, with a twin
// test showing the Rust answer equals the Node one; the Node route stays until the switch has been on for everyone.
// Rows live under /api/core/ only, a prefix the brain never uses (a test reads src/server.js to keep it that way), so a
// row can't shadow a brain route by accident. A row that takes over a brain route later must say so on purpose.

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
        Ctx { port: 7777, home: None, plugins }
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
