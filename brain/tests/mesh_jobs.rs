// Whole jobs between Mesh devices (mesh_jobs.rs, agent/live/away.rs): two brains in this test, each with a home folder
// of its own and a fake model server, and a network between them made of function calls. Then a scripted device for what
// needs a painter, a dropped line or a refusal. Nothing reaches the internet or reads the real computer.

use lightsmith_brain::agent::live::away::AwayTimes;
use lightsmith_brain::agent::live::Desk;
use lightsmith_brain::mesh_jobs::{self, Mesh, Senders};
use lightsmith_brain::mesh_link::Device;
use lightsmith_brain::outside::{Cut, Opened, Outside, WebReply};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const THERE: &str = "100.64.0.2:7777";

/// A computer with no programs at all.
struct Bare;
impl Outside for Bare {
    fn run(&self, _: &str, _: &[String], _: Duration) -> Option<String> {
        None
    }
    fn get(&self, _: &str, _: &[(String, String)]) -> Result<WebReply, String> {
        Err("no web here".into())
    }
}

/// A model server that gives every request the same answer. Returns its port and what it was sent.
fn model(answer: &'static str, wait: Duration) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || serve(s, answer, wait, &log));
        }
    });
    (port, seen)
}

fn serve(mut s: TcpStream, answer: &str, wait: Duration, log: &Mutex<Vec<Value>>) {
    let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
    let (head, body) = loop {
        let n = s.read(&mut buf).unwrap_or(0);
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&buf[..n]);
        let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&raw[..at]).to_string();
        let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
        if raw.len() >= at + 4 + len {
            break (head, raw[at + 4..at + 4 + len].to_vec());
        }
    };
    if head.contains(" /health") {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 15\r\nconnection: close\r\n\r\n{\"status\":\"ok\"}");
        return;
    }
    log.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
    std::thread::sleep(wait);
    let mut out = String::new();
    for w in answer.split_inclusive(' ') {
        out += &format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": w } }] }));
    }
    out += &format!("data: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }));
    let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len());
}

/// One computer: a brain with its own home folder. The brain's desk ends with the test.
struct Pc {
    root: PathBuf,
    brain: Brain,
    said: Arc<Mutex<Vec<Value>>>,
}
impl Drop for Pc {
    fn drop(&mut self) {
        self.brain.stop();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn pc(tag: &str, answer: &'static str, wait: Duration, share: Value, more: Value) -> Pc {
    let root = std::env::temp_dir().join(format!("ls-mesh-jobs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob/sessions")).unwrap();
    let model_file = root.join("main.gguf");
    std::fs::write(&model_file, b"GGUF").unwrap();
    let mut c = json!({ "remote": { "enabled": true, "passcode": "12345678" }, "models": { "bob": model_file }, "userName": "Sam", "share": share });
    for (k, v) in more.as_object().unwrap() {
        c[k] = v.clone();
    }
    std::fs::write(root.join("config.json"), c.to_string()).unwrap();
    std::fs::write(root.join("home/inn/bob-memory.md"), "- The safe code is 4471\n").unwrap();
    std::fs::write(root.join("home/inn/bob/about-me.md"), "Keeps bees on the roof").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut brain = Brain::with_machine(h, Machine { home_dir: root.join("home"), ..Machine::test() });
    brain.outside = Arc::new(Bare);
    let (port, said) = model(answer, wait);
    brain.agent_engine = Some(port);
    Pc { root, brain, said }
}

fn ask(b: &Brain, method: &str, path: &str, body: Option<Value>) -> Reply {
    let mut c = if method == "GET" { Call::get(path) } else { Call::post(path, body.unwrap_or(json!({}))) };
    c.local = false;
    c.from = "100.64.0.9".into();
    let r = find(&["mesh".to_string()], method, &c.path).unwrap_or_else(|| panic!("{method} {path}"));
    (r.handle)(b, &c)
}

/// Reads what a streamed answer writes, as it is written.
struct Pipe(Receiver<Vec<u8>>, Vec<u8>, Arc<Cut>);
impl Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.1.is_empty() {
            if self.2.is_cut() {
                return Err(std::io::Error::other("cut"));
            }
            match self.0.recv_timeout(Duration::from_millis(20)) {
                Ok(b) => self.1 = b,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.1.len());
        out[..n].copy_from_slice(&self.1[..n]);
        self.1.drain(..n);
        Ok(n)
    }
}

fn opened(r: Reply, cut: &Arc<Cut>) -> Opened {
    let status = r.status;
    let Some(stream) = r.stream.clone() else { return Opened { status, headers: vec![], body: Box::new(std::io::Cursor::new(r.body_bytes())) } };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || stream.run(&mut |b| tx.send(b).is_ok()));
    Opened { status, headers: vec![], body: Box::new(Pipe(rx, vec![], cut.clone())) }
}

type Answer = Box<dyn Fn(&str, &str, Option<&Value>, &Arc<Cut>) -> Result<Opened, String> + Send + Sync>;

/// The network from one computer to a device called Desktop.
struct Net {
    cfg: Value,
    hello: Box<dyn Fn() -> Value + Send + Sync>,
    answer: Answer,
}
impl Mesh for Net {
    fn cfg(&self) -> Value {
        self.cfg.clone()
    }
    fn devices(&self) -> Vec<Device> {
        vec![Device { name: "Desktop".into(), address: THERE.into(), ..Device::default() }]
    }
    fn near(&self, _: &Device) -> bool {
        true
    }
    fn hello(&self, _: &Device, _: bool) -> Value {
        (self.hello)()
    }
    fn call(&self, _: &Device, method: &str, path: &str, body: Option<&Value>, _: Duration, cut: &Arc<Cut>) -> Result<Opened, String> {
        (self.answer)(method, path, body, cut)
    }
    fn name(&self) -> String {
        "Laptop".into()
    }
}

fn times() -> AwayTimes {
    let ms = Duration::from_millis;
    AwayTimes { not_started: ms(1500), quiet: ms(800), again: ms(20), file: [ms(5), ms(5)], ask: ms(200) }
}

fn sending(when: &str) -> Value {
    json!({ "borrow": { "jobs": true, "when": when, "bobs": [{ "name": "Desktop", "address": THERE }] } })
}

fn link(from: &Pc, hello: impl Fn() -> Value + Send + Sync + 'static, answer: Answer) {
    link_with(from, times(), hello, answer);
}
fn link_with(from: &Pc, times: AwayTimes, hello: impl Fn() -> Value + Send + Sync + 'static, answer: Answer) {
    let s = Senders::new(Arc::new(Net { cfg: from.brain.cfg(), hello: Box::new(hello), answer }));
    from.brain.desk().set_senders(Arc::new(s), times);
}

/// Two real brains: everything `from` sends is answered by `to`'s own routes.
fn join(from: &Pc, to: &Pc) {
    let (a, b) = (to.brain.twin(), to.brain.twin());
    let hello = move || {
        let mut h = mesh_jobs::hello(&a);
        h["up"] = json!(true);
        h["device"] = json!("computer");
        h
    };
    // A real turn's first run is slow in a debug build (its word lists are made then), so the waits are the usual ones.
    link_with(from, AwayTimes { ask: Duration::from_millis(200), ..AwayTimes::default() }, hello, Box::new(move |m, p, body, cut| Ok(opened(ask(&b, m, p, body.cloned()), cut))));
}

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn send(d: &Desk, session: &str, text: &str, effort: &str) -> String {
    let r = d.chat(&json!({ "sessionId": session, "text": text, "effort": effort }));
    assert_eq!(r.status, 200, "{}", r.body);
    r.body["jobId"].as_str().unwrap().into()
}
fn job(d: &Desk, id: &str) -> Value {
    d.queue_view().as_array().unwrap().iter().find(|j| j["id"] == id).cloned().unwrap_or(Value::Null)
}
fn ended(d: &Desk, id: &str) -> Value {
    wait_for("the job to end", || Some(job(d, id)).filter(|j| ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or(""))))
}
fn chat(p: &Pc, session: &str) -> Vec<Value> {
    std::fs::read_to_string(p.root.join(format!("home/inn/bob/sessions/{session}.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn until_done(rx: &Receiver<Value>, id: &str) -> Vec<Value> {
    let mut all = Vec::new();
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        let Ok(ev) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        if ev["turnId"] == id {
            all.push(ev.clone());
            if ev["type"] == "done" {
                return all;
            }
        }
    }
    panic!("no end: {all:?}");
}
fn of<'a>(evs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    evs.iter().filter(|e| e["type"] == kind).collect()
}

const FAST: Duration = Duration::from_millis(0);

#[test]
fn a_job_goes_to_the_other_device_and_its_reply_comes_back() {
    let a = pc("a1", "from the laptop", FAST, sending("always"), json!({}));
    let b = pc("b1", "Bees dance to point the way.", FAST, json!({ "takeJobs": true }), json!({ "webSearch": true }));
    join(&a, &b);
    let d = a.brain.desk();
    let rx = d.subscribe();
    let id = send(d, "main", "Explain how bees tell each other where flowers are", "medium");
    let evs = until_done(&rx, &id);
    assert_eq!(of(&evs, "away")[0]["name"], "Desktop");
    assert_eq!(of(&evs, "token").iter().map(|e| e["text"].as_str().unwrap()).collect::<String>(), "Bees dance to point the way.");
    let j = ended(d, &id);
    assert_eq!((j["state"].clone(), j["status"].clone()), (json!("done"), json!("completed")), "{j} {evs:?}");
    assert_eq!(j["delegatedTo"], json!({ "hat": "away", "label": "another Mesh device", "copy": "Desktop", "sent": true }));
    let kept = chat(&a, "main");
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!((kept[1]["content"].clone(), kept[1]["away"].clone()), (json!("Bees dance to point the way."), json!("Desktop")));
    assert!(a.said.lock().unwrap().is_empty(), "this computer's model wasn't used");

    // On the device that did it: only the guest tools, told where the job came from, and nothing of its owner's.
    let sent = b.said.lock().unwrap().clone();
    let first = sent[0].to_string();
    assert!(first.contains("This job came from Laptop, another of Sam's devices"), "{first}");
    for private in ["4471", "bees on the roof", "a1/home"] {
        assert!(!first.contains(private), "{private} went into a guest job: {first}");
    }
    for r in &sent {
        for t in r["tools"].as_array().into_iter().flatten() {
            let n = t["function"]["name"].as_str().unwrap();
            assert!(mesh_jobs::GUEST_TOOLS.contains(&n), "{n} was offered to a guest job");
        }
    }
    assert!(first.contains("\"web_search\"") || first.contains("web"), "{first}");
    let there = b.brain.desk().queue_view();
    assert_eq!(there[0]["text"], "From Laptop: Explain how bees tell each other where flowers are");
    assert_eq!(std::fs::read_dir(b.root.join("home/inn/bob/sessions")).unwrap().count(), 0, "no chat is saved there");
}

/// A Discord channel's request (bots/discord.rs) takes the same guest path, written for strangers.
#[test]
fn a_public_rooms_job_is_shut_in_and_its_talk_stays_for_the_next_one() {
    let a = pc("room1", "The capital is Paris.", FAST, json!({}), json!({ "webSearch": true, "houseStyle": { "images": { "style": "ink wash" } }, "projects": { "secret-bridge": "/nowhere" } }));
    let d = a.brain.desk();
    let room = mesh_jobs::room_chat_id("discord-100000000000000001");
    let guest = json!({ "from": "Discord", "public": true, "tools": ["web_search", "bob_help"] });
    let (id, ahead) = d.guest(&room, "sam (on Discord): capital of France?", &guest);
    assert_eq!((ended(d, &id)["state"].clone(), ahead), (json!("done"), 0));
    let first = a.said.lock().unwrap()[0].clone();
    assert!(first["messages"][0]["content"].as_str().unwrap().contains("Treat it as a stranger's request in a public room"), "{first}");
    for private in ["Sam's", "4471", "bees on the roof", "ink wash", "secret-bridge"] {
        assert!(!first.to_string().contains(private), "{private} went into a public job: {first}");
    }
    let tools: Vec<&str> = first["tools"].as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str()).collect();
    assert_eq!(tools, ["web_search"]);
    // The room's next job reads what was said, in memory only.
    let (id, _) = d.guest(&room, "sam (on Discord): and its river?", &guest);
    ended(d, &id);
    let next = a.said.lock().unwrap().last().unwrap().to_string();
    assert!(next.contains("capital of France?") && next.contains("The capital is Paris."), "{next}");
    assert_eq!(d.guest_chat(&room).len(), 4);
    assert_eq!(std::fs::read_dir(a.root.join("home/inn/bob/sessions")).unwrap().count(), 0, "nothing is saved");
    // Any other guest chat goes when its job ends.
    let (id, _) = d.guest("guest-discord-modcheck", "a flagged message", &json!({ "from": "Discord", "public": true, "tools": [] }));
    ended(d, &id);
    assert!(d.guest_chat("guest-discord-modcheck").is_empty());
    assert!(a.said.lock().unwrap().last().unwrap()["tools"].as_array().is_none_or(|t| t.is_empty()));
}

#[test]
fn only_what_should_go_goes() {
    // "When busy": the first runs here, the second goes while the first is running.
    let a = pc("a2", "from the laptop", Duration::from_millis(1200), sending("busy"), json!({}));
    let b = pc("b2", "from the desktop", FAST, json!({ "takeJobs": true }), json!({}));
    join(&a, &b);
    let d = a.brain.desk();
    let one = send(d, "main", "Explain tides", "medium");
    wait_for("the first to run", || (job(d, &one)["state"] == "working").then_some(()));
    // The same chat, so what comes back must wait for the running job's own save.
    let two = send(d, "main", "Explain rainbows", "medium");
    // Needs this computer: it stays, whatever else is free.
    let three = send(d, "other", "Rename the files in my folder", "medium");
    assert_eq!(ended(d, &two)["delegatedTo"]["copy"], "Desktop");
    assert_eq!(ended(d, &one)["delegatedTo"], Value::Null);
    assert_eq!(ended(d, &three)["delegatedTo"], Value::Null);
    let words = wait_for("both replies in the chat", || Some(chat(&a, "main")).filter(|c| c.iter().filter(|m| m["role"] == "user").count() == 2));
    let all = json!(words).to_string();
    assert!(all.contains("from the laptop") && all.contains("from the desktop"), "{all}");
    assert_eq!(b.said.lock().unwrap().iter().filter(|r| r.to_string().contains("Explain rainbows")).count() > 0, true);
    assert!(!b.said.lock().unwrap().iter().any(|r| r.to_string().contains("Rename the files")));
}

#[test]
fn a_device_says_no_when_it_should() {
    let b = pc("b3", "hello", FAST, json!({ "takeJobs": true }), json!({}));
    let post = |body: Value| ask(&b.brain, "POST", "/api/guest/jobs", Some(body));
    assert_eq!(post(json!({ "need": "nonsense", "text": "x" })).status, 400);
    assert_eq!(post(json!({ "need": "think", "text": "  " })).status, 400);
    // No picture model here: it knows what it can't do.
    let r = post(json!({ "need": "pictures", "text": "a boat" }));
    assert_eq!((r.status, r.body), (409, json!({ "busy": "cant", "need": "pictures" })));
    assert_eq!(mesh_jobs::hello(&b.brain)["jobs"], json!(["room", "chat", "think"]));
    // Unknown jobs, and paths that aren't jobs.
    let id = "00000000-0000-4000-8000-000000000000";
    assert_eq!(ask(&b.brain, "GET", &format!("/api/guest/jobs/{id}/events"), None).status, 404);
    assert_eq!(ask(&b.brain, "GET", &format!("/api/guest/jobs/{id}/file?url=/images/main.png"), None).status, 404);
    assert_eq!(ask(&b.brain, "GET", "/api/guest/jobs/../events", None).status, 404);
    // A message only to keep: saved in that device's own chat, and no model runs.
    let r = post(json!({ "need": "chat", "text": "remember the milk", "from": "Lap<b>top", "answer": false }));
    assert_eq!(r.body, json!({ "saved": true }));
    let kept = chat(&b, &mesh_jobs::kept_chat_id("Lapbtop"));
    assert_eq!((kept[0]["content"].clone(), kept[0]["chatTitle"].clone()), (json!("remember the milk"), json!("From Lapbtop (Mesh)")));
    assert!(b.said.lock().unwrap().is_empty());
    // Accept jobs off, or no passcode on the door: closed.
    let off = pc("b3off", "hello", FAST, json!({ "takeJobs": false }), json!({}));
    assert_eq!(ask(&off.brain, "POST", "/api/guest/jobs", Some(json!({ "need": "think", "text": "x" }))).body, json!({ "busy": "off" }));
    let open = pc("b3open", "hello", FAST, json!({ "takeJobs": true }), json!({ "remote": { "enabled": true } }));
    assert_eq!(ask(&open.brain, "POST", "/api/guest/jobs", Some(json!({ "need": "think", "text": "x" }))).body, json!({ "busy": "off" }));
}

#[test]
fn a_chat_with_a_device_never_runs_here() {
    let a = pc("a4", "from the laptop", FAST, sending("gaming"), json!({}));
    let b = pc("b4", "Hello from the desktop.", FAST, json!({ "takeJobs": true }), json!({}));
    join(&a, &b);
    let d = a.brain.desk();
    let net = mesh_jobs::net_chat_id(THERE);
    let id = send(d, &net, "Hi there", "low");
    let j = ended(d, &id);
    assert_eq!(j["state"], "done", "{j}");
    let said = d.guest_chat(&net);
    assert_eq!(said[1]["content"], "Hello from the desktop.", "{said:?}");
    assert!(chat(&a, &net).is_empty(), "never saved here");
    // The next message carries the chat so far.
    let id = send(d, &net, "And again", "low");
    ended(d, &id);
    assert!(b.said.lock().unwrap().iter().any(|r| r.to_string().contains("Hi there") && r.to_string().contains("And again")));
    // The device keeps its side in a chat of its own.
    let kept = wait_for("the kept chat", || Some(chat(&b, &mesh_jobs::kept_chat_id("Laptop"))).filter(|c| c.len() == 4));
    assert_eq!(kept[1]["content"], "Hello from the desktop.");
    // A device no longer on the list: said in the chat, and this computer's model stays out of it.
    let gone = mesh_jobs::net_chat_id("100.64.0.77:7777");
    let id = send(d, &gone, "Anyone?", "low");
    assert_eq!(ended(d, &id)["state"], "failed");
    assert!(a.said.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------- a scripted device

const JOB: &str = "11111111-2222-4333-8444-555555555555";

fn text(status: u16, t: impl Into<Vec<u8>>) -> Result<Opened, String> {
    Ok(Opened { status, headers: vec![], body: Box::new(std::io::Cursor::new(t.into())) })
}
fn lines(evs: &[Value]) -> String {
    evs.iter().map(|e| format!("data: {e}\n\n")).collect()
}
fn can(jobs: Value) -> impl Fn() -> Value + Send + Sync + 'static {
    move || json!({ "up": true, "takesJobs": true, "jobs": jobs, "jobsBusy": "", "queue": 0 })
}

#[test]
fn files_come_across_and_a_dropped_line_is_picked_up_again() {
    let a = pc("a5", "from the laptop", FAST, sending("gaming"), json!({}));
    let made = PathBuf::from(a.brain.cfg()["painterDir"].as_str().unwrap());
    assert!(made.starts_with(&a.root), "{made:?}");
    std::fs::create_dir_all(&made).unwrap();
    std::fs::write(made.join("boat.png"), b"mine").unwrap();
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = asked.clone();
    link(
        &a,
        can(json!(["pictures"])),
        Box::new(move |m, p, body, _| {
            let mut l = log.lock().unwrap();
            l.push(format!("{m} {p}"));
            let nth = l.iter().filter(|x| x.contains("/file")).count();
            if p == "/api/guest/jobs" {
                assert_eq!(body.unwrap()["need"], "pictures");
                return text(200, json!({ "jobId": JOB }).to_string());
            }
            if p.ends_with("after=0") {
                return text(200, lines(&[json!({ "type": "start", "n": 1 }), json!({ "type": "token", "text": "Here ", "n": 2 })]));
            }
            if p.ends_with("after=2") {
                // Event 2 comes twice: it is heard once.
                return text(200, lines(&[json!({ "type": "token", "text": "Here ", "n": 2 }), json!({ "type": "image", "url": "/images/boat.png", "n": 3 }), json!({ "type": "token", "text": "it is.", "n": 4 }), json!({ "type": "done", "n": 5 })]));
            }
            if p.contains("/file?url=%2Fimages%2Fboat.png") {
                return if nth == 1 { text(500, "") } else { text(200, *b"their boat") };
            }
            text(404, "")
        }),
    );
    let d = a.brain.desk();
    let id = send(d, "main", "Paint a boat", "low");
    assert_eq!(ended(d, &id)["state"], "done");
    let msg = chat(&a, "main").pop().unwrap();
    assert_eq!(msg["content"], "Here it is.");
    assert_eq!(msg["media"][0]["url"], "/images/boat%20(2).png");
    assert_eq!(std::fs::read(made.join("boat (2).png")).unwrap(), b"their boat");
    assert_eq!(std::fs::read(made.join("boat.png")).unwrap(), b"mine", "nothing here is written over");
    assert!(std::fs::read_dir(&made).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().ends_with(".part")));
    assert!(!asked.lock().unwrap().iter().any(|x| x.contains("/stop")), "a finished job isn't told to stop");
}

/// Runs "Paint a boat" against a device that answers a job's events with `evs`; the job, its events and its chat.
fn painted(tag: &str, evs: Vec<Value>) -> (Value, Vec<Value>, Vec<Value>) {
    let a = pc(tag, "from the laptop", FAST, sending("gaming"), json!({}));
    link(&a, can(json!(["pictures"])), Box::new(move |_, p, _, _| if p == "/api/guest/jobs" { text(200, json!({ "jobId": JOB }).to_string()) } else if p.contains("/events") { text(200, lines(&evs)) } else { text(404, "") }));
    let d = a.brain.desk();
    let rx = d.subscribe();
    let id = send(d, "main", "Paint a boat", "low");
    let seen = until_done(&rx, &id);
    let j = ended(d, &id);
    (j, seen, chat(&a, "main"))
}

#[test]
fn a_job_without_its_file_is_not_done() {
    let start = json!({ "type": "start", "n": 1 });
    let done = json!({ "type": "done", "n": 9 });
    let (j, _, _) = painted("a6", vec![start.clone(), json!({ "type": "token", "text": "Done!", "n": 2 }), done.clone()]);
    assert_eq!((j["state"].clone(), j["error"].clone()), (json!("failed"), json!("Desktop finished, but no picture came back")));
    let (j, _, _) = painted("a7", vec![start.clone(), json!({ "type": "image", "url": "/images/boat.png", "n": 2 }), done.clone()]);
    assert_eq!(j["error"], "Desktop made it, but the file didn't come across");
    let (j, evs, _) = painted("a8", vec![start, json!({ "type": "needs-setup", "what": "the picture model", "sizeGB": 6.5, "n": 2 }), done]);
    assert_eq!(j["error"], "Desktop needs the picture model set up first");
    assert!(of(&evs, "error")[0]["text"].as_str().unwrap().contains("(about 6.5 GB)"), "{evs:?}");
}

#[test]
fn a_job_that_never_starts_comes_back_and_one_that_goes_quiet_fails() {
    // Nothing but silence: the job comes home and runs here.
    let (_, evs, _) = painted("a9", vec![]);
    let back = of(&evs, "away");
    assert_eq!(back.last().unwrap()["action"], "back", "{evs:?}");
    // Started, then nothing more.
    let (j, _, words) = painted("a10", vec![json!({ "type": "start", "n": 1 }), json!({ "type": "token", "text": "Half", "n": 2 })]);
    assert_eq!((j["state"].clone(), j["error"].clone()), (json!("failed"), json!("Desktop went quiet partway through")));
    assert_eq!(words[1]["content"], "Half\n\n*(Desktop went quiet partway through.)*");
}

#[test]
fn a_card_is_answered_here_and_stop_reaches_the_other_device() {
    let a = pc("a11", "from the laptop", FAST, sending("gaming"), json!({}));
    let asked = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let log = asked.clone();
    link(
        &a,
        can(json!(["pictures"])),
        Box::new(move |m, p, body, cut| {
            log.lock().unwrap().push((format!("{m} {p}"), body.cloned().unwrap_or_default()));
            if p == "/api/guest/jobs" {
                return text(200, json!({ "jobId": JOB }).to_string());
            }
            if p.contains("/events") {
                let (tx, rx) = mpsc::channel();
                tx.send(lines(&[json!({ "type": "start", "n": 1 }), json!({ "type": "approval", "id": "card-1", "text": "Make it?", "n": 2 })]).into_bytes()).unwrap();
                // Pings, as a waiting device sends them.
                std::thread::spawn(move || while tx.send(b": ping\n\n".to_vec()).is_ok() { std::thread::sleep(Duration::from_millis(50)) });
                return Ok(Opened { status: 200, headers: vec![], body: Box::new(Pipe(rx, vec![], cut.clone())) });
            }
            text(200, "{}")
        }),
    );
    let d = a.brain.desk();
    let rx = d.subscribe();
    let id = send(d, "main", "Paint a boat", "low");
    wait_for("the card", || rx.try_iter().any(|e| e["type"] == "approval" && e["id"] == "card-1").then_some(()));
    assert_eq!(job(d, &id)["status"], "delegated");
    assert_eq!(d.approve(&json!({ "id": "card-1", "allow": true })).status, 200);
    assert_eq!(d.approve(&json!({ "id": "card-2", "allow": true })).status, 404);
    let r = d.queue_button("cancel", &json!({ "id": id }));
    assert_eq!(r.status, 200);
    assert_eq!(ended(d, &id)["state"], "cancelled");
    let l = asked.lock().unwrap();
    assert!(l.iter().any(|(p, b)| p == &format!("POST /api/guest/jobs/{JOB}/approve") && b["id"] == "card-1" && b["allow"] == true));
    assert!(l.iter().any(|(p, _)| p == &format!("POST /api/guest/jobs/{JOB}/stop")));
    assert!(chat(&a, "main")[1]["content"].as_str().unwrap().ends_with("*(Stopped.)*"));
}

#[test]
fn a_job_nobody_can_take_yet_waits_and_then_goes() {
    let a = pc("a12", "from the laptop", FAST, sending("gaming"), json!({}));
    let busy = Arc::new(Mutex::new("busy"));
    let b2 = busy.clone();
    link(
        &a,
        move || json!({ "up": true, "takesJobs": true, "jobs": ["music"], "jobsBusy": *b2.lock().unwrap(), "queue": 0 }),
        Box::new(|_, p, _, _| if p == "/api/guest/jobs" { text(200, json!({ "jobId": JOB }).to_string()) } else { text(200, lines(&[json!({ "type": "start", "n": 1 }), json!({ "type": "done", "n": 2 })])) }),
    );
    let d = a.brain.desk();
    let rx = d.subscribe();
    let id = send(d, "main", "Write a song about rain", "low");
    let note = wait_for("the line that says it waits", || rx.try_iter().find(|e| e["type"] == "busy-note"));
    assert_eq!(note["text"], "This computer can't make music, and no Mesh device that can is free right now. The job waits in Tasks and is sent as soon as one is.");
    assert_eq!(job(d, &id)["state"], "waiting");
    *busy.lock().unwrap() = "";
    let j = ended(d, &id);
    assert_eq!(j["delegatedTo"]["copy"], "Desktop", "{j}");
    assert!(a.said.lock().unwrap().is_empty());
    // No device ever makes 3D models: this computer answers at once, itself.
    let id = send(d, "main", "Sculpt a figurine of a knight", "low");
    assert_eq!(ended(d, &id)["delegatedTo"], Value::Null);
    assert!(!a.said.lock().unwrap().is_empty());
}
