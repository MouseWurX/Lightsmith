//! The game's telemetry stream: gRPC (`GameTelemetryService/TelemetryStream`) over plain HTTP/2 on this computer.
//!
//! gRPC adds little to HTTP/2: a POST to the method's path with `content-type: application/grpc`, a body of messages
//! each led by 5 bytes (a compressed flag and a big-endian length), and the outcome in `grpc-status` trailers. We send
//! one empty request message and read messages until the game stops or we are told to stop.
//!
//! Since game 5.0 every call carries the telemetry passphrase in an `authorization: Bearer <passphrase>` header (Cloud
//! Imperium's Star Citizen SDK, docs/telemetry-service.md). Without it the game answers UNAUTHENTICATED.
//!
//! Connecting has a time limit; the stream itself has none (a quiet game is not a lost game). Stopping is checked
//! between reads, a few times a second.
use bytes::Bytes;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PATH: &str = "/sc.game.telemetry.v1.GameTelemetryService/TelemetryStream";
const CONNECT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(250);
/// Largest message taken; a real one is well under 4 KB.
const MAX_MESSAGE: usize = 1024 * 1024;

/// A gRPC request to the game at `addr` for `path`, with the passphrase when there is one.
pub fn request(addr: &str, path: &str, pass: Option<&str>) -> Result<http::Request<()>, String> {
    let mut b = http::Request::builder().method("POST").uri(format!("http://{addr}{path}"))
        .header("content-type", "application/grpc").header("te", "trailers").header("user-agent", "lightsmith-tacco");
    if let Some(p) = pass.map(str::trim).filter(|p| !p.is_empty()) {
        let v = http::HeaderValue::from_str(&format!("Bearer {p}")).map_err(|_| "the telemetry passphrase has characters the game can't take".to_string())?;
        b = b.header("authorization", v);
    }
    b.body(()).map_err(|e| e.to_string())
}

/// What a gRPC status the game answered with means, for the page. Shared with game actions.
pub fn status_words(code: &str, msg: &str) -> String {
    match code {
        "16" => "the game refused the telemetry passphrase. If you set one in the game (Options, Comms, FOIP, VR & Head Tracking, Game Telemetry Passphrase), paste it into Passphrase on this page".into(),
        "8" => "the game turned away too many wrong passphrases and is waiting a moment".into(),
        "14" => "the game has no telemetry passphrase yet; restart the game once with telemetry on".into(),
        "12" => "this game version doesn't offer the telemetry stream".into(),
        c if msg.is_empty() => format!("the game ended the stream (gRPC status {c})"),
        c => format!("the game ended the stream (gRPC status {c}: {msg})"),
    }
}

/// Splits a gRPC body into its messages, however the bytes arrive.
#[derive(Default)]
pub struct Framer { buf: Vec<u8> }

impl Framer {
    pub fn push(&mut self, b: &[u8]) { self.buf.extend_from_slice(b); }

    /// The next whole message, None while one is still arriving.
    pub fn next_message(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.buf.len() < 5 {
            return Ok(None);
        }
        if self.buf[0] != 0 {
            return Err("the game sent a compressed message, which this version can't read".into());
        }
        let n = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
        if n > MAX_MESSAGE {
            return Err("the game sent a message larger than 1 MB".into());
        }
        if self.buf.len() < 5 + n {
            return Ok(None);
        }
        let m = self.buf[5..5 + n].to_vec();
        self.buf.drain(..5 + n);
        Ok(Some(m))
    }
}

/// How a stream ended, when it wasn't an error.
#[derive(Debug, PartialEq)]
pub enum End {
    /// We were told to stop.
    Stopped,
    /// The game closed the stream (it is quitting, or a new session began).
    Closed,
}

/// Reads the stream at `addr` ("127.0.0.1:2942"), sending `pass` when there is one. `connected` is called once the game answers; `on_message` gets
/// each message and returns false to stop.
pub fn stream(addr: &str, pass: Option<&str>, stop: &AtomicBool, connected: &mut dyn FnMut(), on_message: &mut dyn FnMut(&[u8]) -> bool) -> Result<End, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build()
        .map_err(|e| format!("couldn't start the reader ({e})"))?;
    rt.block_on(async {
        let tcp = match tokio::time::timeout(CONNECT, tokio::net::TcpStream::connect(addr)).await {
            Err(_) => return Err(format!("the game didn't answer on {addr}")),
            Ok(Err(e)) => return Err(format!("the game isn't listening on {addr} ({e})")),
            Ok(Ok(t)) => t,
        };
        let _ = tcp.set_nodelay(true);
        let (client, conn) = tokio::time::timeout(CONNECT, h2::client::handshake(tcp)).await
            .map_err(|_| "the game didn't finish connecting".to_string())?
            .map_err(|e| format!("couldn't connect to the game ({e})"))?;
        let driver = tokio::spawn(async move { let _ = conn.await; });
        let r = read(addr, pass, client, stop, connected, on_message).await;
        driver.abort();
        r
    })
}

async fn read(addr: &str, pass: Option<&str>, client: h2::client::SendRequest<Bytes>, stop: &AtomicBool, connected: &mut dyn FnMut(), on_message: &mut dyn FnMut(&[u8]) -> bool) -> Result<End, String> {
    let req = request(addr, PATH, pass)?;
    let mut client = client.ready().await.map_err(|e| format!("the game refused the stream ({e})"))?;
    let (resp, mut send) = client.send_request(req, false).map_err(|e| format!("the game refused the stream ({e})"))?;
    send.send_data(Bytes::from_static(&[0, 0, 0, 0, 0]), true).map_err(|e| format!("the game refused the stream ({e})"))?;
    let resp = tokio::time::timeout(CONNECT, resp).await.map_err(|_| "the game didn't answer the stream request".to_string())?
        .map_err(|e| format!("the game refused the stream ({e})"))?;
    if resp.status() != http::StatusCode::OK {
        return Err(format!("the game answered {}", resp.status()));
    }
    if let Some(s) = grpc_error(resp.headers()) {
        return Err(s);
    }
    connected();
    let mut body = resp.into_body();
    let mut framer = Framer::default();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(End::Stopped);
        }
        match tokio::time::timeout(POLL, body.data()).await {
            Err(_) => continue,
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(format!("the stream broke ({e})")),
            Ok(Some(Ok(chunk))) => {
                let _ = body.flow_control().release_capacity(chunk.len());
                framer.push(&chunk);
                while let Some(m) = framer.next_message()? {
                    if !on_message(&m) {
                        return Ok(End::Stopped);
                    }
                }
            }
        }
    }
    match tokio::time::timeout(CONNECT, body.trailers()).await {
        Ok(Ok(Some(t))) => match grpc_error(&t) { Some(e) => Err(e), None => Ok(End::Closed) },
        _ => Ok(End::Closed),
    }
}

/// A gRPC failure named in headers or trailers.
fn grpc_error(h: &http::HeaderMap) -> Option<String> {
    let code = h.get("grpc-status")?.to_str().ok()?.trim().to_string();
    if code == "0" {
        return None;
    }
    let msg = h.get("grpc-message").and_then(|m| m.to_str().ok()).unwrap_or("");
    Some(status_words(&code, msg))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn framed(m: &[u8]) -> Vec<u8> {
        let mut b = vec![0];
        b.extend_from_slice(&(m.len() as u32).to_be_bytes());
        b.extend_from_slice(m);
        b
    }

    #[test]
    fn messages_come_out_whole_however_the_bytes_arrive() {
        let mut all = framed(b"one");
        all.extend(framed(b""));
        all.extend(framed(b"three"));
        let mut f = Framer::default();
        let mut got = Vec::new();
        for b in &all {
            f.push(std::slice::from_ref(b));
            while let Some(m) = f.next_message().unwrap() { got.push(m); }
        }
        assert_eq!(got, vec![b"one".to_vec(), vec![], b"three".to_vec()]);
        let mut z = Framer::default();
        z.push(&[1, 0, 0, 0, 1, 9]);
        assert!(z.next_message().unwrap_err().contains("compressed"));
        let mut big = Framer::default();
        big.push(&[0, 0x7f, 0xff, 0xff, 0xff]);
        assert!(big.next_message().is_err());
    }

    /// A stand-in for the game: answers one TelemetryStream call on 127.0.0.1 with `messages`, then `status`.
    /// Returns the address and the thread, which ends after the one call.
    pub fn fake_game(messages: Vec<Vec<u8>>, status: &'static str) -> (String, std::thread::JoinHandle<Option<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let h = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build().unwrap();
            rt.block_on(async move {
                listener.set_nonblocking(true).unwrap();
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let (sock, _) = listener.accept().await.unwrap();
                let mut conn = h2::server::handshake(sock).await.unwrap();
                let (req, mut respond) = conn.accept().await?.ok()?;
                let path = req.uri().path().to_string();
                let ctype = req.headers().get("content-type").map(|v| v.to_str().unwrap().to_string());
                let auth = req.headers().get("authorization").map(|v| format!(" {}", v.to_str().unwrap())).unwrap_or_default();
                tokio::spawn(async move { while conn.accept().await.is_some() {} });
                let resp = http::Response::builder().status(200).header("content-type", "application/grpc").body(()).unwrap();
                let mut send = respond.send_response(resp, false).unwrap();
                for m in messages {
                    let b = framed(&m);
                    let (a, c) = b.split_at(b.len() / 2);
                    send.send_data(Bytes::copy_from_slice(a), false).unwrap();
                    send.send_data(Bytes::copy_from_slice(c), false).unwrap();
                }
                let mut t = http::HeaderMap::new();
                t.insert("grpc-status", status.parse().unwrap());
                send.send_trailers(t).unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some(format!("{path} {}{auth}", ctype.unwrap_or_default()))
            })
        });
        (addr, h)
    }

    #[test]
    fn the_stream_is_read_from_a_fake_game_and_ends_cleanly() {
        let (addr, game) = fake_game(vec![b"first".to_vec(), b"second".to_vec()], "0");
        let (mut got, mut hello) = (Vec::new(), false);
        let end = stream(&addr, None, &AtomicBool::new(false), &mut || hello = true, &mut |m| { got.push(m.to_vec()); true }).unwrap();
        assert_eq!(end, End::Closed);
        assert!(hello);
        assert_eq!(got, vec![b"first".to_vec(), b"second".to_vec()]);
        assert_eq!(game.join().unwrap().as_deref(), Some(format!("{PATH} application/grpc").as_str()));
    }

    #[test]
    fn a_game_without_the_service_is_named_and_a_closed_port_fails_fast() {
        let (addr, game) = fake_game(vec![], "12");
        let err = stream(&addr, None, &AtomicBool::new(false), &mut || {}, &mut |_| true).unwrap_err();
        assert!(err.contains("doesn't offer the telemetry stream"), "{err}");
        game.join().unwrap();
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        let err = stream(&free, None, &AtomicBool::new(false), &mut || {}, &mut |_| true).unwrap_err();
        assert!(err.contains("isn't listening"), "{err}");
    }

    #[test]
    fn the_passphrase_goes_with_the_call_and_a_wrong_one_is_named() {
        let (addr, game) = fake_game(vec![b"x".to_vec()], "0");
        stream(&addr, Some(" Secret42 "), &AtomicBool::new(false), &mut || {}, &mut |_| true).unwrap();
        assert_eq!(game.join().unwrap().as_deref(), Some(format!("{PATH} application/grpc Bearer Secret42").as_str()));
        let (addr, game) = fake_game(vec![], "16");
        let err = stream(&addr, Some("wrong"), &AtomicBool::new(false), &mut || {}, &mut |_| true).unwrap_err();
        assert!(err.contains("refused the telemetry passphrase") && err.contains("paste it into Passphrase"), "{err}");
        game.join().unwrap();
        assert!(request("127.0.0.1:1", PATH, Some("bad\nline")).is_err());
        assert!(request("127.0.0.1:1", PATH, Some("  ")).unwrap().headers().get("authorization").is_none());
    }
}
