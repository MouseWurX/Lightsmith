// Passing a request to the brain and its answer back, streamed both ways: each body goes through frame by frame as it
// arrives (an upload starts reaching the brain at once, Server-Sent Events reach the page event by event, a big
// download never sits whole in memory). Headers go through as they are, Host and x-bob included, so the brain's own
// checks (its address, the x-bob header, Origin) see exactly what the page sent. Only the hop-by-hop headers of
// RFC 9110 7.6.1 stay on their own hop.
//
// Each page connection gets its own brain connection, opened at its first request and kept while both stay open, so
// a request costs no new connection. An upgrade (101) gets a fresh brain connection and both sides are then joined as
// raw pipes. The brain has no upgrades today (src/server.js has no 'upgrade' handler); this keeps one working if it
// gets one.

use crate::Body;
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::body::Incoming;
use hyper::client::conn::http1::SendRequest;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode, Version};
use hyper_util::rt::TokioIo;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

/// Node closes a quiet kept-alive connection after 5 s (server.keepAliveTimeout); one quiet for longer than this is
/// replaced before use instead of racing that close.
const IDLE_MAX: Duration = Duration::from_millis(4000);

/// The kept brain connection and when it was last used.
type Kept = Option<(SendRequest<Body>, Instant)>;

/// One page connection's link to the brain.
#[derive(Clone)]
pub struct BrainLink {
    brain: SocketAddr,
    slot: Arc<Mutex<Kept>>,
    /// (front port, brain port) when the brain listens on a port of its own behind us (--brain-sees-own-port).
    ports: Option<(u16, u16)>,
}

impl BrainLink {
    pub fn new(brain: SocketAddr) -> Self {
        BrainLink { brain, slot: Arc::new(Mutex::new(None)), ports: None }
    }

    /// The brain behind us has its own port and trusts only its own address as "this computer" (src/server.js
    /// localHosts, and guard.js for Origin). A Host or Origin naming this computer at the front port is passed on
    /// naming the brain's port instead, and a Location back the other way. Nothing else changes: any other Host or
    /// Origin goes on as it came, so the brain refuses exactly what it refused before.
    pub fn with_own_port(mut self, front: u16) -> Self {
        self.ports = Some((front, self.brain.port()));
        self
    }

    async fn open(&self, upgrades: bool) -> std::io::Result<SendRequest<Body>> {
        let stream = TcpStream::connect(self.brain).await?;
        let _ = stream.set_nodelay(true); // never hold a small write back (Nagle plus delayed ACK costs 40 ms)
        let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(std::io::Error::other)?;
        if upgrades {
            tokio::spawn(conn.with_upgrades());
        } else {
            tokio::spawn(conn);
        }
        Ok(sender)
    }

    /// The kept connection if it's still good, else a new one. `reused` says which.
    async fn sender(&self) -> std::io::Result<(SendRequest<Body>, bool)> {
        let kept = self.slot.lock().unwrap().take();
        if let Some((mut s, used)) = kept {
            if used.elapsed() < IDLE_MAX && s.ready().await.is_ok() {
                return Ok((s, true));
            }
        }
        Ok((self.open(false).await?, false))
    }

    fn keep(&self, s: SendRequest<Body>) {
        *self.slot.lock().unwrap() = Some((s, Instant::now()));
    }

    pub async fn forward(&self, mut req: Request<Incoming>) -> Response<Body> {
        let upgrade = wants_upgrade(req.headers());
        // A request with no body can be sent again if a kept connection turns out to be closing.
        let bodyless = !req.headers().contains_key(header::CONTENT_LENGTH) && !req.headers().contains_key(header::TRANSFER_ENCODING)
            || req.headers().get(header::CONTENT_LENGTH).is_some_and(|v| v == "0");
        let page_upgrade = upgrade.then(|| hyper::upgrade::on(&mut req));
        let (mut parts, body) = req.into_parts();
        strip_hop_by_hop(&mut parts.headers, upgrade);
        parts.version = Version::HTTP_11;
        if let Some((front, brain)) = self.ports {
            swap_port(&mut parts.headers, header::HOST, front, brain, "");
            swap_port(&mut parts.headers, header::ORIGIN, front, brain, "http://");
            swap_port(&mut parts.headers, header::REFERER, front, brain, "http://");
        }

        if let Some(page_upgrade) = page_upgrade {
            let mut s = match self.open(true).await {
                Ok(s) => s,
                Err(e) => return brain_down(&e),
            };
            let mut res = match s.send_request(Request::from_parts(parts, body.boxed())).await {
                Ok(r) => r,
                Err(e) => return brain_down(&e),
            };
            if res.status() == StatusCode::SWITCHING_PROTOCOLS {
                let brain_upgrade = hyper::upgrade::on(&mut res);
                tokio::spawn(async move {
                    if let (Ok(a), Ok(b)) = (page_upgrade.await, brain_upgrade.await) {
                        let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(a), &mut TokioIo::new(b)).await;
                    }
                });
            }
            return answer_as(res, true, self.ports);
        }

        let again = bodyless.then(|| (parts.method.clone(), parts.uri.clone(), parts.headers.clone()));
        let (mut s, reused) = match self.sender().await {
            Ok(x) => x,
            Err(e) => return brain_down(&e),
        };
        let first = if bodyless { empty() } else { body.boxed() };
        match s.send_request(Request::from_parts(parts, first)).await {
            Ok(res) => {
                self.keep(s);
                answer_as(res, false, self.ports)
            }
            Err(e) => {
                let Some((method, uri, headers)) = again.filter(|_| reused) else { return brain_down(&e) };
                let mut s = match self.open(false).await {
                    Ok(s) => s,
                    Err(e) => return brain_down(&e),
                };
                let mut r = Request::new(empty());
                *r.method_mut() = method;
                *r.uri_mut() = uri;
                *r.headers_mut() = headers;
                match s.send_request(r).await {
                    Ok(res) => {
                        self.keep(s);
                        answer_as(res, false, self.ports)
                    }
                    Err(e) => brain_down(&e),
                }
            }
        }
    }
}

fn answer(res: Response<Incoming>, upgrade: bool) -> Response<Body> {
    answer_as(res, upgrade, None)
}

fn answer_as(res: Response<Incoming>, upgrade: bool, ports: Option<(u16, u16)>) -> Response<Body> {
    let (mut parts, body) = res.into_parts();
    if let Some((front, brain)) = ports {
        swap_port(&mut parts.headers, header::LOCATION, brain, front, "http://");
    }
    strip_hop_by_hop(&mut parts.headers, upgrade && parts.status == StatusCode::SWITCHING_PROTOCOLS);
    Response::from_parts(parts, body.boxed())
}

/// Replaces this computer's own address at port `from` with the same address at port `to`, at the start of the header
/// value (after `scheme`, when given). Only 127.0.0.1, localhost and [::1] count.
pub fn swap_port(h: &mut HeaderMap, name: HeaderName, from: u16, to: u16, scheme: &str) {
    let Some(v) = h.get(&name).and_then(|v| v.to_str().ok()) else { return };
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        let old = format!("{scheme}{host}:{from}");
        let lower = v.to_ascii_lowercase();
        let rest = if scheme.is_empty() { (lower == old).then_some("") } else { lower.strip_prefix(&old).filter(|r| r.is_empty() || r.starts_with('/')).map(|_| &v[old.len()..]) };
        if let Some(rest) = rest {
            if let Ok(nv) = HeaderValue::from_str(&format!("{scheme}{host}:{to}{rest}")) {
                h.insert(name, nv);
            }
            return;
        }
    }
}

fn brain_down(e: &dyn std::fmt::Display) -> Response<Body> {
    eprintln!("bob-core: the brain didn't answer ({e})");
    crate::routes::json(StatusCode::BAD_GATEWAY, &serde_json::json!({ "error": "Bob's brain isn't answering yet." }))
}

pub fn wants_upgrade(h: &HeaderMap) -> bool {
    h.contains_key(header::UPGRADE) && connection_tokens(h).any(|t| t.eq_ignore_ascii_case("upgrade"))
}

fn connection_tokens(h: &HeaderMap) -> impl Iterator<Item = &str> {
    h.get_all(header::CONNECTION).iter().filter_map(|v| v.to_str().ok()).flat_map(|s| s.split(',')).map(str::trim).filter(|t| !t.is_empty())
}

/// Removes the headers that belong to one connection only. hyper sets framing (Content-Length or chunked) itself
/// from the body it's given. For an upgrade, Connection: upgrade and Upgrade go on.
pub fn strip_hop_by_hop(h: &mut HeaderMap, upgrade: bool) {
    let named: Vec<HeaderName> = connection_tokens(h).filter_map(|t| HeaderName::from_bytes(t.as_bytes()).ok()).collect();
    for n in named {
        if !(upgrade && n == header::UPGRADE) {
            h.remove(n);
        }
    }
    // Expect: 100-continue is answered on the page's side (hyper sends 100 when the body is first read).
    for n in ["connection", "keep-alive", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade", "expect"] {
        if !(upgrade && n == "upgrade") {
            h.remove(n);
        }
    }
    if upgrade {
        h.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    }
}

fn empty() -> Body {
    Empty::<Bytes>::new().map_err(|never| match never {}).boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn hop_by_hop_headers_stay_behind_and_the_rest_go_on() {
        let mut h = map(&[("host", "127.0.0.1:7777"), ("x-bob", "1"), ("connection", "keep-alive, x-secret"), ("x-secret", "a"),
                          ("keep-alive", "timeout=5"), ("transfer-encoding", "chunked"), ("te", "trailers"), ("content-type", "application/json"),
                          ("cookie", "bob_auth=x"), ("origin", "http://127.0.0.1:7777")]);
        strip_hop_by_hop(&mut h, false);
        let left: Vec<&str> = h.keys().map(|k| k.as_str()).collect();
        assert_eq!(left, vec!["host", "x-bob", "content-type", "cookie", "origin"]);
    }

    #[test]
    fn only_this_computers_address_at_the_front_port_is_swapped() {
        let mut h = map(&[("host", "127.0.0.1:7777"), ("origin", "http://localhost:7777"), ("referer", "http://[::1]:7777/chat?x=1")]);
        swap_port(&mut h, header::HOST, 7777, 7778, "");
        swap_port(&mut h, header::ORIGIN, 7777, 7778, "http://");
        swap_port(&mut h, header::REFERER, 7777, 7778, "http://");
        assert_eq!(h["host"], "127.0.0.1:7778");
        assert_eq!(h["origin"], "http://localhost:7778");
        assert_eq!(h["referer"], "http://[::1]:7778/chat?x=1");
        for (k, v) in [("host", "evil.example:7777"), ("host", "127.0.0.1:77770"), ("origin", "http://127.0.0.1:77771"), ("origin", "http://127.0.0.1:7777.evil.example"), ("origin", "https://127.0.0.1:7777")] {
            let mut h = map(&[(k, v)]);
            let name = HeaderName::from_static(if k == "host" { "host" } else { "origin" });
            swap_port(&mut h, name, 7777, 7778, if k == "host" { "" } else { "http://" });
            assert_eq!(h[k], v, "{k}: {v} is not this computer at the front port");
        }
    }

    #[test]
    fn an_upgrade_keeps_its_two_headers() {
        let mut h = map(&[("connection", "Upgrade"), ("upgrade", "websocket"), ("sec-websocket-key", "k")]);
        assert!(wants_upgrade(&h));
        strip_hop_by_hop(&mut h, true);
        assert_eq!(h["upgrade"], "websocket");
        assert_eq!(h["connection"], "upgrade");
        assert_eq!(h["sec-websocket-key"], "k");
        assert!(!wants_upgrade(&map(&[("upgrade", "websocket")])), "Upgrade without Connection: upgrade is not one");
    }
}
