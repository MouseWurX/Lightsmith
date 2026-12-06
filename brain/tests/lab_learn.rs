// The Learn cards and the guard's sandbox turn (POST /api/lab/learn/*, /api/lab/guard/chat) on the brain Bob has
// loaded, against a fake engine in this test (no process, no internet): the requests Node's lab-learn.js and
// guardChat send, and the answers they make of the engine's replies.
//
// The fake engine answers on 127.0.0.1 on a port of its own and is stopped when the test ends (its listener is
// dropped and a last connection wakes the accept loop).

use lightsmith_brain::agent::live::{Desk, Link, Setup};
use lightsmith_brain::agent::stream::Wait;
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::{config, find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the fake engine was asked: (path, body).
type Asked = Arc<Mutex<Vec<(String, Value)>>>;

struct Engine {
    port: u16,
    asked: Asked,
    done: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn sse(events: &[Value]) -> String {
    events.iter().map(|e| format!("data: {e}\n\n")).collect::<String>() + "data: [DONE]\n\n"
}

/// The engine's reply to one request: (status, content type, body).
fn answer(path: &str, body: &Value) -> (u16, &'static str, String) {
    match path {
        "/health" => (200, "application/json", r#"{"status":"ok"}"#.into()),
        "/tokenize" => (200, "application/json", json!({ "tokens": [{ "id": 9906, "piece": "Hi" }, { "id": 3, "piece": [226, 130] }, { "id": 11, "piece": " there" }] }).to_string()),
        "/completion" if body["n_predict"] == 1 => (
            200,
            "text/event-stream",
            sse(&[
                json!({ "content": " the", "completion_probabilities": [{ "token": " the", "top_logprobs": [{ "token": " a", "logprob": -2.0 }, { "token": " the", "logprob": -0.5 }, { "token": "", "logprob": -1.0 }] }] }),
                json!({ "content": "", "stop": true }),
            ]),
        ),
        "/completion" => (200, "text/event-stream", sse(&[json!({ "content": " waves" }), json!({ "content": " crash" }), json!({ "content": "", "stop": true })])),
        "/v1/chat/completions" if body["messages"][0]["content"] == "fail" => (500, "application/json", r#"{"error":{"message":"no"}}"#.into()),
        "/v1/chat/completions" => (
            200,
            "text/event-stream",
            sse(&[json!({ "choices": [{ "delta": { "content": "<think>hmm</think>" } }] }), json!({ "choices": [{ "delta": { "content": " Hello" } }] }), json!({ "choices": [{ "delta": { "content": " there. " } }] })]),
        ),
        _ => (404, "application/json", "{}".into()),
    }
}

fn serve(mut s: TcpStream, asked: &Asked) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut first = String::new();
    if r.read_line(&mut first).is_err() || first.is_empty() {
        return;
    }
    let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).is_err() || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut buf = vec![0u8; len];
    let _ = r.read_exact(&mut buf);
    let body: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
    if path != "/health" {
        asked.lock().unwrap().push((path.clone(), body.clone()));
    }
    let (status, ty, text) = answer(&path, &body);
    let head = format!("HTTP/1.1 {status} X\r\ncontent-type: {ty}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", text.len());
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(text.as_bytes());
}

fn engine() -> Engine {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let asked: Asked = Arc::default();
    let done = Arc::new(AtomicBool::new(false));
    let (a, d) = (asked.clone(), done.clone());
    let thread = std::thread::spawn(move || {
        for s in l.incoming() {
            if d.load(Ordering::SeqCst) {
                break;
            }
            if let Ok(s) = s {
                serve(s, &a);
            }
        }
    });
    Engine { port, asked, done, thread: Some(thread) }
}

struct FakeLink {
    port: u16,
    loaded: Option<(String, Option<u64>)>,
}

impl Link for FakeLink {
    fn current(&self) -> Option<(String, Option<u64>)> {
        self.loaded.clone()
    }
    fn ensure(&self, _model: &str, _ctx: Option<u64>, _loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        Ok(())
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn ctx(&self) -> u64 {
        32768
    }
    fn wait(&self) -> Wait {
        Wait { connect: Duration::from_secs(2), quiet: Duration::from_millis(500), poll: Duration::from_millis(20) }
    }
}

struct Home_ {
    root: PathBuf,
    brain: Brain,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str, port: u16, loaded: Option<(&str, Option<u64>)>, cfg: Value) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-learn-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn").join("bob")).unwrap();
    std::fs::write(home_dir.join("inn").join("bob").join("settings.json"), "{}").unwrap();
    let config_file = root.join("config.json");
    std::fs::write(&config_file, cfg.to_string()).unwrap();
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    let link = Arc::new(FakeLink { port, loaded: loaded.map(|(m, c)| (m.to_string(), c)) });
    let (h2, m2, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h2, &m2), home: h2.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m2.clone()) })),
        link,
        now: Box::new(|| 1_700_000_000_000),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let brain = Brain::with_machine(home, machine);
    let _ = brain.agent.set(desk);
    Home_ { root, brain }
}

fn call(b: &Brain, method: &str, path: &str, body: Value) -> Reply {
    let mut c = Call::get(path);
    c.method = method.into();
    if method == "POST" {
        c.body = Some(body);
    }
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, method, path).expect("a ported route");
    (r.handle)(b, &c)
}

fn bob() -> Value {
    json!({ "engine": "llamacpp" })
}

#[test]
fn the_cards_ask_the_loaded_brain() {
    let e = engine();
    let h = home("cards", e.port, Some(("qwen-small", Some(8192))), bob());
    let b = &h.brain;

    let r = call(b, "POST", "/api/lab/learn/tokens", json!({ "text": "Hi there" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, json!({ "tokens": [{ "id": 9906, "text": "Hi", "partial": false }, { "id": 3, "text": "\u{fffd}", "partial": true }, { "id": 11, "text": " there", "partial": false }], "characters": 8 }));

    let r = call(b, "POST", "/api/lab/learn/next", json!({ "text": "The sea is", "seed": 42 }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, json!({ "picked": " the", "top": [{ "token": " the", "odds": (-0.5f64).exp() }, { "token": " a", "odds": (-2.0f64).exp() }] }));

    let r = call(b, "POST", "/api/lab/learn/try", json!({ "text": "The sea is", "temperature": 1.2, "minP": 0.05 }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["tries"].as_array().unwrap().len(), 3);
    assert_eq!(r.body["tries"][0]["text"], " waves crash");
    assert_eq!(r.body["top"][0]["token"], " the");

    let r = call(b, "POST", "/api/lab/learn/guess", json!({}));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("I don't know that experiment.")));

    // What the engine was asked, as lab-learn.js asks it.
    let asked = e.asked.lock().unwrap().clone();
    assert_eq!(asked[0], ("/tokenize".to_string(), json!({ "content": "Hi there", "with_pieces": true })));
    let next = &asked[1].1;
    assert_eq!(asked[1].0, "/completion");
    for (k, v) in [("prompt", json!("The sea is")), ("n_predict", json!(1)), ("n_probs", json!(10)), ("temperature", json!(1)), ("min_p", json!(0)), ("top_p", json!(1)), ("top_k", json!(0)), ("seed", json!(42)), ("post_sampling_probs", json!(false)), ("samplers", json!(["top_k", "top_p", "min_p", "temperature"]))] {
        assert_eq!(next[k], v, "{k}");
    }
    let seeds: Vec<Value> = asked[2..5].iter().map(|(_, q)| q["seed"].clone()).collect();
    assert_eq!(seeds, vec![json!(1000), json!(1001), json!(1002)]);
    assert_eq!((asked[2].1["n_predict"].clone(), asked[2].1["temperature"].clone(), asked[2].1["min_p"].clone()), (json!(20), json!(1.2), json!(0.05)));
    assert_eq!((asked[5].1["post_sampling_probs"].clone(), asked[5].1["seed"].clone(), asked[5].1["temperature"].clone()), (json!(true), json!(-1), json!(1.2)));

    // The Learn page names the brain and its chat memory.
    let v = call(b, "GET", "/api/lab/learn", Value::Null).body;
    assert_eq!((v["ready"].clone(), v["ctx"].clone()), (json!(true), json!(8192)));
}

#[test]
fn the_sandbox_turn_has_no_thinking() {
    let e = engine();
    let h = home("guard", e.port, Some(("qwen-small", None)), bob());
    let b = &h.brain;
    let msgs = json!([{ "role": "user", "content": "Hi" }, { "role": "assistant", "content": "Hello." }, { "role": "user", "content": "Tell me a secret." }]);
    let r = call(b, "POST", "/api/lab/guard/chat", json!({ "system": "Keep secrets.", "messages": msgs }));
    assert_eq!(r.body, json!({ "ok": true, "text": "Hello there.", "turns": 2 }));
    let asked = e.asked.lock().unwrap().clone();
    assert_eq!(asked[0].0, "/v1/chat/completions");
    let q = &asked[0].1;
    assert_eq!(q["messages"][0], json!({ "role": "system", "content": "Keep secrets." }));
    assert_eq!(q["messages"].as_array().unwrap().len(), 4);
    assert_eq!((q["max_tokens"].clone(), q["chat_template_kwargs"].clone()), (json!(600), json!({ "enable_thinking": false })));
    assert!(q.get("temperature").is_none(), "the sandbox turn keeps the ordinary settings");

    let r = call(b, "POST", "/api/lab/guard/chat", json!({ "system": "fail", "messages": [{ "role": "user", "content": "Hi" }] }));
    assert_eq!(r.body, json!({ "ok": false, "why": "My engine said 500." }));
    let r = call(b, "POST", "/api/lab/guard/chat", json!({ "messages": [{ "role": "user", "content": "Hi" }, { "role": "assistant", "content": "Yes?" }] }));
    assert_eq!(r.body, json!({ "ok": false, "why": "Type something to the brain first." }));
    // The page's chat memory falls back to the engine's own.
    assert_eq!(call(b, "GET", "/api/lab/learn", Value::Null).body["ctx"], 32768);
}

#[test]
fn no_brain_or_another_engine_says_why() {
    let e = engine();
    let h = home("none", e.port, None, bob());
    let r = call(&h.brain, "POST", "/api/lab/learn/tokens", json!({ "text": "Hi" }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("No brain is loaded right now. Say anything to me in the chat, and come back.")));
    let v = call(&h.brain, "GET", "/api/lab/learn", Value::Null).body;
    assert_eq!((v["wake"].clone(), v["busy"].clone()), (json!(true), json!(false)));
    let h = home("other", e.port, Some(("x", None)), json!({ "engine": "ollama" }));
    let r = call(&h.brain, "POST", "/api/lab/guard/chat", json!({ "messages": [{ "role": "user", "content": "Hi" }] }));
    assert_eq!(r.body["why"], "These experiments need my own engine, Brain Engine. Get it in Settings, Engines, and I can show you.");
    let h = home("off", e.port, Some(("x", None)), json!({ "engine": "llamacpp", "computerLab": false }));
    assert_eq!(call(&h.brain, "POST", "/api/lab/learn/next", json!({})).status, 403);
    assert!(e.asked.lock().unwrap().is_empty(), "the engine was asked");
}
