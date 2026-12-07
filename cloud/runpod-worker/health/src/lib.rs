//! RunPod's health check for a Lamplight serverless worker.
//!
//! RunPod's load balancer asks each worker's health port (`PORT_HEALTH`, path `/ping`) and reads the status: 200 is
//! ready, 204 is still starting, anything else is unhealthy and the worker leaves the pool. Lamplight's
//! `llama-server` answers its own `/health` with 503 while the model loads, which RunPod would read as unhealthy.
//! This small program sits on the health port and translates: it asks Lamplight's `/health` on this machine and
//! answers RunPod in RunPod's terms. It talks only to 127.0.0.1 and sends nothing anywhere else.
//!
//! Lamplight releases with patch 0303 answer 204 themselves when LAMPLIGHT_HEALTH_LOADING=204 is set; then RunPod
//! can ask llama-server directly (HEALTH_CHECK_PATH=/health, PORT_HEALTH=PORT) and start.sh skips this program.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

/// How long the engine may take to connect and answer its own health check before this counts it as not ready.
pub const ENGINE_WAIT: Duration = Duration::from_secs(5);

/// What the engine's `/health` said, as RunPod should hear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Lamplight answers 200: the model is in and it takes requests.
    Ready,
    /// Lamplight is not listening yet, or answers 503 (loading the model).
    Loading,
    /// Lamplight answered something else: RunPod should take this worker out of the pool.
    Broken,
}

impl State {
    /// The status RunPod reads.
    pub fn status(self) -> u16 {
        match self {
            State::Ready => 200,
            State::Loading => 204,
            State::Broken => 503,
        }
    }
}

/// Reads the engine's answer status from the first line of its reply ("HTTP/1.1 503 Service Unavailable").
pub fn state_of(first_line: &str) -> State {
    match first_line.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()) {
        Some(200) => State::Ready,
        // 503: Lamplight 48 and older while loading; 204: newer Lamplight with LAMPLIGHT_HEALTH_LOADING=204 (patch 0303).
        Some(503) | Some(204) => State::Loading,
        _ => State::Broken,
    }
}

/// Asks the engine on this machine for its health. A refused or slow connection means it is still starting.
pub fn ask_engine(engine: SocketAddr) -> State {
    let Ok(mut s) = TcpStream::connect_timeout(&engine, ENGINE_WAIT) else { return State::Loading };
    let _ = s.set_read_timeout(Some(ENGINE_WAIT));
    let _ = s.set_write_timeout(Some(ENGINE_WAIT));
    if s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").is_err() {
        return State::Loading;
    }
    let mut buf = [0u8; 256];
    let mut got = Vec::new();
    while !got.contains(&b'\n') && got.len() < 4096 {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    if got.is_empty() {
        return State::Loading;
    }
    let text = String::from_utf8_lossy(&got);
    state_of(text.lines().next().unwrap_or(""))
}

/// The reply RunPod gets for this state and request path. Only `path` is answered; anything else is 404.
pub fn reply(path_asked: &str, path: &str, state: impl FnOnce() -> State) -> Vec<u8> {
    let (status, body) = if path_asked.split('?').next() == Some(path) {
        let st = state();
        (st.status(), match st { State::Ready => "{\"status\":\"healthy\"}", State::Loading => "", State::Broken => "{\"status\":\"unhealthy\"}" })
    } else {
        (404, "")
    };
    let word = match status { 200 => "OK", 204 => "No Content", 404 => "Not Found", _ => "Service Unavailable" };
    let mut out = format!("HTTP/1.1 {status} {word}\r\nConnection: close\r\n");
    if status != 204 {
        out.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
    }
    out.push_str("\r\n");
    out.push_str(body);
    out.into_bytes()
}

/// Answers one health request.
pub fn serve_one(mut c: TcpStream, path: &str, engine: SocketAddr) {
    let _ = c.set_read_timeout(Some(ENGINE_WAIT));
    let mut buf = [0u8; 2048];
    let n = c.read(&mut buf).unwrap_or(0);
    let line = String::from_utf8_lossy(&buf[..n]);
    let asked = line.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("");
    let _ = c.write_all(&reply(asked, path, || ask_engine(engine)));
}

/// Serves health requests until the process ends.
pub fn serve(listener: TcpListener, path: String, engine: SocketAddr) {
    for c in listener.incoming().flatten() {
        let p = path.clone();
        std::thread::spawn(move || serve_one(c, &p, engine));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in engine on this machine that answers every request with `status_line`.
    fn engine(status_line: &'static str) -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut b = [0u8; 512];
                let _ = c.read(&mut b);
                let _ = c.write_all(format!("{status_line}\r\nContent-Length: 0\r\n\r\n").as_bytes());
            }
        });
        a
    }

    #[test]
    fn engine_answers_become_runpods() {
        assert_eq!(state_of("HTTP/1.1 200 OK"), State::Ready);
        assert_eq!(state_of("HTTP/1.1 503 Service Unavailable"), State::Loading);
        assert_eq!(state_of("HTTP/1.1 204 No Content"), State::Loading);
        assert_eq!(state_of("HTTP/1.1 500 Internal Server Error"), State::Broken);
        assert_eq!(state_of("garbage"), State::Broken);
        assert_eq!((State::Ready.status(), State::Loading.status(), State::Broken.status()), (200, 204, 503));
    }

    #[test]
    fn asks_the_engine_on_this_machine() {
        assert_eq!(ask_engine(engine("HTTP/1.1 200 OK")), State::Ready);
        assert_eq!(ask_engine(engine("HTTP/1.1 503 Service Unavailable")), State::Loading);
        assert_eq!(ask_engine(engine("HTTP/1.1 404 Not Found")), State::Broken);
        // Nothing listening yet: still starting.
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(ask_engine(free), State::Loading);
    }

    #[test]
    fn only_the_health_path_is_answered() {
        let r = String::from_utf8(reply("/ping", "/ping", || State::Loading)).unwrap();
        assert!(r.starts_with("HTTP/1.1 204 No Content\r\n") && !r.contains("Content-Length"), "{r}");
        let r = String::from_utf8(reply("/ping?x=1", "/ping", || State::Ready)).unwrap();
        assert!(r.starts_with("HTTP/1.1 200 OK\r\n") && r.ends_with("{\"status\":\"healthy\"}"), "{r}");
        let r = String::from_utf8(reply("/v1/chat/completions", "/ping", || panic!("the engine is not asked"))).unwrap();
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");
    }

    #[test]
    fn serves_runpods_check_end_to_end() {
        let eng = engine("HTTP/1.1 503 Service Unavailable");
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        std::thread::spawn(move || serve(l, "/ping".into(), eng));
        let mut c = TcpStream::connect(a).unwrap();
        c.write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 204"), "{out}");
    }
}
