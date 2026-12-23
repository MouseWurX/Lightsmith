// Twin tests: the same requests sent straight to a fake brain (tests/fake-brain.mjs, plain Node http like Bob's
// real brain) and through bob-core in front of it must get the same answers: status, headers (apart from those that
// belong to one connection, and the date) and body. Nothing real is touched: no Bob, no home folder, free ports on
// 127.0.0.1 only. Needs `node` (Node 20 or newer) on the PATH, as Bob's own tests do.
//
// The overhead measurement is a separate, ignored test (timings on shared build machines are noise):
//   cargo test --release -- --ignored --nocapture overhead

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

struct Kid(Child);
impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn first_line(child: &mut Child) -> String {
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    line
}

/// The fake brain and bob-core in front of it: (brain port, front port, the two processes).
fn start(extra_env: &[(&str, &str)]) -> (u16, u16, Kid, Kid) {
    start_with(&[], extra_env)
}

fn start_with(brain_env: &[(&str, &str)], extra_env: &[(&str, &str)]) -> (u16, u16, Kid, Kid) {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fake-brain.mjs");
    let mut brain = Command::new("node");
    for (k, v) in brain_env {
        brain.env(k, v);
    }
    let mut brain = brain
        .arg(&script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node on the PATH (Node 20 or newer)");
    let line = first_line(&mut brain);
    let brain_port: u16 = line.trim().strip_prefix("PORT ").and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("fake brain said {line:?}"));
    let mut core = Command::new(env!("CARGO_BIN_EXE_bob-core"));
    core.args(["--listen", "0", "--brain", &brain_port.to_string()]).stdout(Stdio::piped()).env_remove("BOB_CORE_PLUGINS").env_remove("BOB_AGENT_DIR");
    for (k, v) in extra_env {
        core.env(k, v);
    }
    let mut core = core.spawn().unwrap();
    let line = first_line(&mut core);
    let front: u16 = line
        .split("127.0.0.1:")
        .nth(1)
        .and_then(|s| s.split(',').next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("bob-core said {line:?}"));
    (brain_port, front, Kid(brain), Kid(core))
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

#[derive(Debug)]
struct Answer {
    status: StatusCode,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// When each piece of the body arrived, counted from when the headers did, with its size.
    pieces: Vec<(Duration, usize)>,
}

/// Headers that belong to one connection (or one moment) and may differ between the two ways.
fn comparable(h: &hyper::HeaderMap) -> Vec<(String, String)> {
    let skip = ["date", "connection", "keep-alive", "transfer-encoding"];
    let mut v: Vec<(String, String)> = h
        .iter()
        .filter(|(k, _)| !skip.contains(&k.as_str()))
        .map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();
    v.sort();
    v
}

/// One request on its own new connection. `host` is what the page would send (Bob's front port).
async fn fetch(port: u16, host: u16, method: &str, path: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Answer {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(conn);
    let mut req = Request::builder().method(method).uri(path).header("host", format!("127.0.0.1:{host}"));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let res = send.send_request(req.body(Full::new(Bytes::from(body))).unwrap()).await.unwrap();
    let t0 = Instant::now();
    let status = res.status();
    let headers = comparable(res.headers());
    let mut b = res.into_body();
    let (mut body, mut pieces) = (Vec::new(), Vec::new());
    while let Some(f) = b.frame().await {
        if let Ok(d) = f.unwrap().into_data() {
            pieces.push((t0.elapsed(), d.len()));
            body.extend_from_slice(&d);
        }
    }
    Answer { status, headers, body, pieces }
}

/// Sends the request both ways and requires the same answer. Returns the one through bob-core.
async fn twin(brain: u16, front: u16, method: &str, path: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Answer {
    let direct = fetch(brain, front, method, path, headers, body.clone()).await;
    let through = fetch(front, front, method, path, headers, body).await;
    assert_eq!(through.status, direct.status, "{method} {path}: status");
    assert_eq!(through.headers, direct.headers, "{method} {path}: headers");
    assert!(through.body == direct.body, "{method} {path}: bodies differ ({} and {} bytes)", through.body.len(), direct.body.len());
    through
}

fn json(a: &Answer) -> serde_json::Value {
    serde_json::from_slice(&a.body).unwrap()
}

#[test]
fn twins_answer_the_same() {
    let (brain, front, _b, _c) = start(&[]);
    rt().block_on(async {
        // A JSON GET: Host, cookies and the query reach the brain unchanged; both set-cookie lines come back.
        let a = twin(brain, front, "GET", "/api/status?x=1&y=%20", &[("cookie", "bob_auth=t")], vec![]).await;
        assert_eq!(a.status, 200);
        let v = json(&a);
        assert_eq!(v["host"], format!("127.0.0.1:{front}"));
        assert_eq!(v["query"], "?x=1&y=%20");
        assert_eq!(v["cookie"], "bob_auth=t");
        assert_eq!(a.headers.iter().filter(|(k, _)| k == "set-cookie").count(), 2);

        // A JSON POST with x-bob, and the same without it (refused by the brain, not by bob-core).
        let body = br#"{"text":"hello Bob","n":[1,2,3]}"#.to_vec();
        let a = twin(brain, front, "POST", "/api/echo", &[("x-bob", "1"), ("content-type", "application/json")], body.clone()).await;
        assert_eq!(a.status, 200);
        assert_eq!(json(&a)["got"]["text"], "hello Bob");
        assert_eq!(json(&a)["xbob"], "1");
        let a = twin(brain, front, "POST", "/api/echo", &[("content-type", "application/json")], body).await;
        assert_eq!(a.status, 403);

        // A 404, and a HEAD.
        let a = twin(brain, front, "GET", "/nothing/here", &[], vec![]).await;
        assert_eq!(a.status, 404);
        assert_eq!(json(&a)["error"], "not found");
        twin(brain, front, "HEAD", "/api/status", &[], vec![]).await;

        // A big upload (12 MB), streamed to the brain: it counts and hashes what it got.
        let up: Vec<u8> = (0..12 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        let a = twin(brain, front, "POST", "/api/upload", &[("x-bob", "1"), ("content-type", "application/octet-stream")], up.clone()).await;
        assert_eq!(json(&a)["bytes"], up.len());
    });
}

#[test]
fn events_arrive_one_by_one_not_batched() {
    let (brain, front, _b, _c) = start(&[]);
    rt().block_on(async {
        let a = twin(brain, front, "GET", "/api/events", &[], vec![]).await;
        let text = String::from_utf8(a.body.clone()).unwrap();
        assert_eq!(text.matches("data: ").count(), 5, "{text}");
        assert!(a.headers.contains(&("content-type".into(), "text/event-stream".into())));
        // The brain writes one event, then the next 150 ms later: each must come through on its own, when written.
        assert!(a.pieces.len() >= 5, "events came batched: {:?}", a.pieces);
        assert!(a.pieces[0].0 < Duration::from_millis(100), "the first event was held back: {:?}", a.pieces);
        let starts: Vec<Duration> = a.pieces.iter().map(|p| p.0).collect();
        for w in starts.windows(2).take(4) {
            assert!(w[1] - w[0] > Duration::from_millis(90), "events came batched: {:?}", a.pieces);
        }
    });
}

#[test]
fn a_big_download_streams_through() {
    let (brain, front, _b, _c) = start(&[]);
    rt().block_on(async {
        let a = twin(brain, front, "GET", "/big?mb=16", &[], vec![]).await;
        assert_eq!(a.body.len(), 16 * 1024 * 1024);
        // The brain sends 1 MB, waits 300 ms, then the rest: the first MB must be here before the rest was even sent.
        let first_mb = a.pieces.iter().scan(0usize, |n, p| { *n += p.1; Some((p.0, *n)) }).find(|(_, n)| *n >= 1024 * 1024).unwrap();
        assert!(first_mb.0 < Duration::from_millis(250), "the first MB waited for the rest: {:?}", first_mb);
    });
}

#[test]
fn the_core_answers_its_own_routes_and_nothing_else() {
    let (_brain, front, _b, _c) = start(&[]);
    rt().block_on(async {
        let a = fetch(front, front, "GET", "/api/core/health", &[], vec![]).await;
        assert_eq!(a.status, 200);
        assert_eq!(json(&a), serde_json::json!({ "ok": true, "core": env!("CARGO_PKG_VERSION") }));
        // Another web page's name pointed at this computer is refused, as the brain does.
        let stream = TcpStream::connect(("127.0.0.1", front)).await.unwrap();
        let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
        tokio::spawn(conn);
        let req = Request::get("/api/core/health").header("host", "evil.example:80").body(Full::new(Bytes::new())).unwrap();
        assert_eq!(send.send_request(req).await.unwrap().status(), 403);
        // Plugins are off unless BOB_CORE_PLUGINS=1: the path goes to the brain, which doesn't know it.
        assert_eq!(fetch(front, front, "GET", "/api/core/plugins", &[], vec![]).await.status, 404);
    });
}

#[test]
fn plugins_are_listed_when_switched_on() {
    let home = std::env::temp_dir().join(format!("bob-core-twin-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("plugins").join("games")).unwrap();
    std::fs::create_dir_all(home.join("plugins").join("journey")).unwrap();
    std::fs::write(home.join("plugins/games/plugin.json"), r#"{"id":"games","name":"Games","version":"0.1.0","entry":"main.js","permissions":["brain"],"pages":["games.html"]}"#).unwrap();
    std::fs::write(home.join("plugins/journey/plugin.json"), r#"{"id":"journey","name":"Journey","version":"0.1.0","entry":"../../evil.js","permissions":[],"pages":[]}"#).unwrap();
    let (_brain, front, _b, _c) = start(&[("BOB_CORE_PLUGINS", "1"), ("BOB_AGENT_DIR", home.to_str().unwrap())]);
    let v = rt().block_on(async { json(&fetch(front, front, "GET", "/api/core/plugins", &[], vec![]).await) });
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(v["plugins"][0]["id"], "games", "{v}");
    assert_eq!(v["plugins"].as_array().unwrap().len(), 1);
    assert_eq!(v["problems"][0]["folder"], "journey");
}

#[test]
fn an_upgrade_is_passed_through_as_a_pipe() {
    let (_brain, front, _b, _c) = start(&[]);
    let mut s = std::net::TcpStream::connect(("127.0.0.1", front)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET /pipe HTTP/1.1\r\nHost: 127.0.0.1:{front}\r\nConnection: Upgrade\r\nUpgrade: echo\r\n\r\n").unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 101"), "{head}");
    assert!(head.contains("upgrade: echo"), "{head}");
    s.write_all(b"hello through the pipe").unwrap();
    let mut back = [0u8; 22];
    s.read_exact(&mut back).unwrap();
    assert_eq!(&back, b"hello through the pipe");
}

#[test]
fn a_missing_brain_gets_a_plain_502() {
    // A port nothing listens on: bind one, note it, let it go.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Command::new(env!("CARGO_BIN_EXE_bob-core")).args(["--listen", "0", "--brain", &port.to_string()]).stdout(Stdio::piped()).spawn().unwrap();
    let line = first_line(&mut core);
    let core = Kid(core);
    let front: u16 = line.split("127.0.0.1:").nth(1).and_then(|s| s.split(',').next()).and_then(|p| p.parse().ok()).unwrap();
    let a = rt().block_on(fetch(front, front, "GET", "/api/status", &[], vec![]));
    drop(core);
    assert_eq!(a.status, 502);
    assert!(json(&a)["error"].as_str().unwrap().contains("brain"));
}

#[test]
fn a_kept_brain_connection_the_brain_closed_is_replaced() {
    // The brain closes a quiet kept connection after 150 ms here (Node's own default is 5 s). The page keeps its one
    // connection to bob-core and asks again just around then: every answer must still come.
    let (_brain, front, _b, _c) = start_with(&[("FAKE_KEEP_ALIVE_MS", "150")], &[]);
    rt().block_on(async {
        let stream = TcpStream::connect(("127.0.0.1", front)).await.unwrap();
        let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
        tokio::spawn(conn);
        for i in 0..12u64 {
            let req = Request::get("/api/status").header("host", format!("127.0.0.1:{front}")).body(Full::new(Bytes::new())).unwrap();
            let res = send.send_request(req).await.unwrap();
            assert_eq!(res.status(), 200, "request {i}");
            res.into_body().collect().await.unwrap();
            tokio::time::sleep(Duration::from_millis(130 + i * 5)).await;
        }
    });
}

/// Per-request cost of the front door: the same GET many times on one kept connection, straight and through it.
#[test]
#[ignore]
fn overhead() {
    let (brain, front, _b, _c) = start(&[]);
    rt().block_on(async {
        async fn run(port: u16, host: u16, n: usize) -> Vec<Duration> {
            let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            stream.set_nodelay(true).unwrap();
            let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
            tokio::spawn(conn);
            let mut times = Vec::with_capacity(n);
            for _ in 0..n {
                let req = Request::get("/api/status").header("host", format!("127.0.0.1:{host}")).body(Full::new(Bytes::new())).unwrap();
                let t = Instant::now();
                let res = send.send_request(req).await.unwrap();
                res.into_body().collect().await.unwrap();
                times.push(t.elapsed());
            }
            times.sort();
            times
        }
        let n = 3000;
        // warm both up first
        run(brain, front, 300).await;
        run(front, front, 300).await;
        let mut d_all = Vec::new();
        let mut t_all = Vec::new();
        for _ in 0..3 {
            d_all.extend(run(brain, front, n).await);
            t_all.extend(run(front, front, n).await);
        }
        d_all.sort();
        t_all.sort();
        let stat = |v: &Vec<Duration>| {
            let mean = v.iter().sum::<Duration>() / v.len() as u32;
            (mean, v[v.len() / 2], v[v.len() * 99 / 100])
        };
        let (dm, d50, d99) = stat(&d_all);
        let (tm, t50, t99) = stat(&t_all);
        println!("straight to the brain: mean {dm:?}, median {d50:?}, 99th {d99:?}");
        println!("through bob-core:      mean {tm:?}, median {t50:?}, 99th {t99:?}");
        println!("added per request:     mean {:?}, median {:?}", tm.saturating_sub(dm), t50.saturating_sub(d50));
        assert!(t50.saturating_sub(d50) < Duration::from_millis(1), "bob-core adds a millisecond or more");
    });
}

#[test]
fn config_only_settings_are_answered_in_rust_with_nodes_gates() {
    let root = std::env::temp_dir().join(format!("core-config-twin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), r#"{"port":7777,"llamacpp":{"port":8091}}"#).unwrap();
    let (cfg, home) = (root.join("config.json").to_string_lossy().into_owned(), root.join("home").to_string_lossy().into_owned());
    let (_brain, front, _b, _c) = start(&[("BOB_CONFIG", &cfg), ("BOB_AGENT_DIR", &home)]);
    rt().block_on(async {
        let a = fetch(front, front, "GET", "/api/core/config", &[], vec![]).await;
        assert_eq!(a.status, StatusCode::OK);
        assert_eq!(json(&a)["config"]["llamacpp.port"], 8091);
        let body = br#"{"llamacpp.port":8092}"#.to_vec();
        let own = format!("http://127.0.0.1:{front}");
        let refused = [
            (vec![("content-type", "application/json")], StatusCode::FORBIDDEN), // no x-bob
            (vec![("x-bob", "1"), ("content-type", "text/plain")], StatusCode::UNSUPPORTED_MEDIA_TYPE),
            (vec![("x-bob", "1"), ("content-type", "application/json"), ("origin", "http://evil.example")], StatusCode::FORBIDDEN),
            (vec![("x-bob", "1"), ("content-type", "application/json"), ("sec-fetch-site", "cross-site")], StatusCode::FORBIDDEN),
        ];
        for (h, want) in refused {
            assert_eq!(fetch(front, front, "POST", "/api/core/config", &h, body.clone()).await.status, want, "{h:?}");
        }
        let a = fetch(front, front, "POST", "/api/core/config", &[("x-bob", "1"), ("content-type", "application/json"), ("origin", &own)], body).await;
        assert_eq!(a.status, StatusCode::OK, "{}", String::from_utf8_lossy(&a.body));
        assert_eq!(json(&a)["restart"], true);
    });
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["llamacpp"]["port"], 8092);
    let _ = std::fs::remove_dir_all(&root);
}

/// The Rust brain's answer and the brain's own for the same request: the same status, headers and bytes. Node frames a
/// body it writes after writeHead as chunks and hyper gives a whole body its length; either is how the bytes travel,
/// not what they are, so Content-Length is left out here (transfer-encoding already is).
async fn rust_twin(brain: u16, front: u16, path: &str) -> Answer {
    let direct = fetch(brain, front, "GET", path, &[], vec![]).await;
    let through = fetch(front, front, "GET", path, &[], vec![]).await;
    let h = |a: &Answer| a.headers.iter().filter(|(k, _)| k != "content-length").cloned().collect::<Vec<_>>();
    assert_eq!(through.status, direct.status, "{path}: status");
    assert_eq!(h(&through), h(&direct), "{path}: headers");
    assert!(through.body == direct.body, "{path}: bodies differ ({} and {} bytes)", through.body.len(), direct.body.len());
    through
}

#[test]
fn raw_answers_from_the_rust_brain_match_the_brains_own() {
    // A home whose painter folder holds a small picture; the fake brain serves the same folder as Bob's brain would.
    let root = std::env::temp_dir().join(format!("core-raw-twin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let painter = root.join("home").join("inn").join("painter");
    std::fs::create_dir_all(&painter).unwrap();
    std::fs::create_dir_all(root.join("home").join("inn").join("bob")).unwrap();
    let png: Vec<u8> = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\xff\xfe".to_vec();
    std::fs::write(painter.join("sunset.png"), &png).unwrap();
    std::fs::write(root.join("config.json"), r#"{"port":7777}"#).unwrap();
    let (cfg, home, pd) = (root.join("config.json").to_string_lossy().into_owned(), root.join("home").to_string_lossy().into_owned(), painter.to_string_lossy().into_owned());
    let (brain, front, _b, _c) = start_with(&[("FAKE_PAINTER", &pd)], &[("BOB_CONFIG", &cfg), ("BOB_AGENT_DIR", &home), ("BOB_CORE_RUST", "files,safety,everyday")]);
    rt().block_on(async {
        let a = rust_twin(brain, front, "/images/sunset.png").await;
        assert_eq!(a.body, png, "the picture's bytes, as they are");
        assert!(a.headers.iter().any(|(k, v)| k == "content-type" && v == "image/png"));
        let a = rust_twin(brain, front, "/api/trace-log/text").await;
        assert!(a.headers.iter().any(|(k, v)| k == "content-type" && v == "text/plain; charset=utf-8"));
        let a = rust_twin(brain, front, "/api/everyday/spending.csv").await;
        assert!(a.headers.iter().any(|(k, v)| k == "content-disposition" && v == "attachment; filename=\"spending.csv\""));
        assert!(a.body.starts_with("\u{feff}Date".as_bytes()));
        rust_twin(brain, front, "/images/missing.png").await;
        // A POST with a body that isn't JSON passes bob-core's gate as it passes Node's (audio, pictures, plain bytes);
        // a plain web form's type is refused before any handler.
        let own = format!("http://127.0.0.1:{front}");
        for (ct, want) in [("audio/webm", StatusCode::OK), ("text/plain", StatusCode::UNSUPPORTED_MEDIA_TYPE)] {
            let a = fetch(front, front, "POST", "/api/file/info", &[("x-bob", "1"), ("content-type", ct), ("origin", &own)], b"\x1aE\xdf\xa3".to_vec()).await;
            assert_eq!(a.status, want, "{ct}");
        }
    });
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_brain_on_its_own_port_sees_its_own_address() {
    let (brain, front, _b, _c) = start(&[("BOB_CORE_BRAIN_OWN_PORT", "1")]);
    rt().block_on(async {
        let a = fetch(front, front, "GET", "/api/status", &[("origin", &format!("http://127.0.0.1:{front}"))], vec![]).await;
        assert_eq!(json(&a)["host"], format!("127.0.0.1:{brain}"), "this computer at the front port becomes the brain's port");
        let a = fetch(front, 9, "GET", "/api/status", &[], vec![]).await;
        assert_eq!(json(&a)["host"], "127.0.0.1:9", "any other Host goes on as it came");
    });
}
