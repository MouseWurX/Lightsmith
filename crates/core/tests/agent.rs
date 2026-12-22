// The agent through the front door (group "agent", off unless --rust names it): a chat turn sent to bob-core with
// --rust agent runs in the Rust brain against a fake model server (crates/brain/tests/prompts/mock-model.mjs, the one the
// recordings use), and GET /api/events streams the turn as Server-Sent Events, one frame per event, Bob's state first.
// Nothing real is touched: a temp home (HOME, BOB_CONFIG and BOB_AGENT_DIR point there), free ports on 127.0.0.1 only,
// the fake brain behind (tests/fake-brain.mjs). Needs `node` (Node 20 or newer) on the PATH, as the twin tests do.
//
// The recorded turns themselves are compared with Node's in crates/brain/tests/live.rs; this checks the door: the gates, the
// routes going to Rust, and the stream.

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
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

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A home like the recorder's: config.example.json's settings with one brain, its stand-in file in an Ollama-style
/// models folder, Bob's folders.
fn home(root: &Path) {
    let brain = Path::new(env!("CARGO_MANIFEST_DIR")).join("../brain/tests/homes/fresh/config.json");
    let mut cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(brain).unwrap().replace("\r\n", "\n")).unwrap();
    cfg["models"]["bob"] = "qwen3.6:27b".into();
    let models = root.join("models");
    let dir = models.join("manifests/registry.ollama.ai/library/qwen3.6");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(models.join("blobs")).unwrap();
    std::fs::write(models.join("blobs/sha256-001abc"), "GGUF").unwrap();
    std::fs::write(dir.join("27b"), r#"{"layers":[{"mediaType":"application/vnd.ollama.image.model","digest":"sha256:001abc"}]}"#).unwrap();
    cfg["llamacpp"]["ollamaModelsDir"] = models.to_string_lossy().into_owned().into();
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
}

/// The fake model server, the fake brain and bob-core with the agent on: (front port, the three processes).
fn start(root: &Path, replies: &str, agent: bool) -> (u16, Vec<Kid>) {
    let mock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../brain/tests/prompts/mock-model.mjs");
    let engine = free_port();
    let model = Command::new("node")
        .arg(&mock)
        .args(["--port", &engine.to_string(), "-c", "32768"])
        .env("LS_MOCK_REPLIES", replies)
        .env("LS_PROMPT_LOG", root.join("prompts.log"))
        .stdout(Stdio::null())
        .spawn()
        .expect("node on the PATH (Node 20 or newer)");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-brain.mjs");
    let mut brain = Command::new("node").arg(&script).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let line = first_line(&mut brain);
    let brain_port: u16 = line.trim().strip_prefix("PORT ").and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("fake brain said {line:?}"));
    let mut core = Command::new(env!("CARGO_BIN_EXE_bob-core"));
    core.args(["--listen", "0", "--brain", &brain_port.to_string()])
        .stdout(Stdio::piped())
        .env_remove("BOB_CORE_PLUGINS")
        .env_remove("BOB_CORE_RUST")
        .env("HOME", root.join("home"))
        .env("USERPROFILE", root.join("home"))
        .env("BOB_CONFIG", root.join("config.json"))
        .env("BOB_AGENT_DIR", root.join("home"))
        .env("TZ", "UTC")
        // How much memory is free, as Bob's tests set it, so the computer running the test doesn't decide.
        .env("BOB_FREE_MEM_GB", "20")
        .env("BOB_CORE_AGENT_ENGINE", engine.to_string());
    if agent {
        core.args(["--rust", "agent"]);
    }
    let mut core = core.spawn().unwrap();
    let line = first_line(&mut core);
    let front: u16 = line.split("127.0.0.1:").nth(1).and_then(|s| s.split(',').next()).and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("bob-core said {line:?}"));
    // The model server is up once /health answers.
    let until = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", engine)).is_err() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    (front, vec![Kid(model), Kid(brain), Kid(core)])
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

async fn post(front: u16, path: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let stream = TcpStream::connect(("127.0.0.1", front)).await.unwrap();
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(conn);
    let req = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", format!("127.0.0.1:{front}"))
        .header("x-bob", "1")
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap();
    let res = send.send_request(req).await.unwrap();
    let status = res.status();
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&b).unwrap_or(serde_json::Value::Null))
}

/// Opens GET /api/events and keeps every frame as it arrives (with when it came). Returns the content type.
async fn listen(front: u16, frames: Arc<Mutex<Vec<(Instant, String)>>>) -> String {
    let stream = TcpStream::connect(("127.0.0.1", front)).await.unwrap();
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(conn);
    let req = Request::builder().uri("/api/events").header("host", format!("127.0.0.1:{front}")).body(Full::new(Bytes::new())).unwrap();
    let res = send.send_request(req).await.unwrap();
    let ct = res.headers().get("content-type").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
    let mut body = res.into_body();
    tokio::spawn(async move {
        while let Some(Ok(f)) = body.frame().await {
            if let Ok(d) = f.into_data() {
                frames.lock().unwrap().push((Instant::now(), String::from_utf8_lossy(&d).into_owned()));
            }
        }
    });
    ct
}

fn events(frames: &Arc<Mutex<Vec<(Instant, String)>>>) -> Vec<serde_json::Value> {
    let text: String = frames.lock().unwrap().iter().map(|(_, s)| s.as_str()).collect();
    text.split("\n\n").filter_map(|f| f.strip_prefix("data: ")).map(|j| serde_json::from_str(j).unwrap()).collect()
}

#[test]
fn a_chat_turn_runs_in_rust_through_the_front_door_and_streams_its_events() {
    let root = std::env::temp_dir().join(format!("core-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    home(&root);
    let (front, _kids) = start(&root, r#"[{"content":"Hello Sam, all is well here."}]"#, true);
    rt().block_on(async {
        let frames = Arc::new(Mutex::new(Vec::new()));
        let ct = listen(front, frames.clone()).await;
        assert_eq!(ct, "text/event-stream");
        // The gates are Node's: no x-bob header, no turn.
        let stream = TcpStream::connect(("127.0.0.1", front)).await.unwrap();
        let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
        tokio::spawn(conn);
        let req = Request::builder().method("POST").uri("/api/chat").header("host", format!("127.0.0.1:{front}")).header("content-type", "application/json").body(Full::new(Bytes::from(r#"{"text":"hi"}"#))).unwrap();
        assert_eq!(send.send_request(req).await.unwrap().status(), StatusCode::FORBIDDEN);

        let (status, r) = post(front, "/api/chat", serde_json::json!({ "sessionId": "main", "text": "Hello Bob, how are you today?" })).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        let turn = r["turnId"].as_str().unwrap().to_string();
        assert_eq!(r["ahead"], 0);
        let until = Instant::now() + Duration::from_secs(30);
        while !events(&frames).iter().any(|e| e["type"] == "done" && e["turnId"] == turn.as_str()) {
            assert!(Instant::now() < until, "no done event: {:?}", events(&frames));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The job's end on the Tasks list follows "done".
        while !events(&frames).iter().any(|e| e["type"] == "queue" && e["jobs"][0]["state"] == "done") {
            assert!(Instant::now() < until, "no finished job: {:?}", events(&frames));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let evs = events(&frames);
        assert_eq!(evs[0]["type"], "status", "the stream opens with Bob's state");
        let mine: Vec<&str> = evs.iter().filter(|e| e["turnId"] == turn.as_str()).map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(mine.first(), Some(&"start"));
        for t in ["asked", "token", "said", "final", "answer-id", "chat-fill", "done"] {
            assert!(mine.contains(&t), "{t} missing from {mine:?}");
        }
        let fin = evs.iter().find(|e| e["type"] == "final").unwrap();
        assert_eq!(fin["text"], "Hello Sam, all is well here.");
        let states: Vec<&str> = evs.iter().filter(|e| e["type"] == "status").map(|e| e["state"].as_str().unwrap()).collect();
        assert!(states.ends_with(&["idle"]) && states.contains(&"thinking"), "{states:?}");
        let queue: Vec<&str> = evs.iter().filter(|e| e["type"] == "queue").map(|e| e["jobs"][0]["state"].as_str().unwrap()).collect();
        assert_eq!((queue.first(), queue.last()), (Some(&"waiting"), Some(&"done")), "{queue:?}");
        // One frame per event: the tokens arrived as separate writes, not one batch at the end.
        let n = frames.lock().unwrap().len();
        assert!(n >= evs.len() / 2, "{n} writes for {} events", evs.len());
        // The chat was saved where Node keeps it, with the answer.
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("home/inn/bob/sessions/main.json")).unwrap()).unwrap();
        assert_eq!(saved.as_array().unwrap().last().unwrap()["content"], "Hello Sam, all is well here.");
        // Cards and Stop go to the Rust desk: nothing waits, nothing runs.
        assert_eq!(post(front, "/api/approve", serde_json::json!({ "id": "nope", "allow": true })).await.0, StatusCode::NOT_FOUND);
        assert_eq!(post(front, "/api/stop", serde_json::json!({})).await, (StatusCode::OK, serde_json::json!({ "stopped": false })));
    });
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn without_the_agent_group_the_chat_goes_to_node() {
    let root = std::env::temp_dir().join(format!("core-agent-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    home(&root);
    let (front, _kids) = start(&root, "[]", false);
    rt().block_on(async {
        let (_, r) = post(front, "/api/chat", serde_json::json!({ "text": "hi" })).await;
        assert!(r.get("turnId").is_none(), "the fake brain answered, not the Rust desk: {r}");
    });
    assert!(!root.join("home/inn/bob/queue.json").exists());
    let _ = std::fs::remove_dir_all(&root);
}
