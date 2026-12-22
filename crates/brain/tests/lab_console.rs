// The Forge console (lab_console.rs, lab_console_relay.rs, lab_console_rent.rs) through its routes, as Bob's
// test/run-lab-console-test.js checks it: the command line's rules, what reaches a script, the relay's record of every
// request and reply, Hold each request, the Chat, buttons, logs followed from elsewhere, another device's view, STOP
// and END RENTAL, and rented GPUs looked for, taken over and ended.
//
// This test runs without libtest (harness = false in Cargo.toml) so that its own program can be every outside
// program: copied into a test home as node it is a fake Node that runs the model-lab's scripts by their names (the
// Forge among them: it prints a made-up pod list and "deletes" by printing), and as llama-server it is a fake model
// server on this computer. Nothing is rented and nothing reaches the internet: the rental key is a made-up one, and the
// only Forge here is the fake. Every fake ends by itself when its test home is gone.

use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- the fakes

fn note(dir: &Path, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("fake.log")) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Ends this program when its test home is gone, or after five minutes.
fn heartbeat(dir: &Path) {
    let home = dir.to_path_buf();
    std::thread::spawn(move || {
        let began = Instant::now();
        loop {
            if !home.join("fake.json").exists() || began.elapsed() > Duration::from_secs(300) {
                std::process::exit(9);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}

fn fake_node(dir: &Path) {
    heartbeat(dir);
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let name = argv.first().map(|a| Path::new(a).file_name().unwrap().to_string_lossy().into_owned()).unwrap_or_default();
    let rest = argv[1..].join(" ");
    note(dir, &format!("node\t{name}\t{rest}"));
    let keyed = std::env::vars().any(|(k, _)| k.contains("KEY") || k.contains("TOKEN"));
    let mut out = std::io::stdout();
    match name.as_str() {
        "echo.mjs" => {
            println!("hello from echo {rest}");
            println!("key {} url {}", if keyed { "leaked" } else { "none" }, std::env::var("LAB_URL").unwrap_or_else(|_| "none".into()));
            print!("Type something: ");
            out.flush().unwrap();
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line).unwrap();
            println!("got {}", line.trim());
        }
        "sleep.mjs" => {
            println!("sleeping");
            out.flush().unwrap();
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        "forge.mjs" => {
            let has = std::env::var("RUNPOD_API_KEY").is_ok_and(|k| k == "rk-not-a-real-key");
            if argv.iter().any(|a| a == "--status") {
                println!("forge --status key {}", if has { "yes" } else { "no" });
                println!("10:00:00 abc123def456 bob-forge-riker RUNNING NVIDIA A40 $0.44/h");
                println!("10:00:00 ccc111ccc111 bob-forge-gone RUNNING NVIDIA A40 $0.44/h");
            } else if let Some(i) = argv.iter().position(|a| a == "--kill") {
                println!("10:00:01 deleted {}", argv[i + 1]);
            } else if argv.iter().any(|a| a == "--resume") {
                println!("watching again");
                out.flush().unwrap();
                std::thread::sleep(Duration::from_secs(20));
            }
        }
        _ => {
            eprintln!("no such script");
            std::process::exit(1);
        }
    }
}

/// The fake model server: /health, and chat answers (streamed in three pieces, or whole with a tool call when tools
/// were offered). Every request is noted in got.jsonl.
fn fake_server(dir: &Path) {
    heartbeat(dir);
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let port: u16 = argv.iter().position(|a| a == "--port").and_then(|i| argv.get(i + 1)).and_then(|p| p.parse().ok()).unwrap();
    eprintln!("llama_model_load: loaded the fake");
    let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
    eprintln!("main: server is listening on http://127.0.0.1:{port}");
    for s in l.incoming().flatten() {
        let dir = dir.to_path_buf();
        std::thread::spawn(move || serve_one(&dir, s));
    }
}

fn serve_one(dir: &Path, mut s: TcpStream) {
    let mut buf = vec![];
    let mut b = [0u8; 8192];
    let (head, mut body) = loop {
        let n = s.read(&mut b).unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&b[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break (String::from_utf8_lossy(&buf[..i]).into_owned(), buf[i + 4..].to_vec());
        }
    };
    let low = head.to_ascii_lowercase();
    let len: usize = low.lines().find_map(|l| l.strip_prefix("content-length:")).map(|v| v.trim().parse().unwrap()).unwrap_or(0);
    while body.len() < len {
        let n = s.read(&mut b).unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&b[..n]);
    }
    let url = head.split_whitespace().nth(1).unwrap_or("/").to_string();
    let auth = head.lines().find(|l| l.to_ascii_lowercase().starts_with("authorization:")).map(|l| l["authorization:".len()..].trim().to_string()).unwrap_or_default();
    let text = String::from_utf8_lossy(&body).into_owned();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("got.jsonl")) {
        let _ = writeln!(f, "{}", json!({ "url": url, "body": text, "auth": auth }));
    }
    if url == "/health" {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 15\r\nconnection: close\r\n\r\n{\"status\":\"ok\"}");
        return;
    }
    let j: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    if j["stream"] == json!(true) {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n");
        for w in ["Hel", "lo ", "there"] {
            let d = format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": w } }] }));
            let _ = s.write_all(format!("{:x}\r\n{d}\r\n", d.len()).as_bytes());
            std::thread::sleep(Duration::from_millis(5));
        }
        let d = "data: [DONE]\n\n";
        let _ = s.write_all(format!("{:x}\r\n{d}\r\n0\r\n\r\n", d.len()).as_bytes());
        return;
    }
    let first = j["messages"][0]["content"].as_str().unwrap_or("");
    let calls = if j.get("tools").is_some() { json!([{ "function": { "name": "web_search", "arguments": "{\"q\":\"x\"}" } }]) } else { json!([]) };
    let a = json!({ "choices": [{ "message": { "content": format!("answer to {first}"), "tool_calls": calls } }] }).to_string();
    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{a}", a.len()).as_bytes());
}

// ---------------------------------------------------------------- the test home

struct Home_ {
    root: PathBuf,
    tools: PathBuf,
    forge: PathBuf,
    brain: Brain,
}

fn p(x: &Path) -> String {
    x.to_string_lossy().into_owned()
}

fn home() -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-console {}", std::process::id())); // a space in the path on purpose
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let tools = home.join("brain-engine");
    std::fs::create_dir_all(home.join("inn").join("bob")).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let me = std::env::current_exe().unwrap();
    for n in ["llama-server", "node"] {
        std::fs::copy(&me, tools.join(format!("{n}{ext}"))).unwrap();
    }
    std::fs::write(tools.join("fake.json"), "{}").unwrap();
    let forge = home.join("model-lab");
    std::fs::create_dir_all(forge.join("forge").join("plans")).unwrap();
    std::fs::create_dir_all(forge.join("out").join("forge")).unwrap();
    std::fs::write(forge.join("forge").join("forge.mjs"), "// the fake Node plays the Forge\n").unwrap();
    std::fs::write(forge.join("echo.mjs"), "// echo\n").unwrap();
    std::fs::write(forge.join("sleep.mjs"), "// sleep\n").unwrap();
    std::fs::write(forge.join("renter.mjs"), "const k = process.env.RUNPOD_API_KEY; fetch('https://rest.runpod.io/v1/pods');\n").unwrap();
    std::fs::create_dir_all(home.join("own")).unwrap();
    std::fs::write(home.join("own").join("q.gguf"), "GGUF").unwrap();
    let cfg = json!({
        "labEngine": "brainengine", "forgeDir": p(&forge),
        "ownModels": [{ "id": "own-qwen3-4b", "name": "Qwen3 4B", "gguf": p(&home.join("own").join("q.gguf")) }],
    });
    std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
    std::fs::write(home.join("inn").join("bob").join("settings.json"), "{}").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(p(&root.join("config.json"))),
        "BOB_AGENT_DIR" => Some(p(&home)),
        _ => None,
    })
    .unwrap();
    let mut m = Machine { home_dir: home.clone(), ..Machine::test() };
    if cfg!(windows) {
        m.platform = "win32".into();
    }
    m.env.insert("BOB_NODE".into(), p(&tools.join(format!("node{ext}"))));
    m.env.insert("BOB_RENT_KEYS".into(), "env".into());
    m.env.insert("RUNPOD_API_KEY".into(), "rk-not-a-real-key".into());
    m.env.insert("HF_TOKEN".into(), "hf-not-a-real-token".into());
    let brain = Brain::with_machine(h, m);
    Home_ { root, tools, forge, brain }
}

impl Home_ {
    fn call(&self, method: &str, path: &str, body: Value, local: bool) -> Reply {
        let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
        let (bare, _) = path.split_once('?').unwrap_or((path, ""));
        let r = find(&groups, method, bare).unwrap_or_else(|| panic!("a ported route: {method} {path}"));
        let mut c = if method == "GET" { Call::get(path) } else { Call::post(path, body) };
        c.local = local;
        (r.handle)(&self.brain, &c)
    }
    fn post(&self, path: &str, body: Value) -> Reply {
        self.call("POST", path, body, true)
    }
    fn send(&self, side: &str, text: &str) -> Reply {
        self.post("/api/lab/console/send", json!({ "side": side, "text": text }))
    }
    fn view(&self) -> Value {
        self.call("GET", "/api/lab/console?since=0", json!({}), true).body
    }
    /// The record's text, of one readout or all.
    fn text(&self, ch: &str) -> String {
        let v = self.view();
        v["lines"].as_array().unwrap().iter().filter(|l| ch.is_empty() || l["ch"] == ch).map(|l| format!("{}{}", l["text"].as_str().unwrap(), if l["nl"] == json!(true) { "\n" } else { "" })).collect()
    }
    fn until(&self, what: &str, ok: impl Fn(&Home_) -> bool) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            if ok(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        panic!("waited too long for {what}; the record:\n{}", self.text(""));
    }
    fn got(&self) -> Vec<Value> {
        std::fs::read_to_string(self.tools.join("got.jsonl")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    fn nodes(&self) -> Vec<String> {
        std::fs::read_to_string(self.tools.join("fake.log")).unwrap_or_default().lines().filter(|l| l.starts_with("node\t")).map(String::from).collect()
    }
    fn console_dir(&self) -> PathBuf {
        self.brain.lab.console(&self.brain).dir().to_path_buf()
    }
    fn lab_dir(&self) -> PathBuf {
        self.console_dir().parent().unwrap().to_path_buf()
    }
}

fn err(r: &Reply) -> String {
    r.body["error"].as_str().unwrap_or("").to_string()
}

/// A raw HTTP request (what a tool sends to the relay): the status and the body.
fn http(url: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut h = format!("{method} {path} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
    for (k, v) in headers {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    s.write_all(h.as_bytes()).unwrap();
    s.write_all(body.as_bytes()).unwrap();
    let mut got = vec![];
    s.read_to_end(&mut got).unwrap();
    let t = String::from_utf8_lossy(&got).into_owned();
    let (head, rest) = t.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = String::new();
        let mut r = rest;
        while let Some((size, after)) = r.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if n == 0 {
                break;
            }
            out.push_str(&after[..n]);
            r = &after[n + 2..];
        }
        out
    } else {
        rest.to_string()
    };
    (status, body)
}

// ---------------------------------------------------------------- the test

fn the_console() {
    let h = home();

    // help works with the switch off; running doesn't
    assert_eq!(h.send("server", "help").status, 200);
    assert!(h.text("server").contains("load <brain>"));
    let r = h.send("tool", "node echo.mjs");
    assert!(err(&r).contains("Let the Lab run commands here"), "{}", err(&r));
    assert_eq!(h.view()["allowed"], false);
    assert_eq!(h.post("/api/lab/console/allow", json!({ "on": true })).body["allowed"], true);

    // the command line's refusals, in words, with what was typed shown above
    for (line, why) in [
        ("node ../outside.mjs", "Only scripts in the model-lab"),
        ("node nope.mjs", "isn't in the model-lab"),
        ("node renter.mjs", "can rent a card"),
        ("node forge/forge.mjs --plan p.json", "never rents from here"),
        ("forge --plan p.json", "purchase card"),
        ("forge --resume abc123 --plan p.json", "purchase card"),
        ("forge --kill", "bare --kill would delete every Forge card"),
        ("forge --kill ../x", "isn't a pod id"),
        ("node echo.mjs --url {url}", "{url} is the server loaded here"),
        ("cmd /c dir", "isn't a command here"),
    ] {
        let r = h.send("tool", line);
        assert_eq!(r.status, 400, "{line}");
        assert!(err(&r).contains(why), "{line}: {}", err(&r));
    }
    assert!(h.text("").contains("> cmd /c dir"));

    // a command runs, shows its lines (a question waiting for an answer too), takes typed input, and finishes
    assert_eq!(h.send("tool", "node echo.mjs one").body["started"], "node echo.mjs one");
    h.until("the question", |h| h.text("tool").contains("Type something:"));
    assert!(h.text("tool").contains("hello from echo one"));
    assert!(h.text("tool").contains("key none url none"), "no key or token reached the script");
    // While it runs, what's typed goes to it ("to the command" is on); with that off, a second command is refused.
    h.post("/api/lab/console/tojob", json!({ "on": false }));
    assert!(err(&h.send("server", "pods")).contains("One command at a time"));
    h.post("/api/lab/console/tojob", json!({ "on": true }));
    h.send("tool", "yes please");
    h.until("the command's end", |h| h.view()["job"].is_null());
    let t = h.text("tool");
    assert!(t.contains("> yes please") && t.contains("got yes please") && t.contains("Finished (exit 0)."), "{t}");

    // Stop ends a running command and everything it started
    h.send("tool", "node sleep.mjs");
    h.until("sleeping", |h| h.text("tool").contains("sleeping"));
    assert_eq!(h.send("tool", "stop").body["stopped"], true);
    h.until("the stop", |h| h.view()["job"].is_null());
    assert!(h.text("tool").contains("Stopped."));

    // the Forge's own word gets the rental key, and its lines go to the server side
    h.send("server", "pods");
    h.until("pods", |h| h.view()["job"].is_null());
    assert!(h.text("server").contains("forge --status key yes"), "{}", h.text("server"));
    assert!(err(&h.send("server", "kill")).contains("Name the pod"));

    // loading a model here
    let cfgf = h.root.join("home").join("inn").join("bob").join("settings.json");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&cfgf).unwrap()).unwrap();
    let mut light = saved.clone();
    light["session"] = json!("light");
    std::fs::write(&cfgf, light.to_string()).unwrap();
    let g = err(&h.send("server", "load qwen"));
    assert!(g.contains("Gaming is on"), "{g}");
    std::fs::write(&cfgf, saved.to_string()).unwrap();
    assert!(err(&h.send("server", "load nothing")).contains("No brain here is called"));
    let r = h.send("server", "load qwen --ctx 16384");
    assert_eq!(r.body["loaded"], "Qwen3 4B", "{:?}", r.body);
    let v = h.view();
    assert_eq!(v["server"]["state"], "up");
    assert_eq!(v["server"]["ctx"], 16384);
    assert!(h.text("server").contains("$ llama-server -m ") && h.text("server").contains("-c 16384"));
    h.until("the server's own lines", |h| h.text("server").contains("llama_model_load: loaded the fake"));
    let relay = v["relay"].as_str().unwrap().to_string();
    assert!(relay.starts_with("http://127.0.0.1:"), "the relay is on this computer only");

    // the relay: a tool's request and the reply, both on the record, the key never shown
    let (st, body) = http(&relay, "POST", "/v1/chat/completions", &[("content-type", "application/json"), ("authorization", "Bearer abcdefabcdef")], &json!({ "messages": [{ "role": "user", "content": "ping" }], "tools": [{}] }).to_string());
    assert_eq!(st, 200);
    let j: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(j["choices"][0]["message"]["content"], "answer to ping");
    assert_eq!(h.got().last().unwrap()["auth"], "Bearer abcdefabcdef", "the key still reaches the server");
    let tr = h.text("traffic");
    assert!(tr.contains("POST /v1/chat/completions from a tool (with a key, hidden)") && tr.contains("\"content\": \"ping\""), "{tr}");
    assert!(tr.contains(" 200\n") && tr.contains("answer to ping") && tr.contains("[calls web_search({\"q\":\"x\"})]"), "{tr}");
    assert!(!h.text("").contains("abcdefabcdef"));
    let talk = h.view()["talk"].clone();
    let to_tool = talk.as_array().unwrap().iter().find(|t| t["to"].as_str().is_some_and(|x| !x.is_empty())).unwrap().clone();
    assert_eq!((to_tool["text"].clone(), to_tool["calls"][0]["name"].clone(), to_tool["live"].clone()), (json!("answer to ping"), json!("web_search"), json!(false)));
    h.brain.lab.console(&h.brain).flush();
    let traffic = std::fs::read_dir(h.console_dir()).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("traffic-")).unwrap();
    let log = std::fs::read_to_string(traffic.path()).unwrap();
    assert!(log.contains("\"dir\":\"back\"") && !log.contains("abcdefabcdef"));

    // Hold each request: read it, fix it, send it; or drop it
    h.send("server", "hold on");
    let r2 = relay.clone();
    let held = std::thread::spawn(move || http(&r2, "POST", "/v1/chat/completions", &[("content-type", "application/json")], &json!({ "messages": [{ "role": "user", "content": "wrong" }] }).to_string()));
    h.until("a held request", |h| h.view()["pending"].as_array().is_some_and(|p| p.len() == 1));
    let p1 = h.view()["pending"][0].clone();
    assert_eq!(p1["method"], "POST");
    assert!(!h.got().iter().any(|g| g["body"].as_str().unwrap().contains("wrong")), "held: the server hasn't got it");
    assert!(err(&h.post("/api/lab/console/decide", json!({ "id": p1["id"], "send": true, "body": "{oops" }))).contains("readable JSON"));
    h.post("/api/lab/console/decide", json!({ "id": p1["id"], "send": true, "body": json!({ "messages": [{ "role": "user", "content": "fixed" }] }).to_string() }));
    let (_, hb) = held.join().unwrap();
    assert!(hb.contains("answer to fixed"));
    assert!(h.text("traffic").contains("sent as edited"));
    let r3 = relay.clone();
    let dropped = std::thread::spawn(move || http(&r3, "POST", "/v1/chat/completions", &[("content-type", "application/json")], "{\"messages\":[]}").0);
    h.until("a second held request", |h| h.view()["pending"].as_array().is_some_and(|p| p.len() == 1));
    let id = h.view()["pending"][0]["id"].clone();
    h.post("/api/lab/console/decide", json!({ "id": id, "send": false }));
    assert_eq!(dropped.join().unwrap(), 499);
    assert!(h.text("traffic").contains("dropped"));
    h.send("server", "hold off");

    // the server side asks the server through the relay
    h.send("server", "health");
    assert!(h.text("traffic").contains("GET /health from you") && h.text("traffic").contains("\"status\": \"ok\""));
    assert!(err(&h.send("server", "post /tokenize {bad")).contains("readable JSON"));

    // the Chat: Set up's dials go with each request, the reply streams into its turn
    h.post("/api/lab/console/setup", json!({ "setup": { "system": "Be brief.", "temperature": 0.3 } }));
    let setup: Value = serde_json::from_str(&std::fs::read_to_string(h.console_dir().join("setup.json")).unwrap()).unwrap();
    assert_eq!(setup["temperature"], 0.3);
    let rev0 = h.view()["talkRev"].as_u64().unwrap();
    assert_eq!(h.send("chat", "hi").body["asked"], true);
    h.until("the reply", |h| h.view()["replying"] == false);
    let v = h.view();
    let talk = v["talk"].as_array().unwrap();
    assert!(talk.iter().any(|t| t["who"] == "you" && t["text"] == "hi"));
    let last = talk.iter().rev().find(|t| t["who"] == "brain" && t["to"] == "").unwrap();
    assert_eq!(last["text"], "Hello there");
    assert!(v["talkRev"].as_u64().unwrap() > rev0);
    let sent: Value = serde_json::from_str(h.got().last().unwrap()["body"].as_str().unwrap()).unwrap();
    assert_eq!((sent["messages"][0]["content"].clone(), sent["temperature"].clone(), sent["stream"].clone()), (json!("Be brief."), json!(0.3), json!(true)));
    let rev = v["talkRev"].clone();
    assert!(h.call("GET", &format!("/api/lab/console?since=0&talk={rev}"), json!({}), true).body.get("talk").is_none(), "the chat comes only when it changed");
    // a tool call: the Chat never runs it; what's typed next is the tool's answer, and it carries on
    h.post("/api/lab/console/setup", json!({ "setup": { "stream": false, "tools": "practice" } }));
    h.send("chat", "weather in Paris?");
    h.until("the reply with a call", |h| h.view()["replying"] == false);
    let v = h.view();
    assert_eq!(v["waiting"].as_array().unwrap().len(), 1);
    let sent: Value = serde_json::from_str(h.got().last().unwrap()["body"].as_str().unwrap()).unwrap();
    assert_eq!(sent["tools"].as_array().unwrap().len(), 4);
    let call_id = v["waiting"][0].clone();
    h.send("chat", "sunny, 21 degrees");
    h.until("the reply after the answer", |h| h.view()["replying"] == false && h.got().last().unwrap()["body"].as_str().unwrap().contains("sunny"));
    let sent: Value = serde_json::from_str(h.got().last().unwrap()["body"].as_str().unwrap()).unwrap();
    let tool_msg = sent["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap().clone();
    assert_eq!((tool_msg["content"].clone(), tool_msg["tool_call_id"].clone()), (json!("sunny, 21 degrees"), call_id));
    assert!(sent["messages"].as_array().unwrap().iter().any(|m| m["role"] == "assistant" && m["tool_calls"][0]["function"]["name"] == "web_search"));
    h.post("/api/lab/console/setup", json!({ "setup": { "stream": true, "tools": "none" } }));
    h.post("/api/lab/console/newchat", json!({}));
    assert_eq!(h.view()["talk"], json!([]));

    // a script gets the relay as {url} and LAB_URL
    h.send("tool", "node echo.mjs {url}");
    h.until("the url", |h| h.text("tool").contains(&format!("url {relay}")));
    assert!(h.text("tool").contains(&format!("hello from echo {relay}")));
    h.send("tool", "x");
    h.until("its end", |h| h.view()["job"].is_null());

    // a printed key shape is hidden
    h.brain.lab.console(&h.brain).push("tool", &format!("token={}", "a1b2c3d4".repeat(4)), true, "");
    assert!(h.text("tool").contains("[hidden]") && !h.text("tool").contains("a1b2c3d4a1b2c3d4"));

    // buttons
    assert!(err(&h.post("/api/lab/console/button", json!({ "add": { "label": "", "line": "x" } }))).contains("name"));
    assert!(err(&h.post("/api/lab/console/button", json!({ "add": { "label": "x", "line": "" } }))).contains("command"));
    h.post("/api/lab/console/button", json!({ "add": { "label": "Health", "side": "server", "line": "health" } }));
    let before = h.got().len();
    h.post("/api/lab/console/button", json!({ "press": 0 }));
    assert_eq!(h.got().len(), before + 1);
    assert_eq!(h.view()["buttons"][0]["label"], "Health");
    h.post("/api/lab/console/button", json!({ "remove": 0 }));
    assert_eq!(h.view()["buttons"], json!([]));

    // target: an https link, or http on this computer
    assert!(err(&h.send("server", "target http://example.com")).contains("https link"));
    assert_eq!(h.send("server", "target https://abc-8001.proxy.example.net").status, 200);
    assert_eq!(h.view()["target"], "https://abc-8001.proxy.example.net");
    h.send("server", "target off");

    // unload
    h.send("server", "unload");
    assert_eq!(h.view()["server"]["state"], "off");
    assert!(err(&h.send("chat", "hello")).contains("Load model locally"));
    let talk = h.view()["talk"].clone();
    assert_eq!(talk.as_array().unwrap().last().unwrap()["who"], "error", "a Chat that can't ask says why in the Chat");

    // logs written elsewhere: a Forge run started from a terminal shows here too, server and model lines apart
    let flog = h.forge.join("out").join("forge").join("forge-2026-11-15T10-00-00.log");
    std::fs::write(&flog, "10:00:01 rented A40: pod abc123, $0.44/h, in EU\n  step 10/900 loss 2.1\n").unwrap();
    h.view();
    assert!(h.text("server").contains("rented A40") && h.text("model").contains("step 10/900 loss 2.1") && h.text("tool").contains("following Forge run"));
    std::fs::OpenOptions::new().append(true).open(&flog).unwrap().write_all(b"  step 20/900 loss 1.9\n").unwrap();
    assert!(h.text("model").contains("step 20/900 loss 1.9"), "and keeps following it as it grows");
    assert!(h.send("server", "watch").body["logs"].as_u64().unwrap() >= 1);

    // another device: watch only, no folders, nothing held, no commands
    h.brain.lab.console(&h.brain).push("tool", &format!("wrote {}", p(&h.root.join("secret-folder").join("file.txt"))), true, "");
    let remote = h.call("GET", "/api/lab/console?since=0", json!({}), false).body;
    assert_eq!(remote["local"], false);
    let rl = remote["lines"].to_string();
    assert!(rl.contains("\u{2026}/file.txt") && !rl.contains("secret-folder"));
    assert_eq!((remote["relay"].clone(), remote["brains"].clone()), (json!(""), json!([])));
    assert_eq!(h.call("POST", "/api/lab/console/send", json!({ "side": "tool", "text": "help" }), false).status, 403);
    let ch = h.call("GET", "/api/lab/console/choices", json!({}), false).body;
    assert_eq!((ch["brains"].clone(), ch["rental"]["brains"].clone()), (json!([]), json!([])));
    let ch = h.call("GET", "/api/lab/console/choices", json!({}), true).body;
    assert_eq!(ch["brains"][0]["id"], "own-qwen3-4b");

    // STOP with nothing running; a rented model's door is used when nothing is loaded here
    let s = h.post("/api/lab/console/stop", json!({ "what": "all" })).body;
    assert_eq!(s["cardUp"], false);
    let con = h.brain.lab.console(&h.brain);
    std::fs::write(con.door_file(), json!({ "url": "http://127.0.0.1:5999", "name": "28Bob", "pid": std::process::id() }).to_string()).unwrap();
    assert_eq!(con.target_url(), "http://127.0.0.1:5999");
    assert!(h.view()["target"].as_str().unwrap().contains("28Bob on the rented card"));
    std::fs::write(con.door_file(), json!({ "url": "http://example.com:80", "name": "x", "pid": std::process::id() }).to_string()).unwrap();
    assert!(con.door().is_none(), "a door that isn't on this computer is never used");

    // rented GPUs: looked for (read-only), taken over (nothing new rented), ended one by one by name
    let fo = h.forge.join("out").join("forge");
    std::fs::write(fo.join("pod-token-riker-interp.json"), json!({ "pod": "abc123def456", "token": "SECRET-TOKEN", "started": 1000, "price": 0.44, "run": "riker-interp", "gpu": "NVIDIA A40" }).to_string()).unwrap();
    std::fs::write(h.forge.join("forge").join("plans").join("riker-interp.json"), json!({ "run": "riker-interp", "hours_max": 2, "dollars_max": 1.5, "rungs": [] }).to_string()).unwrap();
    std::fs::remove_file(&flog).unwrap();
    let look = h.post("/api/lab/console/rentals", json!({})).body;
    let pods = look["pods"].as_array().unwrap().clone();
    assert_eq!(pods.len(), 2, "{look}");
    let rk = pods.iter().find(|x| x["pod"] == "abc123def456").unwrap();
    assert_eq!((rk["run"].clone(), rk["canTake"].clone(), rk["plan"]["hours"].clone()), (json!("riker-interp"), json!(true), json!(2)));
    assert!(rk["plan"].get("file").is_none(), "the plan's folder isn't shown");
    let gone = pods.iter().find(|x| x["pod"] == "ccc111ccc111").unwrap();
    assert!(gone["canTake"] == false && gone["why"].as_str().unwrap().contains("only be ended"));
    assert!(!look.to_string().contains("SECRET"));
    assert!(h.nodes().last().unwrap().ends_with("--status"));
    assert!(err(&h.post("/api/lab/console/rental/takeover", json!({ "pod": "abc123def456", "hours": 2, "dollars": 1.5 }))).contains("Starting Forge runs from the Lab is off"));
    h.post("/api/lab/forge/allow", json!({ "on": true }));
    assert!(err(&h.post("/api/lab/console/rental/takeover", json!({ "pod": "abc123def456", "hours": 3, "dollars": 1.5 }))).contains("caps changed"));
    let tk = h.post("/api/lab/console/rental/takeover", json!({ "pod": "abc123def456", "hours": 2, "dollars": 1.5 }));
    assert_eq!(tk.body["started"], true, "{:?}", tk.body);
    h.until("the Forge watching again", |h| h.nodes().iter().any(|n| n.contains("--resume abc123def456 --plan")));
    let live: Value = serde_json::from_str(&std::fs::read_to_string(h.lab_dir().join("forge-live.json")).unwrap()).unwrap();
    assert_eq!((live["pod"].clone(), live["resumed"].clone(), live["hours"].clone()), (json!("abc123def456"), json!(true), json!(2)));
    assert!(!h.nodes().iter().any(|n| n.contains("--plan") && !n.contains("--resume")), "nothing new was rented");
    assert!(err(&h.post("/api/lab/console/rental/takeover", json!({ "pod": "abc123def456", "hours": 2, "dollars": 1.5 }))).contains("already going"));
    let end = h.post("/api/lab/console/rental/endpod", json!({ "pod": "ccc111ccc111" }));
    assert_eq!(end.body["ended"], true, "{:?}", end.body);
    assert!(h.nodes().last().unwrap().ends_with("--kill ccc111ccc111"));
    assert!(err(&h.post("/api/lab/console/rental/endpod", json!({ "pod": "zzz999zzz999" }))).contains("isn't in the list"));
    // STOP leaves the rented GPU up and says so; END RENTAL ends only its own pod, and closes the door
    std::fs::write(con.door_file(), json!({ "url": "http://127.0.0.1:5999", "name": "28Bob", "pid": std::process::id() }).to_string()).unwrap();
    let s = h.post("/api/lab/console/stop", json!({ "what": "all" })).body;
    assert_eq!(s["cardUp"], true, "{s}");
    assert!(s["stopped"].as_array().unwrap().contains(&json!("the Forge run")));
    assert!(h.text("server").contains("still up, and costs money"));
    assert!(!h.nodes().iter().any(|n| n.contains("--kill abc123def456")), "STOP never ends a rental");
    let e = h.post("/api/lab/console/rental/end", json!({}));
    assert_eq!(e.body["pod"], true, "{:?}", e.body);
    h.until("END RENTAL's kill", |h| h.nodes().iter().any(|n| n.ends_with("--kill abc123def456")));
    assert!(!con.door_file().exists());
    assert!(!h.nodes().iter().any(|n| n.ends_with("--kill") || n.ends_with("--kill ")), "never a bare --kill");

    // Open rental: a plan and its purchase card, never a rental
    std::fs::write(h.forge.join("lab-door.mjs"), "// stand-in\n").unwrap();
    std::fs::write(h.forge.join("forge").join("plans").join("bench-bobert.json"), json!({ "run": "bench-bobert", "benchmark_only": true, "gpus": ["NVIDIA A40"], "hours_max": 4, "dollars_max": 12, "rungs": [], "benchmark": { "models": [{ "name": "35Bob", "file": "hf:MouseWurX/35Bob-Bobert:35Bob-Q4_K_M.gguf" }] } }).to_string()).unwrap();
    let plan = h.post("/api/lab/console/rental/plan", json!({ "form": { "brain": "hf:MouseWurX/35Bob-Bobert:35Bob-Q4_K_M.gguf", "cards": ["NVIDIA A40"], "hours": 1, "dollars": 2 } }));
    assert_eq!(plan.body["problems"], json!([]), "{:?}", plan.body);
    assert!(plan.body["card"].is_object());
    let kills = h.nodes().len();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(h.nodes().len(), kills, "making the plan started nothing");

    // the switch off stops what runs, and running is refused again
    h.post("/api/lab/console/allow", json!({ "on": false }));
    assert!(err(&h.send("tool", "node echo.mjs")).contains("Let the Lab run commands here"));

    h.brain.lab.console(&h.brain).stop_all();
    let _ = std::fs::remove_file(h.tools.join("fake.json"));
    std::thread::sleep(Duration::from_millis(200));
    let _ = std::fs::remove_dir_all(&h.root);
}

fn main() {
    let exe = std::env::current_exe().unwrap();
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = exe.parent().unwrap().to_path_buf();
    if stem == "node" {
        fake_node(&dir);
        return;
    }
    if stem == "llama-server" {
        fake_server(&dir);
        return;
    }
    let only: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
    let tests: [(&str, fn()); 1] = [("the Forge console", the_console)];
    let mut failed = 0;
    for (name, f) in tests {
        if !only.is_empty() && !only.iter().any(|o| name.contains(o.as_str())) {
            continue;
        }
        match std::panic::catch_unwind(f) {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed += 1;
            }
        }
    }
    if failed > 0 {
        std::process::exit(1);
    }
}
