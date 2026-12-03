// The Forge console (lab_console.rs): its record, the relay, the Chat, the command line and the rentals.
//
// Nothing here rents, runs a script or reaches the internet: commands go through a fake `Outside` that keeps what it
// was asked and lets the test print for the "process", the brain is a small HTTP server on 127.0.0.1 that stops when
// its test ends, and the console's own relay listens on 127.0.0.1 only and stops when its brain is dropped. Keys are
// made up.

use lightsmith_brain::outside::{Outside, WebReply};
use lightsmith_brain::procs::{JobIn, Launch, OnExit, OnOutput};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KEY: &str = "made-up-rental-key-0000";

// ---------------------------------------------------------------- a fake brain server on this computer

/// What the fake was asked: method, path and body.
type Asked = Arc<Mutex<Vec<(String, String, String)>>>;

struct FakeBrain {
    port: u16,
    stop: Arc<AtomicBool>,
    asked: Asked,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for FakeBrain {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // wakes the accept loop so it can see the stop
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn fake_brain() -> FakeBrain {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let asked: Asked = Arc::new(Mutex::new(vec![]));
    let (s2, a2) = (stop.clone(), asked.clone());
    let thread = std::thread::spawn(move || {
        for s in l.incoming() {
            if s2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(s) = s else { continue };
            answer(s, &a2);
        }
    });
    FakeBrain { port, stop, asked, thread: Some(thread) }
}

fn sse(parts: &[Value]) -> String {
    let mut s: String = parts.iter().map(|p| format!("data: {p}\n\n")).collect();
    s.push_str("data: [DONE]\n\n");
    s
}

fn answer(mut s: TcpStream, asked: &Mutex<Vec<(String, String, String)>>) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut first = String::new();
    if r.read_line(&mut first).is_err() {
        return;
    }
    let mut len = 0;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; len];
    let _ = r.read_exact(&mut body);
    let body = String::from_utf8_lossy(&body).into_owned();
    let mut it = first.split_whitespace();
    let (method, path) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
    asked.lock().unwrap().push((method, path.clone(), body.clone()));
    let (ct, text) = if path == "/health" {
        ("application/json", json!({ "status": "ok" }).to_string())
    } else if path == "/v1/chat/completions" {
        let b: Value = serde_json::from_str(&body).unwrap_or(json!({}));
        let last = b["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or(json!({}));
        let parts = if last["role"] == "tool" {
            vec![json!({ "choices": [{ "delta": { "content": format!("It is {} there.", last["content"].as_str().unwrap_or("")) } }] })]
        } else if last["content"].as_str().unwrap_or("").contains("weather") {
            vec![json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "call-1", "function": { "name": "get_weather", "arguments": "{\"city\":" } }] } }] }), json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": "\"Oslo\"}" } }] } }] })]
        } else {
            vec![json!({ "choices": [{ "delta": { "reasoning_content": "Thinking." } }] }), json!({ "choices": [{ "delta": { "content": "Hello" } }] }), json!({ "choices": [{ "delta": { "content": " there." } }] })]
        };
        ("text/event-stream", sse(&parts))
    } else {
        ("application/json", json!({ "echo": body }).to_string())
    };
    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: {ct}\r\nconnection: close\r\n\r\n{text}").as_bytes());
}

// ---------------------------------------------------------------- a fake computer for commands and the Forge

struct Job {
    launch: Launch,
    out: OnOutput,
    exit: Option<OnExit>,
}

#[derive(Default)]
struct Procs {
    jobs: Mutex<BTreeMap<u32, Job>>,
    typed: Arc<Mutex<Vec<String>>>,
    tree_killed: Mutex<Vec<u32>>,
    launched: Mutex<Vec<Launch>>,
    ran: Mutex<Vec<Launch>>,
    alive: Mutex<Vec<u32>>,
    /// What forge.mjs --status prints.
    status: Mutex<String>,
}

struct Typing(u32, Arc<Mutex<Vec<String>>>);
impl JobIn for Typing {
    fn write(&mut self, s: &str) -> Result<(), String> {
        self.1.lock().unwrap().push(s.to_string());
        Ok(())
    }
    fn pid(&self) -> u32 {
        self.0
    }
}

struct FakeOutside(Arc<Procs>);

impl Outside for FakeOutside {
    fn run(&self, _file: &str, _args: &[String], _timeout: Duration) -> Option<String> {
        None
    }
    fn get(&self, _url: &str, _headers: &[(String, String)]) -> Result<WebReply, String> {
        Err("no web here".into())
    }
    fn start_job(&self, l: &Launch, out: OnOutput, on_exit: OnExit) -> Result<Box<dyn JobIn>, String> {
        let mut jobs = self.0.jobs.lock().unwrap();
        let pid = 7000 + jobs.len() as u32;
        jobs.insert(pid, Job { launch: l.clone(), out, exit: Some(on_exit) });
        Ok(Box::new(Typing(pid, self.0.typed.clone())))
    }
    fn kill_tree(&self, pid: u32, _platform: &str) -> bool {
        self.0.tree_killed.lock().unwrap().push(pid);
        if let Some(e) = self.0.jobs.lock().unwrap().get_mut(&pid).and_then(|j| j.exit.take()) {
            std::thread::spawn(move || e(None));
        }
        true
    }
    fn launch(&self, l: &Launch, _on_exit: OnExit) -> Result<u32, String> {
        let mut list = self.0.launched.lock().unwrap();
        list.push(l.clone());
        let pid = 5000 + list.len() as u32;
        self.0.alive.lock().unwrap().push(pid);
        Ok(pid)
    }
    fn alive(&self, pid: u32) -> bool {
        self.0.alive.lock().unwrap().contains(&pid)
    }
    fn kill(&self, pid: u32) {
        self.0.alive.lock().unwrap().retain(|p| *p != pid);
    }
    fn run_in(&self, l: &Launch, _timeout: Option<Duration>) -> (i32, String) {
        self.0.ran.lock().unwrap().push(l.clone());
        if l.args.iter().any(|a| a == "--status") {
            (0, self.0.status.lock().unwrap().clone())
        } else {
            (0, format!("deleted {}\n", l.args.last().cloned().unwrap_or_default()))
        }
    }
}

impl Procs {
    /// The running command prints, then (with Some) ends with that code.
    fn print(&self, pid: u32, text: &str) {
        let jobs = self.jobs.lock().unwrap();
        (jobs[&pid].out)(text.as_bytes());
    }
    fn end(&self, pid: u32, code: i32) {
        let e = self.jobs.lock().unwrap().get_mut(&pid).and_then(|j| j.exit.take());
        if let Some(e) = e {
            e(Some(code));
        }
    }
}

// ---------------------------------------------------------------- a home

struct TestHome {
    root: PathBuf,
    brain: Option<Brain>,
    procs: Arc<Procs>,
}

impl Drop for TestHome {
    fn drop(&mut self) {
        self.brain.take();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TestHome {
    fn b(&self) -> &Brain {
        self.brain.as_ref().unwrap()
    }
    fn lab(&self) -> PathBuf {
        self.root.join("home").join("inn").join("bob").join("lab")
    }
    fn forge(&self) -> PathBuf {
        self.root.join("model-lab")
    }
    fn write(&self, rel: &str, text: &str) {
        let f = self.root.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
    fn post(&self, path: &str, body: Value) -> Reply {
        call(self.b(), "POST", path, Some(body), true)
    }
    fn view(&self) -> Value {
        let r = call(self.b(), "GET", "/api/lab/console", None, true);
        assert_eq!(r.status, 200);
        r.body
    }
    fn texts(&self) -> Vec<String> {
        self.view()["lines"].as_array().unwrap().iter().map(|l| format!("{}|{}", l["ch"].as_str().unwrap(), l["text"].as_str().unwrap())).collect()
    }
    fn send(&self, side: &str, text: &str) -> Reply {
        self.post("/api/lab/console/send", json!({ "side": side, "text": text }))
    }
}

fn home(tag: &str, settings: Value, env: &[(&str, &str)]) -> TestHome {
    let root = std::env::temp_dir().join(format!("ls-console-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::create_dir_all(root.join("model-lab/forge/plans")).unwrap();
    std::fs::create_dir_all(root.join("model-lab/out/forge")).unwrap();
    std::fs::write(root.join("model-lab/forge/forge.mjs"), "// stand-in: never run by the tests\n").unwrap();
    std::fs::write(root.join("config.json"), json!({ "forgeDir": root.join("model-lab").to_string_lossy() }).to_string()).unwrap();
    std::fs::write(root.join("home/inn/bob/settings.json"), serde_json::to_string_pretty(&settings).unwrap()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut m = Machine::test();
    for (k, v) in env {
        m.env.insert(k.to_string(), v.to_string());
    }
    let mut brain = Brain::with_machine(h, m);
    let procs = Arc::new(Procs::default());
    brain.outside = Arc::new(FakeOutside(procs.clone()));
    TestHome { root, brain: Some(brain), procs }
}

fn call(b: &Brain, method: &str, path: &str, body: Option<Value>, local: bool) -> Reply {
    let mut c = Call::get(path);
    c.method = method.into();
    c.body = body;
    c.local = local;
    let groups: Vec<String> = ["forge-console"].iter().map(|s| s.to_string()).collect();
    let r = find(&groups, method, c.path.as_str()).expect("a ported route");
    (r.handle)(b, &c)
}

fn wait_until(what: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !what() {
        assert!(t0.elapsed() < Duration::from_secs(20), "waited too long");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------- the tests

#[test]
fn another_device_watches_and_nothing_runs_until_allowed() {
    let h = home("refused", json!({}), &[]);
    let r = call(h.b(), "POST", "/api/lab/console/send", Some(json!({ "text": "help" })), false);
    assert_eq!((r.status, r.body["error"].clone()), (403, json!("The console only takes commands on this computer itself. Other devices can watch it.")));
    let r = call(h.b(), "GET", "/api/lab/console", None, false);
    assert_eq!((r.body["local"].clone(), r.body["relay"].clone(), r.body["history"].clone()), (json!(false), json!(""), json!({ "server": [], "chat": [] })));
    // Help and status answer while running things is off; anything else is refused, and says so in the Server panel.
    assert_eq!(h.send("server", "help").body, json!({ "ok": true }));
    let r = h.send("server", "health");
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Running things from the console is off. Turn on \"Let the Lab run commands here\" first.")));
    let r = h.send("chat", "hello");
    assert_eq!(r.status, 400);
    let v = h.view();
    assert_eq!(v["talk"].as_array().unwrap().last().unwrap()["who"], "error");
    let t = h.texts();
    assert!(t.contains(&"server|> help".to_string()) && t.contains(&"server|Running things from the console is off. Turn on \"Let the Lab run commands here\" first.".to_string()), "{t:?}");
    assert_eq!(v["history"], json!({ "server": ["help", "health"], "chat": ["hello"] }));
    assert!(h.procs.jobs.lock().unwrap().is_empty());
    // Allowing it is saved in Bob's settings.
    assert_eq!(h.post("/api/lab/console/allow", json!({ "on": true })).body, json!({ "allowed": true }));
    let s: Value = serde_json::from_str(&std::fs::read_to_string(h.root.join("home/inn/bob/settings.json")).unwrap()).unwrap();
    assert_eq!(s["labConsole"], true);
}

#[test]
fn the_relay_records_each_request_and_the_chat_talks_to_the_brain() {
    let fake = fake_brain();
    let h = home("relay", json!({ "labConsole": true }), &[]);
    let r = h.send("server", "health");
    assert_eq!(r.body["error"], "No server is loaded. load <brain> first, or target <link>.");
    assert_eq!(h.send("server", "target http://192.0.2.7:8080").body["error"], "A target is an https link, or http on this computer (127.0.0.1).");
    assert_eq!(h.send("server", &format!("target http://127.0.0.1:{}/", fake.port)).body, json!({ "ok": true }));
    let relay = h.view()["relay"].as_str().unwrap().to_string();
    assert!(relay.starts_with("http://127.0.0.1:"), "{relay}");
    assert_eq!(h.send("server", "health").body, json!({ "status": 200 }));
    // Quotes are the command line's, as in Node, so JSON is typed inside single quotes.
    assert_eq!(h.send("server", "post /tokenize {\"content\":\"hi\"}").body["error"], "That body isn't readable JSON.");
    assert_eq!(h.send("server", "post /tokenize '{\"content\":\"hi\"}'").body, json!({ "status": 200 }));
    let t = h.texts();
    assert!(t.iter().any(|l| l.starts_with("traffic|→ #1 GET /health from you")), "{t:?}");
    assert!(t.iter().any(|l| l == "traffic|← #2 200"), "{t:?}");
    assert!(fake.asked.lock().unwrap().iter().any(|(m, p, b)| m == "POST" && p == "/tokenize" && b == "{\"content\":\"hi\"}"));
    // The traffic log keeps each request and reply.
    let logs: Vec<String> = std::fs::read_dir(h.lab().join("console")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(logs.iter().any(|f| f.starts_with("traffic-") && f.ends_with(".jsonl")), "{logs:?}");

    // The Chat: a streamed reply goes into its turn, thinking apart.
    assert_eq!(h.post("/api/lab/console/setup", json!({ "setup": { "temperature": 0.2, "seed": 5 } })).body["setup"]["seed"], 5);
    assert_eq!(h.send("chat", "hi").body, json!({ "asked": true }));
    wait_until(|| !h.view()["replying"].as_bool().unwrap());
    let talk = h.view()["talk"].clone();
    let last = talk.as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["who"].clone(), last["text"].clone(), last["think"].clone(), last["live"].clone()), (json!("brain"), json!("Hello there."), json!("Thinking."), json!(false)));
    let sent: Value = serde_json::from_str(&fake.asked.lock().unwrap().iter().rev().find(|x| x.1 == "/v1/chat/completions").unwrap().2).unwrap();
    assert_eq!((sent["temperature"].clone(), sent["seed"].clone(), sent["messages"].clone()), (json!(0.2), json!(5), json!([{ "role": "user", "content": "hi" }])));

    // A tool call waits for its answer, typed by the owner; then the brain carries on.
    h.post("/api/lab/console/setup", json!({ "setup": { "tools": "practice" } }));
    h.send("chat", "the weather?");
    wait_until(|| !h.view()["replying"].as_bool().unwrap());
    let v = h.view();
    assert_eq!(v["waiting"], json!(["call-1"]));
    assert_eq!(v["talk"].as_array().unwrap().last().unwrap()["calls"], json!([{ "id": "call-1", "name": "get_weather", "args": "{\"city\":\"Oslo\"}" }]));
    assert_eq!(h.post("/api/lab/console/answer", json!({ "id": "call-1", "text": "sunny" })).body, json!({ "asked": true }));
    wait_until(|| !h.view()["replying"].as_bool().unwrap());
    let v = h.view();
    assert_eq!(v["talk"].as_array().unwrap().last().unwrap()["text"], "It is sunny there.");
    assert_eq!(h.post("/api/lab/console/answer", json!({ "id": "call-1", "text": "again" })).body["error"], "That tool call has its answer already.");
    let sent: Value = serde_json::from_str(&fake.asked.lock().unwrap().iter().rev().find(|x| x.1 == "/v1/chat/completions").unwrap().2).unwrap();
    assert_eq!(sent["tools"].as_array().unwrap().len(), 4);
    assert_eq!(sent["messages"].as_array().unwrap().last().unwrap(), &json!({ "role": "tool", "tool_call_id": "call-1", "name": "get_weather", "content": "sunny" }));
    assert_eq!(h.post("/api/lab/console/newchat", json!({})).body, json!({ "ok": true }));
    assert_eq!(h.view()["talk"], json!([]));

    // Held: a tool's request waits to be read and fixed, then goes as edited.
    assert_eq!(h.post("/api/lab/console/hold", json!({ "on": true })).body, json!({ "hold": true }));
    let url = format!("{relay}/v1/tokenize");
    let tool = std::thread::spawn(move || {
        let mut s = TcpStream::connect(url.trim_start_matches("http://").split('/').next().unwrap()).unwrap();
        let body = "{\"content\":\"a\"}";
        s.write_all(format!("POST /v1/tokenize HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer made-up\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
        let mut back = String::new();
        let _ = s.read_to_string(&mut back);
        back
    });
    wait_until(|| h.view()["pending"].as_array().is_some_and(|p| !p.is_empty()));
    let id = h.view()["pending"][0]["id"].clone();
    assert_eq!(h.post("/api/lab/console/decide", json!({ "id": id, "send": true, "body": "{oops" })).body["error"], "That isn't readable JSON yet. Fix it, or Drop the request.");
    assert_eq!(h.post("/api/lab/console/decide", json!({ "id": id, "send": true, "body": "{\"content\":\"b\"}" })).body, json!({ "ok": true }));
    let back = tool.join().unwrap();
    assert!(back.starts_with("HTTP/1.1 200") && back.contains("echo"), "{back}");
    assert!(fake.asked.lock().unwrap().iter().any(|(_, p, b)| p == "/v1/tokenize" && b == "{\"content\":\"b\"}"));
    let t = h.texts();
    assert!(t.iter().any(|l| l.contains("from a tool (with a key, hidden)")), "{t:?}");
    assert!(!t.iter().any(|l| l.contains("made-up")), "a key never shows");
    assert_eq!(h.post("/api/lab/console/decide", json!({ "id": id, "send": false })).body["error"], "That request isn't held any more.");

    // When the brain is gone, the relay says so, after asking /health.
    let port = fake.port;
    drop(fake);
    h.send("server", "props");
    let t = h.texts();
    assert!(t.iter().any(|l| l.starts_with("traffic|← #") && l.contains("failed")), "{t:?}");
    assert!(t.contains(&"traffic|The server doesn't answer /health.".to_string()), "{t:?}");
    // The relay stops listening when its brain goes.
    let relay_addr = relay.trim_start_matches("http://").to_string();
    drop(h);
    let t0 = Instant::now();
    loop {
        match TcpStream::connect_timeout(&relay_addr.parse().unwrap(), Duration::from_millis(500)) {
            Err(_) => break,
            Ok(_) => {
                assert!(t0.elapsed() < Duration::from_secs(20), "the relay still listens");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    let _ = port;
}

#[test]
fn commands_run_from_the_model_lab_folder_without_keys_and_stop() {
    let h = home("commands", json!({ "labConsole": true }), &[("HF_TOKEN", "made-up-hf-token-0000"), ("RUNPOD_API_KEY", KEY), ("BOB_NODE", "node-here")]);
    h.write("model-lab/tools/hello.mjs", "console.log('hi')\n");
    h.write("model-lab/rent.mjs", "const k = process.env.RUNPOD_API_KEY\n");
    assert_eq!(h.send("server", "node tools/hello.mjs {url}").body["error"], "{url} is the server loaded here, and none is. Load one on the server side first (\"load <brain>\").");
    assert_eq!(h.send("server", "node rent.mjs").body["error"], "rent.mjs can rent a card, so it doesn't run from the command line. Rentals start only from a purchase card.");
    assert_eq!(h.send("server", "node ../elsewhere.mjs").body["error"], "Only scripts in the model-lab folder run here.");
    assert_eq!(h.send("server", "node tools/hello.mjs --fast \"two words\"").body, json!({ "started": "node tools/hello.mjs --fast two words" }));
    let (pid, l) = {
        let jobs = h.procs.jobs.lock().unwrap();
        let (pid, j) = jobs.iter().next().unwrap();
        (*pid, j.launch.clone())
    };
    assert_eq!(l.exe, "node-here");
    assert_eq!(l.args[1..], ["--fast".to_string(), "two words".to_string()]);
    assert_eq!(PathBuf::from(&l.args[0]), h.forge().join("tools").join("hello.mjs"));
    assert_eq!(l.cwd, h.forge());
    assert!(!l.env.contains_key("HF_TOKEN") && !l.env.contains_key("RUNPOD_API_KEY"), "no key reaches a script");
    assert_eq!((l.env["PYTHONUNBUFFERED"].as_str(), l.env["FORCE_COLOR"].as_str()), ("1", "0"));
    assert_eq!(h.view()["job"]["label"], "node tools/hello.mjs --fast two words");
    // With "to the command" unticked, a server command that runs one is refused (Node's quirk: node, python and forge
    // lines still go to the running command).
    assert_eq!(h.post("/api/lab/console/tojob", json!({ "on": false })).body, json!({ "toJob": false }));
    assert_eq!(h.send("server", "pods").body["error"], "node tools/hello.mjs --fast two words is running. One command at a time; stop it first.");
    h.post("/api/lab/console/tojob", json!({}));
    // Output by lines, each to its panel; a part line (a question) shows after half a second.
    h.procs.print(pid, "hello\r\nstep 1/3 loss 0.5\nsaved with key ");
    h.procs.print(pid, "rpa_MADEUP00000000\nGo on? ");
    wait_until(|| h.texts().contains(&"tool|Go on? ".to_string()));
    let t = h.texts();
    assert!(t.contains(&"tool|hello".to_string()) && t.contains(&"model|step 1/3 loss 0.5".to_string()), "{t:?}");
    assert!(t.contains(&"tool|saved with key [hidden]".to_string()), "every line is scrubbed: {t:?}");
    // What's typed while it runs goes to it.
    assert_eq!(h.send("server", "yes").body, json!({ "typed": true }));
    assert_eq!(*h.procs.typed.lock().unwrap(), vec!["yes\n".to_string()]);
    // STOP stops the command and everything it started.
    let r = h.post("/api/lab/console/stop", json!({}));
    assert_eq!(r.body, json!({ "stopped": ["the command"], "cardUp": false }));
    assert_eq!(*h.procs.tree_killed.lock().unwrap(), vec![pid]);
    wait_until(|| h.texts().contains(&"tool|Stopped.".to_string()));
    assert_eq!(h.view()["job"], Value::Null);
    // A command that ends by itself says how.
    h.send("server", "pods");
    let pid2 = *h.procs.jobs.lock().unwrap().keys().last().unwrap();
    let l2 = h.procs.jobs.lock().unwrap()[&pid2].launch.clone();
    assert_eq!(l2.args[1..], ["--status".to_string()]);
    assert_eq!(l2.env.get("RUNPOD_API_KEY").map(String::as_str), Some(KEY), "the Forge has its key");
    assert!(!l2.env.contains_key("HF_TOKEN"));
    h.procs.end(pid2, 3);
    assert!(h.texts().contains(&"server|Finished (exit 3).".to_string()));
    assert_eq!(h.send("server", "forge --kill").body["error"], "Name the pod: \"forge --kill <podId>\". A bare --kill would delete every Forge card.");
    assert_eq!(h.send("server", "rm -rf x").body["error"], "\"rm\" isn't a command here. Type help: server commands, and node, python or forge.");
}

#[test]
fn buttons_setup_and_the_load_window_are_kept_as_node_keeps_them() {
    let h = home("buttons", json!({ "labConsole": true }), &[]);
    assert_eq!(h.post("/api/lab/console/button", json!({ "add": { "label": "", "line": "help" } })).body["error"], "Give the button a name.");
    assert_eq!(h.post("/api/lab/console/button", json!({ "add": { "label": "Q", "line": "a \"b" } })).body["error"], "A quote is left open.");
    let r = h.post("/api/lab/console/button", json!({ "add": { "label": "Health\ncheck", "line": " health ", "side": "model" } }));
    assert_eq!(r.body, json!({ "buttons": [{ "label": "Health check", "side": "chat", "line": "health" }] }));
    let r = h.post("/api/lab/console/button", json!({ "add": { "label": "Help", "line": "help" } }));
    assert_eq!(r.body["buttons"].as_array().unwrap().len(), 2);
    assert_eq!(h.post("/api/lab/console/button", json!({ "press": 1 })).body, json!({ "ok": true }));
    assert_eq!(h.post("/api/lab/console/button", json!({ "remove": 0 })).body, json!({ "buttons": [{ "label": "Help", "side": "server", "line": "help" }] }));
    assert_eq!(h.post("/api/lab/console/button", json!({ "remove": 5 })).body["error"], "There's no such button.");
    assert_eq!(h.view()["buttons"], json!([{ "label": "Help", "side": "server", "line": "help" }]));
    // Set up is cleaned and kept.
    let r = h.post("/api/lab/console/setup", json!({ "setup": { "top_k": 900, "tools": "everything", "think": true } }));
    assert_eq!((r.body["setup"]["top_k"].clone(), r.body["setup"]["tools"].clone(), r.body["setup"]["think"].clone()), (json!(200), json!("none"), json!(true)));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.lab().join("console").join("setup.json")).unwrap()).unwrap();
    assert_eq!(saved["top_k"], 200);
    // The Load window: a brain that isn't here is refused; the context is kept in Set up first.
    assert_eq!(h.post("/api/lab/console/load", json!({ "brain": "nope", "ctx": 4096 })).body["error"], "Pick a brain.");
    assert_eq!(h.post("/api/lab/console/tojob", json!({ "on": false })).body, json!({ "toJob": false }));
    assert_eq!(h.send("server", "status").body, json!({ "ok": true }));
    assert!(h.texts().contains(&"server|Relay: not started.".to_string()), "{:?}", h.texts());
    assert_eq!(h.post("/api/lab/console/clear", json!({})).body, json!({ "cleared": true }));
    assert_eq!(h.view()["lines"], json!([]));
    let r = h.post("/api/lab/console/usebob", json!({}));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Bob has no brain loaded right now. Say anything to him in the chat, then come back.")));
    assert_eq!(h.post("/api/lab/console/usebob", json!({ "on": false })).body, json!({ "bob": false }));
}

#[test]
fn rentals_are_looked_at_taken_over_and_ended_by_name() {
    let h = home("rentals", json!({ "labConsole": true, "labForgeStart": true }), &[("RUNPOD_API_KEY", KEY)]);
    *h.procs.status.lock().unwrap() = "12:00:01 abc123xyz bob-forge-night RUNNING A100 80GB $1.89/h\n12:00:02 zzz999yyy bob-forge-old RUNNING H100 $2.50/h\n12:00:03 qqq111www someone-else RUNNING H100 $2.50/h\n".into();
    h.write("model-lab/out/forge/pod-token-night-run.json", &json!({ "pod": "abc123xyz", "run": "night-run", "started": 1, "price": 1.89, "gpu": "A100 80GB", "token": "made-up-pod-token" }).to_string());
    h.write("home/inn/bob/lab/forge-plans/night.json", &json!({ "run": "night-run", "hours_max": 6, "dollars_max": 20, "rungs": [{ "name": "small" }] }).to_string());
    let r = h.post("/api/lab/console/rentals", json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    let pods = r.body["pods"].as_array().unwrap().clone();
    assert_eq!(pods.len(), 2, "only the Forge's own cards");
    assert_eq!(pods[0]["plan"], json!({ "id": "night", "hours": 6, "dollars": 20, "brains": ["small"], "benchmarkOnly": false }));
    assert_eq!((pods[0]["canTake"].clone(), pods[1]["canTake"].clone()), (json!(true), json!(false)));
    assert_eq!(pods[1]["why"], "This computer has no record of it (it was rented somewhere else), so it can only be ended.");
    assert!(!r.body.to_string().contains("made-up-pod-token"));
    assert!(h.texts().contains(&"server|2 rented cards are up: night-run (A100 80GB, $1.89/h), zzz999yyy (H100, $2.5/h).".to_string()), "{:?}", h.texts());
    // Take over: the caps must be the plan's.
    assert_eq!(h.post("/api/lab/console/rental/takeover", json!({ "pod": "abc123xyz", "hours": 7, "dollars": 20 })).body["error"], "The caps changed since the list was shown. Look again.");
    assert_eq!(h.post("/api/lab/console/rental/takeover", json!({ "pod": "zzz999yyy", "hours": 6, "dollars": 20 })).body["error"], "This computer has no record of it (it was rented somewhere else), so it can only be ended.");
    let r = h.post("/api/lab/console/rental/takeover", json!({ "pod": "abc123xyz", "hours": 6, "dollars": 20 }));
    assert_eq!(r.body, json!({ "started": true, "pod": "abc123xyz", "run": "night-run" }));
    let l = h.procs.launched.lock().unwrap()[0].clone();
    assert_eq!(l.args[1..4], ["--resume".to_string(), "abc123xyz".to_string(), "--plan".to_string()]);
    assert_eq!(PathBuf::from(&l.args[4]), h.lab().join("forge-plans").join("night.json"));
    assert_eq!(l.env.get("RUNPOD_API_KEY").map(String::as_str), Some(KEY));
    let live: Value = serde_json::from_str(&std::fs::read_to_string(h.lab().join("forge-live.json")).unwrap()).unwrap();
    assert_eq!((live["pod"].clone(), live["resumed"].clone(), live["planRun"].clone()), (json!("abc123xyz"), json!(true), json!("night-run")));
    assert_eq!(h.view()["rental"]["running"], true);
    // End another card by its id.
    let r = h.post("/api/lab/console/rental/endpod", json!({ "pod": "zzz999yyy" }));
    assert_eq!(r.body, json!({ "ended": true, "out": "deleted zzz999yyy" }));
    assert_eq!(h.procs.ran.lock().unwrap().last().unwrap().args[1..], ["--kill".to_string(), "zzz999yyy".to_string()]);
    assert_eq!(h.post("/api/lab/console/rental/endpod", json!({ "pod": "zzz999yyy" })).body["error"], "That card isn't in the list. Look for rented cards again.");
    // STOP leaves the rented card up and says so.
    let r = h.post("/api/lab/console/stop", json!({ "what": "all" }));
    assert_eq!(r.body, json!({ "stopped": ["the Forge run"], "cardUp": true }));
    assert!(h.texts().contains(&"server|The rented card is still up, and costs money until it's ended. Nothing watches its caps now. END RENTAL deletes it.".to_string()));
}

#[test]
fn an_open_rental_plan_serves_one_brain_and_waits() {
    let h = home("open-rental", json!({ "labConsole": true }), &[]);
    h.write("model-lab/forge/plans/bench-bobert.json", &json!({ "run": "bench", "gpus": ["A100 80GB", "H100 SXM"], "teacher": "made-up/teacher", "benchmark": { "models": [{ "file": "hf:owner/repo:brain-Q4.gguf", "name": "Small", "nickname": "Pip" }], "brain_engine": { "ref": "abc", "patches": ["one", "pod:two"] } }, "hours_max": 3, "dollars_max": 9 }).to_string());
    let r = call(h.b(), "GET", "/api/lab/console/choices", None, true);
    assert_eq!(r.body["rental"]["brains"], json!([{ "file": "hf:owner/repo:brain-Q4.gguf", "name": "Small", "nickname": "Pip" }]));
    assert_eq!(r.body["rental"]["usual"], json!(["A100 80GB", "H100 SXM"]));
    assert_eq!(r.body["rental"]["engines"][0], json!({ "id": "brainengine", "name": "Brain Engine (Bob's patches)", "from": "bench-bobert" }));
    let r = call(h.b(), "GET", "/api/lab/console/choices", None, false);
    assert_eq!(r.body, json!({ "engines": [], "brains": [], "rental": { "brains": [], "cards": [], "engines": [] } }));
    let form = json!({ "brain": "hf:owner/repo:brain-Q4.gguf", "hours": 2, "dollars": 10, "cards": ["A100 80GB"], "engine": "brainengine" });
    let r = h.post("/api/lab/console/rental/plan", json!({ "form": form }));
    assert_eq!(r.body["problems"], json!(["lab-door.mjs isn't in this model-lab folder yet. Update Bob's source."]));
    h.write("model-lab/lab-door.mjs", "// stand-in\n");
    let r = h.post("/api/lab/console/rental/plan", json!({ "form": form }));
    assert_eq!(r.body["problems"], json!([]), "{}", r.body);
    assert_eq!(r.body["summary"][0], "Brain: Pip (Small)");
    assert!(r.body["card"].is_object(), "{}", r.body);
    let plan: Value = serde_json::from_str(&std::fs::read_to_string(h.lab().join("forge-plans").join("console-rental.json")).unwrap()).unwrap();
    assert_eq!((plan["hours_max"].clone(), plan["gpus"].clone(), plan["teacher"].clone()), (json!(2), json!(["A100 80GB"]), json!("made-up/teacher")));
    assert_eq!(plan["benchmark"]["brain_engine"], json!({ "ref": "abc", "patches": ["one"] }));
    assert!(plan["benchmark"]["commands"][0].as_str().unwrap().starts_with("node lab-door.mjs --file "));
}
