// Talking to another Bob (bob_net_talk.rs, lenders.rs, pairing.rs): two or three Rust Bobs, each behind a tiny door
// on 127.0.0.1 that does what Node's server.js door does (its passcode form and cookie, then lightsmith_brain::door
// for who is calling). The Bobs reach each other only through `wire::Loop`, which takes their made-up addresses
// (100.64.0.x) to those doors; nothing here listens on the computer's network or reaches another computer. Every
// door stops when its test ends, failing or not. The passcodes and the box key are made up and never printed.

use lightsmith_brain::net_here::Nic;
use lightsmith_brain::wire::Loop;
use lightsmith_brain::{find, groups, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const A: &str = "100.64.0.1:7777";
const B: &str = "100.64.0.2:7777";
const C: &str = "100.64.0.3:7777";
const PASS_A: &str = "made-up-door-a";
const PASS_B: &str = "made-up-door-b";
const PASS_C: &str = "made-up-door-c";

fn nics_a() -> Vec<Nic> {
    vec![Nic::new("tailscale0", "100.64.0.1", "255.192.0.0")]
}
fn nics_b() -> Vec<Nic> {
    vec![Nic::new("tailscale0", "100.64.0.2", "255.192.0.0")]
}
fn nics_c() -> Vec<Nic> {
    vec![Nic::new("tailscale0", "100.64.0.3", "255.192.0.0")]
}

/// One Bob: his own home folder (with a locked box whose key is made up), his brain, and his door.
struct Bob {
    root: PathBuf,
    brain: Brain,
    door: Option<Door>,
}

impl Drop for Bob {
    fn drop(&mut self) {
        // The door stops (and its threads end) before the folder goes.
        self.door.take();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn bob(tag: &str, name: &str, nics: fn() -> Vec<Nic>, config: Value, wire: &Arc<Loop>) -> Bob {
    let root = std::env::temp_dir().join(format!("ls-bob-net-talk-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::create_dir_all(root.join("user")).unwrap();
    std::fs::write(root.join("config.json"), serde_json::to_string_pretty(&config).unwrap()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    // A box kept by the file keeper (not a test box, which seals nothing), with a made-up key.
    let mut m = Machine::test();
    m.env.remove("BOB_TEST");
    m.home_dir = root.join("user");
    m.host_name = name.into();
    m.nics = nics;
    std::fs::write(h.data_dir.join("secret-box.json"), json!({ "how": "file" }).to_string()).unwrap();
    let key = lightsmith_brain::secret_box::file_keeper_path(&m, &h.data_dir);
    std::fs::create_dir_all(key.parent().unwrap()).unwrap();
    std::fs::write(&key, "6d6164652d7570206b657920666f7220612074657374206f6e6c792e2e2e2e2e").unwrap();
    let brain = Brain { wire: wire.clone(), ..Brain::with_machine(h, m) };
    brain.net.poll_ms.store(50, Ordering::Relaxed);
    Bob { root, brain, door: None }
}

/// A door on 127.0.0.1 for one Bob, as Node's server.js runs it: /login takes the passcode and gives the cookie,
/// lightsmith_brain::door says who is calling, the pairing door comes before the cookie check, and a call through
/// the door without the cookie gets 401. `peer` is the made-up address callers are taken to come from.
struct Door {
    port: u16,
    stop: Arc<AtomicBool>,
    main: Option<JoinHandle<()>>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.main.take() {
            let _ = t.join();
        }
    }
}

fn open_door(b: &mut Bob, peer: &'static str, wire: &Arc<Loop>, at: &str) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(Mutex::new(vec![]));
    let (s2, c2, brain) = (stop.clone(), calls.clone(), b.brain.twin());
    let main = std::thread::spawn(move || {
        let mut kids: Vec<JoinHandle<()>> = vec![];
        while !s2.load(Ordering::Relaxed) {
            match l.accept() {
                Ok((s, _)) => {
                    let (b, c, st) = (brain.twin(), c2.clone(), s2.clone());
                    kids.push(std::thread::spawn(move || serve_one(&b, s, peer, &c, &st)));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        for k in kids {
            let _ = k.join();
        }
    });
    wire.route(at, port);
    b.door = Some(Door { port, stop, main: Some(main), calls });
}

fn serve_one(b: &Brain, s: TcpStream, peer: &str, calls: &Mutex<Vec<String>>, stop: &AtomicBool) {
    s.set_nonblocking(false).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let mut r = BufReader::new(s.try_clone().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let line = |r: &mut BufReader<TcpStream>| -> Option<String> {
        let mut l = String::new();
        loop {
            if stop.load(Ordering::Relaxed) || Instant::now() > deadline {
                return None;
            }
            match r.read_line(&mut l) {
                Ok(0) => return None,
                Ok(_) => return Some(l.trim_end_matches(['\r', '\n']).to_string()),
                Err(_) => continue,
            }
        }
    };
    let Some(first) = line(&mut r) else { return };
    let mut parts = first.split(' ');
    let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let mut headers: Vec<(String, String)> = vec![];
    loop {
        let Some(h) = line(&mut r) else { return };
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let h = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let n: usize = h("content-length").parse().unwrap_or(0);
    let mut raw = vec![0u8; n];
    let mut got = 0;
    while got < n && Instant::now() < deadline {
        match r.read(&mut raw[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(_) => continue,
        }
    }
    let path = target.split('?').next().unwrap_or("").to_string();
    calls.lock().unwrap().push(format!("{method} {path}"));
    let reply = answer(b, &method, &target, &path, &h("host"), &h("cookie"), h("x-bob") == "1", peer, raw);
    let (status, ct, body, extra) = reply;
    let mut out = format!("HTTP/1.1 {status} X\r\ncontent-type: {ct}\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
    for (k, v) in extra {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let mut w = s;
    let _ = w.write_all(out.as_bytes()).and_then(|_| w.write_all(&body));
}

type Answered = (u16, String, Vec<u8>, Vec<(String, String)>);

#[allow(clippy::too_many_arguments)]
fn answer(b: &Brain, method: &str, target: &str, path: &str, host: &str, cookie: &str, x_bob: bool, peer: &str, raw: Vec<u8>) -> Answered {
    let json_of = |r: Reply| -> Answered { (r.status, r.content_type().to_string(), r.body_bytes(), vec![]) };
    let seen = lightsmith_brain::door::see(b, host, peer, cookie);
    if !seen.local && !seen.remote {
        return json_of(Reply::err(403, "bad host"));
    }
    if seen.remote && !seen.signed_in && !path.starts_with("/api/pair/") {
        if method == "POST" && path == "/login" {
            let form = String::from_utf8_lossy(&raw).to_string();
            let code = lightsmith_brain::parse_query(&form).into_iter().find(|(k, _)| k == "code").map(|(_, v)| v).unwrap_or_default();
            let cfg = lightsmith_brain::lenders::net_cfg(b);
            if code == lightsmith_brain::lenders::passcode_of(lightsmith_brain::js::at(&cfg, &["remote", "passcode"])) {
                let set = format!("bob_auth={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000", lightsmith_brain::door::auth_token(&cfg));
                return (303, "text/plain".into(), vec![], vec![("location".into(), "/".into()), ("set-cookie".into(), set)]);
            }
        }
        return (401, "text/html; charset=utf-8".into(), b"<form>".to_vec(), vec![]);
    }
    let all: Vec<String> = groups().iter().map(|g| g.to_string()).collect();
    let Some(r) = find(&all, method, path) else { return json_of(Reply::err(404, "not found")) };
    let mut c = Call::get(target);
    c.method = method.into();
    c.local = seen.local;
    c.remote = seen.remote;
    c.peer = peer.into();
    c.x_bob = x_bob;
    if method == "POST" {
        c.body = serde_json::from_slice(&raw).ok();
        c.raw = raw;
        c.content_type = "application/json".into();
    }
    json_of((r.handle)(b, &c))
}

/// A call from this computer's own window.
fn here(b: &Brain, method: &str, path: &str, body: Option<Value>) -> Reply {
    let mut c = Call::get(path);
    c.method = method.into();
    if let Some(v) = body {
        c.raw = v.to_string().into_bytes();
        c.body = Some(v);
    }
    let all: Vec<String> = groups().iter().map(|g| g.to_string()).collect();
    let r = find(&all, method, c.path.as_str()).expect("a ported route");
    (r.handle)(b, &c)
}

fn config(pass: &str, me: &str, bobs: Value) -> Value {
    json!({ "port": 7777, "remote": { "enabled": true, "passcode": pass, "hosts": [me], "homeNet": false, "homeNetChosen": true }, "carryIn": true, "share": { "cardsEverywhere": true, "borrow": { "bobs": bobs } } })
}

fn raw_config(b: &Bob) -> String {
    String::from_utf8(std::fs::read(b.root.join("config.json")).unwrap()).unwrap()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed() < Duration::from_secs(20), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_hello_signs_in_through_his_door_and_saving_locks_the_passcodes() {
    let wire = Loop::new();
    let mut a = bob("hello-a", "bob-a", nics_a, config(PASS_A, A, json!([{ "name": "Den", "address": B, "passcode": PASS_B }])), &wire);
    let mut b = bob("hello-b", "bob-b", nics_b, config(PASS_B, B, json!([])), &wire);
    open_door(&mut a, "100.64.0.2", &wire, A);
    open_door(&mut b, "100.64.0.1", &wire, B);
    let r = here(&a.brain, "POST", "/api/share-brains", Some(json!({ "check": true, "passAlong": false })));
    assert_eq!(r.status, 200, "{}", r.body);
    let l = &r.body["lenders"][0];
    assert_eq!((l["name"].clone(), l["address"].clone(), l["ok"].clone()), (json!("Den"), json!(B), json!(false)));
    assert_eq!(l["why"], json!("answered 200"), "his hello came back: he lends nothing");
    // The hello was refused without the cookie, then signed in once with the passcode form.
    let calls = b.door.as_ref().unwrap().calls.lock().unwrap().clone();
    assert_eq!(calls, ["GET /api/lend/hello", "POST /login", "GET /api/lend/hello"]);
    // A second hello within the minute is remembered (no call), and a forced one goes with the cookie straight away.
    lightsmith_brain::lenders::hello(&a.brain, &json!({ "name": "Den", "address": B, "passcode": PASS_B }), false);
    lightsmith_brain::lenders::hello(&a.brain, &json!({ "name": "Den", "address": B, "passcode": PASS_B }), true);
    assert_eq!(b.door.as_ref().unwrap().calls.lock().unwrap().len(), 4);
    // config.json was written back with every secret locked: no passcode is in it as typed.
    let text = raw_config(&a);
    assert!(!text.contains(PASS_A) && !text.contains(PASS_B), "secrets stay locked on disk");
    assert!(text.contains("\n  \"share\""), "two spaces, as Node writes config.json");
    let r = here(&a.brain, "GET", "/api/share-brains", None);
    assert_eq!(r.body["borrow"]["bobs"], json!([{ "name": "Den", "address": B, "passcodeSet": true }]));
    // A wrong passcode is not accepted, and says so.
    let mut c = bob("hello-c", "bob-c", nics_c, config(PASS_C, C, json!([])), &wire);
    open_door(&mut c, "100.64.0.1", &wire, C);
    let s = lightsmith_brain::lenders::hello(&a.brain, &json!({ "name": "Attic", "address": C, "passcode": "made-up-wrong" }), true);
    assert_eq!(s["why"], json!("passcode not accepted"));
    // A Bob nobody answers for is not reachable.
    let s = lightsmith_brain::lenders::hello(&a.brain, &json!({ "name": "Gone", "address": "100.64.0.9:7777", "passcode": "made-up-gone" }), true);
    assert_eq!(s["why"], json!("not reachable"));
}

#[test]
fn a_chat_is_carried_over_to_another_bob() {
    let wire = Loop::new();
    let mut a = bob("carry-a", "bob-a", nics_a, config(PASS_A, A, json!([{ "name": "Den", "address": B, "passcode": PASS_B }])), &wire);
    let mut b = bob("carry-b", "bob-b", nics_b, config(PASS_B, B, json!([])), &wire);
    open_door(&mut a, "100.64.0.2", &wire, A);
    open_door(&mut b, "100.64.0.1", &wire, B);
    let dir = a.brain.home.data_dir.join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let chat = json!([{ "role": "user", "content": "Plan the garden", "at": 1 }, { "role": "assistant", "content": "", "tool_calls": [{}] }, { "role": "assistant", "content": "Start with beans.", "at": 2 }]);
    std::fs::write(dir.join("chat-1.json"), chat.to_string()).unwrap();
    let r = here(&a.brain, "POST", "/api/bob-net/carry-out", Some(json!({ "sessionId": "chat-1", "address": B })));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!((r.body["ok"].clone(), r.body["to"].clone(), r.body["messages"].clone()), (json!(true), json!("Den"), json!(2)));
    let id = r.body["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("carried-") && id.len() == 16, "{id}");
    let got: Value = serde_json::from_slice(&std::fs::read(b.brain.home.data_dir.join("sessions").join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(got.as_array().unwrap().len(), 2);
    assert_eq!((got[0]["content"].clone(), got[0]["fromBob"].clone(), got[0]["chatTitle"].clone(), got[1]["content"].clone()), (json!("Plan the garden"), json!("bob-a"), json!("Plan the garden"), json!("Start with beans.")));
    // Accept chats off over there: Node's words, with his name.
    let mut cfg: Value = serde_json::from_str(&raw_config(&b)).unwrap();
    cfg["carryIn"] = json!(false);
    std::fs::write(b.root.join("config.json"), cfg.to_string()).unwrap();
    let r = here(&a.brain, "POST", "/api/bob-net/carry-out", Some(json!({ "sessionId": "chat-1", "address": B })));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Den isn't taking chats from your other Bobs. On that replicant matrix: Settings, Bob-Net, Accept chats.")));
    // Only another Bob hands a chat over, and only this window sends one.
    assert_eq!(here(&b.brain, "POST", "/api/bob-net/carry", Some(json!({ "msgs": [] }))).body, json!({ "error": "only from another of your Bobs" }));
    let r = here(&a.brain, "POST", "/api/bob-net/carry-out", Some(json!({ "sessionId": "chat-1", "address": "192.0.2.9:7777" })));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("That Bob isn't on your Bob-Net list.")));
}

#[test]
fn ok_cards_show_on_the_other_bob_and_come_down() {
    let wire = Loop::new();
    let mut a = bob("cards-a", "bob-a", nics_a, config(PASS_A, A, json!([{ "name": "Den", "address": B, "passcode": PASS_B }])), &wire);
    let mut b = bob("cards-b", "bob-b", nics_b, config(PASS_B, B, json!([{ "name": "Attic", "address": A, "passcode": PASS_A }])), &wire);
    open_door(&mut a, "100.64.0.2", &wire, A);
    open_door(&mut b, "100.64.0.1", &wire, B);
    let den = json!({ "name": "Den", "address": B, "passcode": PASS_B });
    let card = json!({ "action": "show", "from": "Attic", "card": { "id": "card-1", "text": "Run the tests?", "command": "cargo test", "secret": "kept here" } });
    let r = lightsmith_brain::lenders::call(&a.brain, &den, "/api/bob-net/cards", "POST", Some(&card), 4000).unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(lightsmith_brain::bob_net_talk::card_counts(&b.brain), json!({ A: 1 }));
    let r = lightsmith_brain::lenders::call(&a.brain, &den, "/api/bob-net/cards", "POST", Some(&json!({ "action": "clear", "id": "card-1" })), 4000).unwrap();
    assert_eq!((r.status(), r.json()), (200, json!({ "ok": true })));
    assert_eq!(lightsmith_brain::bob_net_talk::card_counts(&b.brain), json!({}));
    // Asked which of his own still wait: none (his desk has shown none).
    let r = lightsmith_brain::lenders::call(&a.brain, &den, "/api/bob-net/cards", "GET", None, 4000).unwrap();
    assert_eq!(r.json(), json!({ "cards": [] }));
    // From this window, never.
    assert_eq!(here(&b.brain, "GET", "/api/bob-net/cards", None).status, 403);
}

#[test]
fn two_bobs_pair_with_a_sealed_passcode() {
    let wire = Loop::new();
    let mut a = bob("pair-a", "bob-a", nics_a, config(PASS_A, A, json!([])), &wire);
    let mut c = bob("pair-c", "bob-c", nics_c, config(PASS_C, C, json!([])), &wire);
    open_door(&mut a, "100.64.0.3", &wire, A);
    open_door(&mut c, "100.64.0.1", &wire, C);
    let r = here(&a.brain, "POST", "/api/bob-net/pair", Some(json!({ "address": C })));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["state"], json!("waiting"));
    // The card over there carries the same number as the one shown here.
    let cards = lightsmith_brain::pairing::waiting(&c.brain);
    assert_eq!(cards.len(), 1);
    assert_eq!((cards[0]["name"].clone(), cards[0]["address"].clone()), (json!("bob-a"), json!(A)));
    assert_eq!(cards[0]["number"], r.body["code"], "both sides work out the same number");
    let r = here(&c.brain, "POST", "/api/bob-net/answer", Some(json!({ "id": cards[0]["id"], "yes": true })));
    assert_eq!(r.body, json!({ "ok": true, "name": "bob-a" }));
    wait_for("the pairing to finish", || here(&a.brain, "GET", "/api/bob-net/pair", None).body["pairing"][C]["state"] == json!("paired"));
    assert_eq!(here(&a.brain, "GET", "/api/bob-net/pair", None).body["pairing"][C]["both"], json!(true));
    // Each now has the other on his list, the passcodes locked on disk, and each can sign in to the other.
    wait_for("the other side to save", || here(&c.brain, "GET", "/api/share-brains", None).body["borrow"]["bobs"].as_array().is_some_and(|l| !l.is_empty()));
    let ra = here(&a.brain, "GET", "/api/share-brains", None);
    assert_eq!(ra.body["borrow"]["bobs"], json!([{ "name": "bob-c", "address": C, "passcodeSet": true }]));
    let rc = here(&c.brain, "GET", "/api/share-brains", None);
    assert_eq!(rc.body["borrow"]["bobs"], json!([{ "name": "bob-a", "address": A, "passcodeSet": true }]));
    for (x, p) in [(&a, PASS_C), (&c, PASS_A)] {
        assert!(!raw_config(x).contains(p), "the passcode is locked on disk");
    }
    let s = lightsmith_brain::lenders::hello(&a.brain, &lightsmith_brain::lenders::bobs(&lightsmith_brain::lenders::net_cfg(&a.brain), &[]).unwrap()[0], true);
    assert_eq!(s["why"], json!("answered 200"), "signed in with the passcode the pairing handed over");
    // The pairing door is only for a caller through the door: from this window it isn't there.
    assert_eq!(here(&c.brain, "GET", "/api/pair/hello", None).status, 404);
}

#[test]
fn a_shut_door_or_a_stranger_gets_nothing() {
    let wire = Loop::new();
    let mut b = bob("door-b", "bob-b", nics_b, config(PASS_B, B, json!([])), &wire);
    open_door(&mut b, "100.64.0.1", &wire, B);
    let port = b.door.as_ref().unwrap().port;
    let ask = |host: &str| -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(s, "GET /api/bob-net/cards HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
        let mut t = String::new();
        let _ = s.read_to_string(&mut t);
        t.lines().next().unwrap_or("").to_string()
    };
    assert!(ask(B).contains(" 401 "), "through the door without the cookie: the passcode page");
    assert!(ask("192.0.2.50:7777").contains(" 403 "), "a Host the door doesn't serve");
    let seen = lightsmith_brain::door::see(&b.brain, "127.0.0.1:7777", "127.0.0.1", "");
    assert!(seen.local && !seen.remote);
    let seen = lightsmith_brain::door::see(&b.brain, B, "192.0.2.7", "");
    assert!(!seen.local && !seen.remote, "an address outside Tailscale and this home network");
    let seen = lightsmith_brain::door::see(&b.brain, "127.0.0.1:7777", "100.64.0.1", "");
    assert!(!seen.local && !seen.remote, "this computer's Host from another computer");
}
