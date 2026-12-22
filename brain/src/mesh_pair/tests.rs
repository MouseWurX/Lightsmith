use super::*;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::OnceLock;

/// A computer for pairing: its settings, door and Tailscale addresses, and what pairing did to it.
struct Fake {
    cfg: Value,
    door: bool,
    pass: String,
    name: String,
    ts: Vec<String>,
    home: Vec<HomeIp>,
    peers: Option<Vec<Peer>>,
    now: AtomicI64,
    events: Mutex<Vec<Value>>,
    shares: Mutex<Vec<Value>>,
    keys: Mutex<Vec<(String, String)>>,
}

impl Fake {
    fn new(name: &str, ts: &str, pass: &str) -> Fake {
        Fake {
            cfg: json!({ "port": 7777 }),
            door: !pass.is_empty(),
            pass: pass.into(),
            name: name.into(),
            ts: vec![ts.into()],
            home: vec![],
            peers: None,
            now: AtomicI64::new(1_000_000),
            events: Mutex::new(vec![]),
            shares: Mutex::new(vec![]),
            keys: Mutex::new(vec![]),
        }
    }
    fn cards(&self) -> Vec<Value> {
        self.events.lock().unwrap().iter().filter(|e| e["type"] == "pair-ask").cloned().collect()
    }
}

impl Here for Fake {
    fn cfg(&self) -> Value {
        self.cfg.clone()
    }
    fn door_open(&self) -> bool {
        self.door
    }
    fn passcode(&self) -> String {
        self.pass.clone()
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn version(&self) -> String {
        "1.5.256".into()
    }
    fn tailscale_ips(&self) -> Vec<String> {
        self.ts.clone()
    }
    fn home(&self) -> Vec<HomeIp> {
        self.home.clone()
    }
    fn own_ips(&self) -> Vec<String> {
        self.ts.clone()
    }
    fn peers(&self) -> Option<Vec<Peer>> {
        self.peers.clone()
    }
    fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
    fn broadcast(&self, ev: Value) {
        self.events.lock().unwrap().push(ev);
    }
    fn log(&self, _kind: &str, _text: &str) {}
    fn change_share(&self, patch: Value) -> Result<(), String> {
        self.shares.lock().unwrap().push(patch);
        Ok(())
    }
    fn save_bob_home(&self, _address: &str, _home: &str) -> bool {
        true
    }
    fn save_link_key(&self, address: &str, key: &str) -> bool {
        self.keys.lock().unwrap().push((address.into(), key.into()));
        true
    }
}

/// Two computers on one fake Tailscale: a call to one's address reaches its pairing as a call from the other.
struct Net {
    sides: OnceLock<Vec<(String, Arc<Pairing>, Arc<Fake>)>>,
}

impl Knock for Net {
    fn call(&self, address: &str, method: &str, path: &str, body: Option<&Value>, _ms: u64) -> Result<(u16, Value), String> {
        let sides = self.sides.get().unwrap();
        let ip = address.split(':').next().unwrap();
        let (to, from) = if sides[0].0 == ip { (&sides[0], &sides[1]) } else if sides[1].0 == ip { (&sides[1], &sides[0]) } else { return Err("quiet".into()) };
        let (p, h) = (&to.1, to.2.as_ref());
        let b = body.cloned().unwrap_or(json!({}));
        Ok(match (method, path) {
            ("GET", "/api/pair/hello") => (200, p.hello(h)),
            ("POST", "/api/pair/ask") => p.ask(h, &b, &from.0),
            ("POST", "/api/pair/status") => (200, p.status(h, &js::string_or_empty(get(&b, "id")), &from.0, get(&b, "pub"))),
            ("POST", "/api/pair/finish") => (200, p.finish(h, &b, &from.0)),
            _ => (404, json!({ "error": "not found" })),
        })
    }
}

fn pair_of_computers() -> (Arc<Pairing>, Arc<Fake>, Arc<Pairing>, Arc<Fake>) {
    let net = Arc::new(Net { sides: OnceLock::new() });
    let mk = || {
        let mut p = Pairing::new(net.clone());
        p.poll = Duration::from_millis(5);
        Arc::new(p)
    };
    let (pa, pb) = (mk(), mk());
    let fa = Arc::new(Fake::new("desk", "100.64.0.1", "desk-pass-1"));
    let fb = Arc::new(Fake::new("handheld", "100.64.0.2", "go-pass-22"));
    let _ = net.sides.set(vec![("100.64.0.1".into(), pa.clone(), fa.clone()), ("100.64.0.2".into(), pb.clone(), fb.clone())]);
    (pa, fa, pb, fb)
}

fn wait_for(f: impl Fn() -> bool) {
    let t = std::time::Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn sealed_pairing_matches_bobs_node_crypto() {
    // From Node 22 (crypto.hkdfSync, createCipheriv), with a fixed shared secret and IV.
    let shared: Vec<u8> = (0u8..32).collect();
    let a = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";
    let b = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=";
    let (key, number) = derive(&shared, a, b);
    assert_eq!(hex(&key), "c785fca3dd62c6a5ce4851d716e39a9572776715a6938122000b5ad71cf767a4");
    assert_eq!(number, "8330");
    let node = "BwcHBwcHBwcHBwcHepw6xwVjcc6ev/301HGMpANXx2Wov7nbJ9BaNoE921Awi/UnRjGSatv6l/60tg6Q5YdUVqU=";
    assert_eq!(unseal(&key, node), Some(json!({ "passcode": "abcdef12", "linkKey": "x" })));
    assert_eq!(commit_of(a), "8aa9ad3fbf8f33cbaf1a72492a83ee6d60c7b3c2f132b170c0a50ccc8282d19c");
    let mine = seal(&key, &json!({ "passcode": "zz" }));
    assert_eq!(unseal(&key, &mine), Some(json!({ "passcode": "zz" })));
    assert_eq!(unseal(&[9; 32], &mine), None, "another key opens nothing");
    assert!(raw_pub(a).is_some() && raw_pub("short=").is_none());
}

#[test]
fn two_computers_pair_with_the_same_number_and_swap_passcodes() {
    let (pa, fa, pb, fb) = pair_of_computers();
    // The handheld asks the desk.
    let v = pb.pair_with(fb.clone(), "100.64.0.1:7777", None, "").expect("the ask goes through");
    assert_eq!(v["state"], "waiting");
    let code = js::string_or_empty(v.get("code"));
    // The desk shows a card once the handheld's key arrived, with the same number.
    let cards = fa.cards();
    assert_eq!(cards.len(), 1, "{:?}", fa.events.lock().unwrap());
    assert_eq!(cards[0]["number"], json!(code));
    assert_eq!(cards[0]["name"], "handheld");
    assert_eq!(cards[0]["address"], "100.64.0.2:7777");
    assert_eq!(pa.waiting(fa.as_ref()).len(), 1);
    // Yes on the desk.
    let r = pa.answer(fa.as_ref(), &js::string_or_empty(cards[0].get("id")), true);
    assert_eq!(r["ok"], true);
    wait_for(|| pb.outgoing_view()["100.64.0.1:7777"]["state"] == "paired");
    // Each now lists the other with the other's passcode, and both keep the same link key.
    assert_eq!(fb.shares.lock().unwrap()[0], json!({ "addBob": { "name": "desk", "address": "100.64.0.1:7777", "passcode": "desk-pass-1" } }));
    wait_for(|| !fa.shares.lock().unwrap().is_empty());
    assert_eq!(fa.shares.lock().unwrap()[0], json!({ "addBob": { "name": "handheld", "address": "100.64.0.2:7777", "passcode": "go-pass-22" } }));
    let (ka, kb) = (fa.keys.lock().unwrap()[0].clone(), fb.keys.lock().unwrap()[0].clone());
    assert_eq!(ka.1, kb.1);
    assert_eq!(pb.outgoing_view()["100.64.0.1:7777"]["both"], true);
    assert!(fa.events.lock().unwrap().iter().any(|e| e["type"] == "pair-done" && e["both"] == true));
    assert!(pa.waiting(fa.as_ref()).is_empty());
}

#[test]
fn no_on_the_card_hands_nothing_over() {
    let (pa, fa, pb, fb) = pair_of_computers();
    pb.pair_with(fb.clone(), "100.64.0.1:7777", None, "").unwrap();
    let id = js::string_or_empty(fa.cards()[0].get("id"));
    assert_eq!(pa.answer(fa.as_ref(), &id, false)["ok"], true);
    wait_for(|| pb.outgoing_view()["100.64.0.1:7777"]["state"] == "no");
    assert!(fb.shares.lock().unwrap().is_empty() && fa.shares.lock().unwrap().is_empty());
    assert_eq!(pa.answer(fa.as_ref(), &id, true)["ok"], false, "an answered card is gone");
}

#[test]
fn yes_needs_this_door_open() {
    let (pa, _, pb, fb) = pair_of_computers();
    let mut shut = Fake::new("desk", "100.64.0.1", "");
    shut.door = false;
    pb.pair_with(fb.clone(), "100.64.0.1:7777", None, "").unwrap();
    let cards: Vec<Value> = pa.waiting(&shut);
    let r = pa.answer(&shut, &js::string_or_empty(cards[0].get("id")), true);
    assert_eq!(r["ok"], false);
}

#[test]
fn asks_are_refused_from_strangers_and_bad_asks() {
    let p = Pairing::new(Arc::new(Wire));
    let h = Fake::new("desk", "100.64.0.1", "desk-pass-1");
    let good = |code: &str| json!({ "pair": 1, "name": "x", "address": "100.64.0.9:7777", "code": code, "commit": "a".repeat(64) });
    assert_eq!(p.ask(&h, &good("1234"), "192.168.1.50").0, 403, "not Tailscale, home network off");
    assert_eq!(p.ask(&h, &good("1234"), "100.64.0.8").0, 400, "an address that isn't the caller's");
    assert_eq!(p.ask(&h, &json!({ "pair": 2 }), "100.64.0.9").0, 400);
    assert_eq!(p.ask(&h, &good("12a4"), "100.64.0.9").0, 400);
    let mut tok = good("1234");
    tok["token"] = json!("guess");
    assert_eq!(p.ask(&h, &tok, "100.64.0.9").0, 403, "an introduction nobody expects (it still counts, as in Bob)");
    for _ in 0..2 {
        assert_eq!(p.ask(&h, &good("1234"), "100.64.0.9").0, 200);
    }
    assert_eq!(p.ask(&h, &good("1234"), "100.64.0.9").0, 429, "3 asks a minute");
    // One waiting ask per caller.
    assert_eq!(p.asks.lock().unwrap().len(), 1);
    // A wrong key after the commit ends the ask.
    let id = p.asks.lock().unwrap()[0].id.clone();
    let k = OneTimeKey::new().unwrap();
    assert_eq!(p.status(&h, &id, "100.64.0.9", Some(&json!(k.public)))["state"], "no");
    assert_eq!(p.status(&h, &id, "100.64.0.7", None)["state"], "gone", "only the asker may ask");
}

#[test]
fn asks_over_the_home_network_must_be_sealed() {
    let p = Pairing::new(Arc::new(Wire));
    let mut h = Fake::new("desk", "100.64.0.1", "desk-pass-1");
    h.cfg = json!({ "port": 7777, "remote": { "homeNet": true } });
    h.home = vec![HomeIp { address: "192.168.1.10".into(), netmask: "255.255.255.0".into() }];
    let ask = json!({ "pair": 1, "name": "x", "address": "192.168.1.50:7777", "code": "1234" });
    assert_eq!(p.ask(&h, &ask, "192.168.1.50").0, 400);
    let mut sealed = ask.clone();
    sealed["commit"] = json!("b".repeat(64));
    let (st, v) = p.ask(&h, &sealed, "::ffff:192.168.1.50");
    assert_eq!(st, 200, "{v}");
    assert!(v["pub"].is_string());
    assert!(h.cards().is_empty(), "the card waits for the asker's key");
}

#[test]
fn old_cards_go_after_three_minutes() {
    let p = Pairing::new(Arc::new(Wire));
    let h = Fake::new("desk", "100.64.0.1", "desk-pass-1");
    let (st, _) = p.ask(&h, &json!({ "pair": 1, "name": "x", "address": "100.64.0.9:7777", "code": "1234" }), "100.64.0.9");
    assert_eq!(st, 200);
    assert_eq!(p.waiting(&h).len(), 1, "an unsealed ask shows its card at once");
    h.now.fetch_add(ASK_FOR_MS + 1, Ordering::SeqCst);
    assert!(p.waiting(&h).is_empty());
    assert!(h.events.lock().unwrap().iter().any(|e| e["type"] == "pair-gone"));
}

#[test]
fn find_lists_each_device_once_and_never_this_one() {
    let (_, _, pb, _) = pair_of_computers();
    let mut h = Fake::new("handheld", "100.64.0.2", "go-pass-22");
    h.peers = Some(vec![
        Peer { name: "desk".into(), ip: "100.64.0.1".into(), os: "windows".into(), online: true },
        Peer { name: "tv".into(), ip: "100.64.0.5".into(), os: "linux".into(), online: true },
        Peer { name: "phone".into(), ip: "100.64.0.6".into(), os: "android".into(), online: false },
    ]);
    h.cfg = json!({ "port": 7777, "share": { "borrow": { "bobs": [{ "name": "desk", "address": "100.64.0.1:7777" }] } } });
    let v = pb.find(&h);
    assert_eq!(v["tailscale"], true);
    let bobs = v["bobs"].as_array().unwrap();
    assert_eq!(bobs.len(), 2, "{v}");
    let desk = bobs.iter().find(|r| r["device"] == "desk").unwrap();
    assert_eq!(desk["bob"], true);
    assert_eq!(desk["paired"], true);
    assert_eq!(desk["seal"], 1);
    let tv = bobs.iter().find(|r| r["device"] == "tv").unwrap();
    assert_eq!(tv["bob"], false);
    assert_eq!(v["offline"], json!(["phone"]));
    assert_eq!(pb.find(&Fake::new("x", "100.64.0.2", ""))["bobs"], json!([]), "no Tailscale, no home network");
}

#[test]
fn tailscale_status_and_home_scan_lists() {
    let j = json!({ "Peer": {
        "a": { "HostName": "zed", "DNSName": "zed.tail.ts.net.", "TailscaleIPs": ["100.64.0.3", "fd7a::3"], "OS": "linux", "Online": false },
        "b": { "HostName": "", "DNSName": "amy.tail.ts.net.", "TailscaleIPs": ["100.64.0.4"], "OS": "windows", "Online": true },
        "c": { "HostName": "v6only", "TailscaleIPs": ["fd7a::9"] } } });
    let p = peers_from_status(&j);
    assert_eq!(p.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["amy", "zed"]);
    assert!(p[0].online);
    let l = scan_list("192.168.1.10", "255.255.255.0");
    assert_eq!(l.len(), 253);
    assert!(!l.contains(&"192.168.1.10".to_string()) && l[0] == "192.168.1.1");
    assert_eq!(scan_list("10.0.0.5", "255.255.255.252"), vec!["10.0.0.4", "10.0.0.6", "10.0.0.7"]);
    assert!(scan_list("nope", "").is_empty());
}

#[test]
fn answers_are_read_plain_and_chunked() {
    let plain = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"bob\":true}";
    assert_eq!(parse_answer(plain).unwrap(), (200, json!({ "bob": true })));
    let chunked = b"HTTP/1.1 403 Forbidden\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"a\":\r\n2\r\n1}\r\n0\r\n\r\n";
    assert_eq!(parse_answer(chunked).unwrap(), (403, json!({ "a": 1 })));
    assert!(parse_answer(b"garbage").is_err());
}

#[test]
fn base64_matches_node() {
    assert_eq!(b64(b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"), "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=");
    assert_eq!(b64(b"ab"), "YWI=");
    assert_eq!(b64(b""), "");
    let k = OneTimeKey::new().unwrap();
    assert!(raw_pub(&k.public).is_some());
}
