//! Jobs on rented GPUs and pay-per-answer services (src/rental_run.rs), from the chat message to the last bill: the
//! Hire it card, the machine started, asked and stopped, the limits, and what happens when a service fails. Every
//! service here is a stand-in (`Cloud`): no test reaches a real one, starts a machine or spends anything, and the keys
//! are made up.

use lightsmith_brain::agent::live::{Desk, FixedLink, Setup};
use lightsmith_brain::agent::stream::Wait;
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::outside::{Cut, Fetch, Opened};
use lightsmith_brain::rental_run::{Pace, PREFIX};
use lightsmith_brain::{config, Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ACCOUNT: &str = "made-up-account-key-000";

#[derive(Debug, Clone)]
struct Asked {
    method: String,
    url: String,
    auth: String,
    body: Value,
}

/// The stand-in services.
#[derive(Default)]
struct Cloud {
    asked: Mutex<Vec<Asked>>,
    /// RunPod's pods, as its list gives them.
    pods: Mutex<Vec<Value>>,
    made: AtomicUsize,
    /// The model answers after this many looks at /models.
    slow: AtomicUsize,
    /// The create call makes the pod but its answer is lost.
    lose_create: AtomicBool,
    /// Removing a pod fails.
    stuck: AtomicBool,
    /// The chat answers this error, or breaks off after some words.
    chat_error: AtomicUsize,
    chat_breaks: AtomicBool,
}

impl Cloud {
    fn answer(&self, method: &str, url: &str, body: &Value) -> Result<(u16, String), String> {
        let ok = |v: Value| Ok((200, v.to_string()));
        if url.ends_with("/chat/completions") {
            let e = self.chat_error.load(Ordering::SeqCst);
            if e > 0 {
                return Ok((e as u16, format!("no room for {ACCOUNT}")));
            }
            let mut s = "data: {\"choices\":[{\"delta\":{\"content\":\"From afar.\"}}]}\n\n".to_string();
            if !self.chat_breaks.load(Ordering::SeqCst) {
                let cost = if url.contains("openrouter") { json!(0.25) } else { Value::Null };
                s += &format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }), json!({ "choices": [], "usage": { "prompt_tokens": 100, "completion_tokens": 7, "cost": cost } }));
            }
            return Ok((200, s));
        }
        if url.ends_with("/v1/models") {
            let left = self.slow.load(Ordering::SeqCst);
            self.slow.store(left.saturating_sub(1), Ordering::SeqCst);
            return if left > 0 { Ok((502, String::new())) } else { ok(json!({ "data": [] })) };
        }
        let mut pods = self.pods.lock().unwrap();
        if let Some(id) = url.strip_prefix("https://api.runpod.io/v2/pods/") {
            let at = pods.iter().position(|p| p["id"] == id);
            return match (method, at) {
                (_, None) => Ok((404, "not found".into())),
                ("DELETE", Some(_)) if self.stuck.load(Ordering::SeqCst) => Ok((500, format!("try later {ACCOUNT}"))),
                ("DELETE", Some(i)) => {
                    pods.remove(i);
                    Ok((200, String::new()))
                }
                (_, Some(i)) => ok(pods[i].clone()),
            };
        }
        if url == "https://api.runpod.io/v2/pods" {
            if method == "GET" {
                return ok(json!({ "pods": *pods }));
            }
            if body["gpu"]["id"] == "NVIDIA GeForce RTX 4090" {
                return Ok((500, "none free".into()));
            }
            let id = format!("pod{}", self.made.fetch_add(1, Ordering::SeqCst) + 1);
            pods.push(json!({ "id": id, "name": body["name"], "status": "RUNNING", "cost": 6.0 }));
            if self.lose_create.load(Ordering::SeqCst) {
                return Err("connection reset".into());
            }
            return Ok((201, pods.last().unwrap().to_string()));
        }
        match (method, url) {
            ("PUT", "https://console.vast.ai/api/v0/bundles/") => ok(json!({ "offers": [{ "id": 77, "gpu_name": "RTX 4090", "dph_total": 0.4 }] })),
            ("PUT", "https://console.vast.ai/api/v0/asks/77/") => ok(json!({ "new_contract": 900 })),
            ("GET", "https://console.vast.ai/api/v0/instances/900/") => ok(json!({ "instances": { "actual_status": "running", "public_ipaddr": "203.0.113.5", "ports": { "8000/tcp": [{ "HostPort": "41000" }] } } })),
            ("DELETE", "https://console.vast.ai/api/v0/instances/900/") => ok(json!({ "success": true })),
            ("GET", "https://cloud.lambda.ai/api/v1/ssh-keys") => ok(json!({ "data": [{ "name": "laptop" }] })),
            ("GET", "https://cloud.lambda.ai/api/v1/instance-types") => ok(json!({ "data": { "gpu_1x_a10": { "instance_type": { "price_cents_per_hour": 75 }, "regions_with_capacity_available": [{ "name": "us-west-1" }] } } })),
            ("POST", "https://cloud.lambda.ai/api/v1/instance-operations/launch") => ok(json!({ "data": { "instance_ids": ["lam1"] } })),
            ("GET", "https://cloud.lambda.ai/api/v1/instances/lam1") => ok(json!({ "data": { "status": "active", "ip": "203.0.113.9" } })),
            ("POST", "https://cloud.lambda.ai/api/v1/instance-operations/terminate") => ok(json!({ "data": {} })),
            _ => Ok((404, "not found".into())),
        }
    }
    fn seen(&self, method: &str, part: &str) -> Vec<Asked> {
        self.asked.lock().unwrap().iter().filter(|a| a.method == method && a.url.contains(part)).cloned().collect()
    }
}

impl Fetch for Cloud {
    fn open(&self, _m: &str, _u: &str, _h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
        Err("a rental never asks this way".into())
    }
    fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], _c: &Arc<Cut>) -> Result<Opened, String> {
        let auth = headers.iter().find(|h| h.0.eq_ignore_ascii_case("authorization")).map(|h| h.1.clone()).unwrap_or_default();
        let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        self.asked.lock().unwrap().push(Asked { method: method.into(), url: url.into(), auth, body: body.clone() });
        self.answer(method, url, &body).map(|(status, t)| Opened { status, headers: vec![], body: Box::new(std::io::Cursor::new(t.into_bytes())) })
    }
}

/// This computer's own model: it says "From here." to everything, and counts.
fn local(script: Vec<Value>) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let log: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log2 = log.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
            let body = loop {
                let Ok(n) = s.read(&mut buf) else { break Value::Null };
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let want = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    if body.len() >= want {
                        break serde_json::from_str(body).unwrap_or(Value::Null);
                    }
                }
                if n == 0 {
                    break Value::Null;
                }
            };
            let mut out = "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n".to_string();
            if body["stream"] == true {
                let mut log = log2.lock().unwrap();
                let delta = script.get(log.len()).cloned().unwrap_or(json!({ "content": "From here." }));
                let finish = if delta.get("tool_calls").is_some() { "tool_calls" } else { "stop" };
                log.push(body);
                out += &format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "delta": delta }] }), json!({ "choices": [{ "delta": {}, "finish_reason": finish }] }));
            }
            let _ = s.write_all(out.as_bytes());
        }
    });
    (port, log)
}

struct Rig {
    root: PathBuf,
    brain: Brain,
    desk: Desk,
    rx: Receiver<Value>,
    cloud: Arc<Cloud>,
    here: Arc<Mutex<Vec<Value>>>,
    clock: Arc<AtomicI64>,
}

const START: i64 = 1_797_000_000_000;

/// A home with one rental in its slot.
fn rig(name: &str, rental: Value, caps: Value, script: Vec<Value>) -> Rig {
    let root = std::env::temp_dir().join(format!("ls-rent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    let mut cfg: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/homes/fresh/config.json")).unwrap()).unwrap();
    let service = rental["service"].as_str().unwrap().to_string();
    cfg["userName"] = json!("Sam");
    cfg["models"] = json!({ "bob": "qwen3.6:27b" });
    cfg["rentals"] = json!({ "enabled": { service: true }, "caps": caps, "list": [rental], "current": "rental01" });
    let file = root.join("config.json");
    std::fs::write(&file, cfg.to_string()).unwrap();
    let home = Home::new(file, Some(home_dir.clone()), &cfg);
    let mut machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    for k in ["OPENROUTER_API_KEY", "RUNPOD_API_KEY", "VAST_API_KEY", "LAMBDA_API_KEY"] {
        machine.env.insert(k.into(), ACCOUNT.into());
    }
    let (port, here) = local(script);
    let clock = Arc::new(AtomicI64::new(START));
    let (h, m, c, hd) = (home.clone(), machine.clone(), clock.clone(), home_dir.display().to_string());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h, &m), home: h.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m.clone()) })),
        link: Arc::new(FixedLink { port, wait: Wait::default() }),
        now: Box::new(move || c.load(Ordering::SeqCst)),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let cloud = Arc::new(Cloud::default());
    desk.set_web(cloud.clone(), Arc::default());
    desk.set_rent_keys(Arc::new(|_: &str| ACCOUNT.to_string()));
    desk.rentals().set_pace(Pace { look: Duration::from_millis(5), up_limit: Duration::from_secs(20), watch: Duration::from_millis(10), idle_ms: 30_000 });
    let rx = desk.subscribe();
    let brain = Brain::with_machine(home, machine);
    let _ = brain.agent.set(desk.clone());
    Rig { root, brain, desk, rx, cloud, here, clock }
}

impl Rig {
    fn say(&self, text: &str, rent: bool) -> String {
        let r = self.desk.chat(&json!({ "sessionId": "main", "text": text, "effort": "low", "rent": rent }));
        r.body["turnId"].as_str().unwrap_or_else(|| panic!("a turn starts: {:?}", r.body)).to_string()
    }
    /// The events up to and with the first one `last` picks.
    fn until(&self, what: &str, last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let (end, mut out) = (Instant::now() + Duration::from_secs(30), Vec::new());
        while Instant::now() < end {
            let Ok(ev) = self.rx.recv_timeout(Duration::from_millis(50)) else { continue };
            let stop = last(&ev);
            out.push(ev);
            if stop {
                return out;
            }
        }
        panic!("no {what} in {out:#?}");
    }
    fn turn(&self) -> Vec<Value> {
        let evs = self.until("end of the turn", |e| e["type"] == "done");
        let end = Instant::now() + Duration::from_secs(10);
        while self.desk.busy() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        evs
    }
    fn stopped(&self) -> Value {
        self.until("stop", |e| e["type"] == "rent" && e["action"] == "stop").pop().unwrap()
    }
    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
        let r = (lightsmith_brain::find(&on, "POST", path).unwrap().handle)(&self.brain, &Call::post(path, body));
        (r.status, r.body)
    }
    fn ledger(&self) -> Vec<Value> {
        let dir = config::load(&self.brain.home, &self.brain.machine)["dataDir"].as_str().unwrap().to_string();
        std::fs::read_to_string(Path::new(&dir).join("rentals-ledger.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    fn chat(&self) -> Vec<Value> {
        serde_json::from_str(&std::fs::read_to_string(self.brain.home.data_dir.join("sessions/main.json")).unwrap()).unwrap()
    }
    /// Nothing written to the disk holds the account key.
    fn no_key_on_disk(&self) {
        let mut dirs = vec![self.root.clone()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() {
                    dirs.push(e.path());
                } else {
                    let t = std::fs::read(e.path()).unwrap_or_default();
                    assert!(!String::from_utf8_lossy(&t).contains(ACCOUNT), "the key is in {}", e.path().display());
                }
            }
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn find<'a>(evs: &'a [Value], kind: &str, action: &str) -> Option<&'a Value> {
    evs.iter().find(|e| e["type"] == kind && (action.is_empty() || e["action"] == action))
}

fn said(evs: &[Value]) -> String {
    evs.iter().filter(|e| e["type"] == "token").filter_map(|e| e["text"].as_str()).collect()
}

fn answers() -> Value {
    json!({ "id": "rental01", "service": "openrouter", "model": "qwen/qwen4-235b", "name": "Big Qwen", "inPerM": 1, "outPerM": 2 })
}

fn pod() -> Value {
    json!({ "id": "rental01", "service": "runpod", "model": "owner/repo/model.gguf", "name": "Big one", "card": "24" })
}

fn caps() -> Value {
    json!({ "month": 20, "job": 5, "minutes": 60 })
}

#[test]
fn a_message_waits_for_its_card_then_runs_on_the_service() {
    let r = rig("answer", answers(), caps(), vec![]);
    r.say("Explain tides", true);
    let evs = r.turn();
    let card = find(&evs, "offer-rent", "").expect("the card");
    assert_eq!((card["blocked"].as_str(), card["carryOn"].as_bool(), card["rental"]["service"].as_str()), (Some(""), Some(true), Some("OpenRouter")));
    assert!(r.cloud.asked.lock().unwrap().is_empty() && r.here.lock().unwrap().is_empty(), "nothing is asked anywhere before the press");
    assert_eq!(r.chat().iter().filter(|m| m["role"] == "user").count(), 1, "the message is in the chat");

    let (status, body) = r.post("/api/rent/answer", json!({ "id": card["id"], "yes": true }));
    assert_eq!((status, body), (200, json!({ "ok": true, "done": "hired", "name": "Big Qwen", "carryOn": true })));
    let evs = r.turn();
    assert_eq!(said(&evs), "From afar.");
    assert!(find(&evs, "rent", "thinking").is_some());
    assert_eq!(find(&evs, "rent", "used").unwrap()["usd"], "$0.25", "the service's own figure");
    assert_eq!(r.chat().iter().filter(|m| m["role"] == "user").count(), 1, "the message is not put in the chat again");
    let sent = r.cloud.seen("POST", "openrouter.ai/api/v1/chat/completions");
    assert_eq!((sent.len(), sent[0].auth.as_str()), (1, format!("Bearer {ACCOUNT}").as_str()));
    assert_eq!((sent[0].body["model"].as_str(), sent[0].body["stream_options"]["include_usage"].as_bool()), (Some("qwen/qwen4-235b"), Some(true)));
    assert_eq!(sent[0].body["reasoning"], json!({ "enabled": false }));
    assert!(r.here.lock().unwrap().is_empty(), "nothing ran here");
    let row = &r.ledger()[0];
    assert_eq!((row["usd"].as_f64(), row["tokensIn"].as_f64(), row["guessed"].as_bool()), (Some(0.25), Some(100.0), Some(false)));

    // The press holds for the next messages, until the switch goes off.
    r.say("And at the poles?", true);
    let evs = r.turn();
    assert!(find(&evs, "offer-rent", "").is_none());
    assert_eq!(said(&evs), "From afar.");
    assert_eq!(r.post("/api/rent/forget", json!({})).0, 200);
    r.say("Once more", true);
    assert!(find(&r.turn(), "offer-rent", "").is_some());
    // The same card can't be pressed twice.
    assert_eq!(r.post("/api/rent/answer", json!({ "id": card["id"], "yes": true })).1["ok"], false);
    r.no_key_on_disk();
}

#[test]
fn not_now_runs_the_job_here() {
    let r = rig("no", answers(), caps(), vec![]);
    r.say("Explain tides", true);
    let evs = r.turn();
    let id = find(&evs, "offer-rent", "").unwrap()["id"].clone();
    assert_eq!(r.post("/api/rent/answer", json!({ "id": id, "yes": false })).1, json!({ "ok": true, "done": "none", "carryOn": true }));
    assert_eq!(said(&r.turn()), "From here.");
    assert!(r.cloud.asked.lock().unwrap().is_empty());
}

#[test]
fn a_limit_not_set_or_too_low_blocks_the_hire() {
    let r = rig("caps", answers(), json!({}), vec![]);
    r.say("Explain tides", true);
    let evs = r.turn();
    let card = find(&evs, "offer-rent", "").unwrap();
    assert_eq!(card["blocked"], "Set the most to spend in a month, the most one job may cost first, in Settings, Rented GPUs. Every limit starts at 0.");
    let b = r.post("/api/rent/answer", json!({ "id": card["id"], "yes": true })).1;
    assert_eq!(b["ok"], false);
    assert!(r.cloud.asked.lock().unwrap().is_empty());
}

#[test]
fn a_service_that_fails_hands_the_job_back() {
    for breaks in [false, true] {
        let r = rig(if breaks { "breaks" } else { "refuses" }, answers(), caps(), vec![]);
        r.say("Explain tides", true);
        let id = find(&r.turn(), "offer-rent", "").unwrap()["id"].clone();
        r.cloud.chat_breaks.store(breaks, Ordering::SeqCst);
        r.cloud.chat_error.store(if breaks { 0 } else { 429 }, Ordering::SeqCst);
        r.post("/api/rent/answer", json!({ "id": id, "yes": true }));
        let evs = r.turn();
        let back = find(&evs, "rent", "back").expect("it says so");
        assert!(!back["why"].as_str().unwrap().contains(ACCOUNT), "{back}");
        assert_eq!(find(&evs, "token-undo", "").map(|e| e["chars"].clone()), breaks.then(|| json!(10)));
        assert!(said(&evs).ends_with("From here."));
        assert_eq!(r.chat().last().unwrap()["content"], "From here.");
        r.no_key_on_disk();
    }
}

/// Hires the rental and returns the events of the job.
fn hire(r: &Rig) -> Vec<Value> {
    r.say("Explain tides", true);
    let id = find(&r.turn(), "offer-rent", "").unwrap()["id"].clone();
    let b = r.post("/api/rent/answer", json!({ "id": id, "yes": true })).1;
    assert_eq!(b["ok"], true, "{b}");
    r.turn()
}

#[test]
fn a_machine_is_started_used_shared_and_stopped() {
    let r = rig("pod", pod(), caps(), vec![]);
    r.cloud.slow.store(2, Ordering::SeqCst);
    let evs = hire(&r);
    assert_eq!(said(&evs), "From afar.");
    let made = r.cloud.seen("POST", "/v2/pods");
    assert_eq!(made.len(), 2, "the next card is asked for when the first has none free");
    let b = &made[1].body;
    assert!(b["name"].as_str().unwrap().starts_with(PREFIX));
    assert_eq!((b["image"].as_str(), b["gpu"]["count"].as_i64(), b["ports"][0].as_str()), (Some("ghcr.io/ggml-org/llama.cpp:server-cuda"), Some(1), Some("8000/http")));
    let cmd = b["cmd"][0].as_str().unwrap();
    assert!(cmd.starts_with("(timeout 3600 /app/llama-server ") && cmd.contains("--hf-repo 'owner/repo' --hf-file 'model.gguf'") && cmd.ends_with("runpodctl remove pod $RUNPOD_POD_ID"), "{cmd}");
    assert!(!b.to_string().contains(ACCOUNT), "the account key never goes to the machine");
    // The key was checked for the right to remove machines before one was started.
    assert_eq!(r.cloud.asked.lock().unwrap()[0].url, "https://api.runpod.io/v2/pods/zzzznotapod000");
    let chat = &r.cloud.seen("POST", "proxy.runpod.net")[0];
    assert_eq!(chat.url, "https://pod1-8000.proxy.runpod.net/v1/chat/completions");
    assert!(!chat.auth.contains(ACCOUNT) && cmd.contains(chat.auth.trim_start_matches("Bearer ")), "the machine has a key of its own");

    let v = r.post("/api/rent/check", json!({})).1;
    assert_eq!((v["running"][0]["machine"].as_str(), v["rentals"][0]["running"].as_bool(), v["leftover"].as_array().unwrap().len()), (Some("pod1"), Some(true), 0));
    // Ten minutes on, a second message inside the wait uses the same machine.
    r.clock.fetch_add(20_000, Ordering::SeqCst);
    r.say("And at the poles?", true);
    assert_eq!(said(&r.turn()), "From afar.");
    assert_eq!(r.cloud.made.load(Ordering::SeqCst), 1);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(r.cloud.pods.lock().unwrap().len(), 1, "kept for a moment after the job");
    r.clock.fetch_add(40_000, Ordering::SeqCst);
    let stop = r.stopped();
    assert_eq!((stop["stopped"].as_bool(), stop["why"].as_str(), stop["usd"].as_str()), (Some(true), Some("the job is done"), Some("$0.10")), "a minute at $6 an hour");
    assert!(r.cloud.pods.lock().unwrap().is_empty());
    let l = r.ledger();
    assert_eq!((l.len(), l[2]["usd"].as_f64(), l[2]["machine"].as_str()), (3, Some(0.1), Some("pod1")));
    assert_eq!(l[0]["usd"].as_f64(), Some(0.0), "the minutes are counted once");
    r.no_key_on_disk();
}

#[test]
fn a_machine_at_its_limit_is_stopped_and_one_that_wont_stop_stays_listed() {
    let r = rig("limit", pod(), caps(), vec![]);
    // One of Bob's is there too: never listed, never stopped.
    r.cloud.pods.lock().unwrap().push(json!({ "id": "his", "name": "bob-rental-x", "status": "RUNNING" }));
    hire(&r);
    r.cloud.stuck.store(true, Ordering::SeqCst);
    r.clock.fetch_add(61 * 60_000, Ordering::SeqCst);
    let stop = r.stopped();
    assert_eq!(stop["stopped"], false);
    let v = r.post("/api/rent/check", json!({})).1;
    let left = v["leftover"].as_array().unwrap();
    assert_eq!((left.len(), left[0]["id"].as_str(), left[0]["serviceName"].as_str()), (1, Some("pod1"), Some("RunPod (a machine by the minute)")));
    let (s, b) = r.post("/api/rent/stop-leftover", json!({ "id": "pod1" }));
    assert_eq!((s, b["stopped"].as_bool()), (502, Some(false)));
    r.cloud.stuck.store(false, Ordering::SeqCst);
    let (s, b) = r.post("/api/rent/stop-leftover", json!({ "id": "pod1" }));
    assert_eq!((s, b["stopped"].as_bool(), b["leftover"].as_array().unwrap().len()), (200, Some(true), 0));
    assert_eq!(r.post("/api/rent/stop-leftover", json!({ "id": "his" })).0, 404);
    assert_eq!(r.cloud.pods.lock().unwrap().len(), 1);
}

#[test]
fn stop_while_it_starts_removes_the_machine() {
    let r = rig("stop", pod(), caps(), vec![]);
    r.cloud.slow.store(100_000, Ordering::SeqCst);
    r.say("Explain tides", true);
    let id = find(&r.turn(), "offer-rent", "").unwrap()["id"].clone();
    r.post("/api/rent/answer", json!({ "id": id, "yes": true }));
    r.until("start", |e| e["type"] == "rent" && e["action"] == "start");
    r.desk.stop();
    r.turn();
    assert!(r.cloud.pods.lock().unwrap().is_empty(), "the machine is gone");
    assert!(r.here.lock().unwrap().is_empty(), "a stopped job doesn't go on here");
}

#[test]
fn a_create_call_with_no_answer_leaves_nothing_running() {
    let r = rig("lost", pod(), caps(), vec![]);
    r.cloud.lose_create.store(true, Ordering::SeqCst);
    let evs = hire(&r);
    assert!(find(&evs, "rent", "back").unwrap()["why"].as_str().unwrap().ends_with("Nothing is running there."));
    assert_eq!((r.cloud.made.load(Ordering::SeqCst), r.cloud.pods.lock().unwrap().len()), (1, 0));
    assert!(said(&evs).ends_with("From here."));
}

#[test]
fn vast_and_lambda_machines_answer_at_their_own_address() {
    for (service, base, stop) in [("vast", "http://203.0.113.5:41000/v1", ("DELETE", "/instances/900/")), ("lambda-machine", "http://203.0.113.9:8000/v1", ("POST", "/instance-operations/terminate"))] {
        let mut rental = pod();
        rental["service"] = json!(service);
        rental["model"] = json!("owner/model");
        let r = rig(service, rental, caps(), vec![]);
        assert_eq!(said(&hire(&r)), "From afar.", "{service}");
        let chat = r.cloud.seen("POST", "/chat/completions");
        assert_eq!(chat[0].url, format!("{base}/chat/completions"));
        assert!(!chat[0].auth.contains(ACCOUNT), "the account key never goes over a plain connection");
        assert_eq!(chat[0].body["model"], "owner/model");
        let v = r.post("/api/rent/stop", json!({})).1;
        assert_eq!((v["stopped"].as_i64(), v["failed"].as_i64()), (Some(1), Some(0)));
        assert_eq!(r.cloud.seen(stop.0, stop.1).len(), 1, "{service}");
        if service == "lambda-machine" {
            let sent = &r.cloud.seen("POST", "/launch")[0].body;
            assert!(sent["user_data"].as_str().unwrap().contains("--entrypoint /bin/sh vllm/vllm-openai:latest -c "));
        }
    }
}

#[test]
fn the_model_can_offer_the_rental_but_not_hire_it() {
    let call = json!({ "tool_calls": [{ "index": 0, "id": "c1", "type": "function", "function": { "name": "hire_brain", "arguments": "{\"why\":\"a very long file\"}" } }] });
    let r = rig("tool", answers(), caps(), vec![call]);
    r.say("Use the rented online model for this", false);
    let evs = r.turn();
    let card = find(&evs, "offer-rent", "").unwrap_or_else(|| panic!("the card: {evs:#?}"));
    assert_eq!(card["why"], "a very long file");
    assert!(r.cloud.asked.lock().unwrap().is_empty());
    let sent = r.here.lock().unwrap();
    assert!(sent[0]["messages"][0]["content"].as_str().unwrap().contains("(Big Qwen)"), "the prompt names the rental");
    assert!(sent[1]["messages"].to_string().contains("one press runs it there"));
}
