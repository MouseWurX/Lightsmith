// The model shop's real downloads (shop.rs), against a fake Hugging Face on this computer: never the internet.
//
// A brain added by hand (settings catalogAdded) names a file on huggingface.co; the test's `Fetch` sends every
// https://huggingface.co/ address to a small HTTP server here instead, which answers HEAD and GET (with Range, a
// redirect, and on request slowly, ignoring ranges, or failing). Each test checks what Bob leaves: the file in place,
// downloads.json, brain-files.json and model-scan.json, or the .part kept for Resume, or nothing at all.

use lightsmith_brain::outside::{Cut, Fetch, Opened, Plain};
use lightsmith_brain::shop::Shop;
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REPO: &str = "someone/tiny-brain-GGUF";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// How the fake server behaves; tests change it as they go.
#[derive(Default)]
struct Knobs {
    slow: AtomicBool,
    ignore_ranges: AtomicBool,
    fail_gets: AtomicUsize,
    gets: AtomicUsize,
    ranges: Mutex<Vec<String>>,
}

fn sha256(b: &[u8]) -> String {
    lightsmith_brain::hash::sha256_hex(b)
}

/// The file's bytes: not all the same, so a piece written at the wrong place is noticed.
fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + i / 997) % 251) as u8).collect()
}

fn serve(files: Vec<(String, Vec<u8>)>, knobs: Arc<Knobs>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let files = Arc::new(files);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (files, knobs) = (files.clone(), knobs.clone());
            std::thread::spawn(move || answer(s, &files, &knobs));
        }
    });
    port
}

fn answer(mut s: TcpStream, files: &[(String, Vec<u8>)], k: &Knobs) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut first = String::new();
    if r.read_line(&mut first).is_err() {
        return;
    }
    let mut range = None;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((name, v)) = h.split_once(':') {
            if name.trim().eq_ignore_ascii_case("range") {
                range = Some(v.trim().to_string());
            }
        }
    }
    let mut it = first.split_whitespace();
    let (method, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    // The link redirects to the file (as Hugging Face sends a resolve link to its storage), relative to the host.
    if method == "GET" && path.contains("/resolve/") {
        let to = path.replace("/resolve/", "/stored/");
        let _ = s.write_all(format!("HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\n\r\n").as_bytes());
        return;
    }
    let key = path.replace("/stored/", "/resolve/");
    let Some((_, body)) = files.iter().find(|(p, _)| *p == key) else {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
        return;
    };
    if method == "HEAD" {
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nx-linked-etag: \"{}\"\r\n\r\n", body.len(), sha256(body)).as_bytes());
        return;
    }
    k.gets.fetch_add(1, Ordering::SeqCst);
    if k.fail_gets.load(Ordering::SeqCst) > 0 {
        k.fail_gets.fetch_sub(1, Ordering::SeqCst);
        let _ = s.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n");
        return;
    }
    let (status, from, to) = match range.as_deref().and_then(|r| r.strip_prefix("bytes=")).filter(|_| !k.ignore_ranges.load(Ordering::SeqCst)) {
        Some(r) => {
            k.ranges.lock().unwrap().push(r.to_string());
            let (a, b) = r.split_once('-').unwrap();
            let a: usize = a.parse().unwrap();
            let b: usize = if b.is_empty() { body.len() - 1 } else { b.parse().unwrap() };
            (206, a, b + 1)
        }
        None => (200, 0, body.len()),
    };
    let head = format!("HTTP/1.1 {status} OK\r\ncontent-length: {}\r\ncontent-range: bytes {from}-{}/{}\r\n\r\n", to - from, to - 1, body.len());
    if s.write_all(head.as_bytes()).is_err() {
        return;
    }
    for c in body[from..to].chunks(4096) {
        if k.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(15));
        }
        if s.write_all(c).is_err() {
            return;
        }
    }
}

/// Every https://huggingface.co/ address goes to the fake server; anything else is refused.
struct ToFake(u16);
impl Fetch for ToFake {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        let rest = url.strip_prefix("https://huggingface.co/").ok_or("not the fake's address")?;
        Plain.open(method, &format!("http://127.0.0.1:{}/{rest}", self.0), headers, cut)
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

fn url(file: &str) -> String {
    format!("https://huggingface.co/{REPO}/resolve/{COMMIT}/{file}")
}

/// A home with one brain added by hand, whose file is `body` (or claims `sha` when given).
fn home(tag: &str, body: &[u8], sha: Option<&str>, settings: Value, port: u16, piece_min: Option<u64>) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-dl-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), "{}").unwrap();
    let mut s = json!({ "catalogAdded": [{
        "id": "added-tiny-brain", "name": "Tiny brain", "quant": "Q4_K_M", "license": "apache-2.0",
        "source": { "repo": REPO, "commit": COMMIT },
        "files": [{ "url": url("tiny.gguf"), "role": "gguf", "bytes": body.len(), "sha256": sha.map(str::to_string).unwrap_or_else(|| sha256(body)) }]
    }] });
    for (k, v) in settings.as_object().unwrap() {
        s[k] = v.clone();
    }
    std::fs::write(root.join("home/inn/bob/settings.json"), serde_json::to_string_pretty(&s).unwrap()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut brain = Brain::with_machine(h.clone(), Machine::test());
    brain.fetch = Arc::new(ToFake(port));
    if let Some(min) = piece_min {
        let _ = brain.shop.set(Shop::with_piece_min(h, Machine::test(), brain.fetch.clone(), brain.agent.clone(), min));
    }
    Home_ { root, brain }
}

fn call(b: &Brain, path: &str, body: Value) -> Reply {
    let mut c = Call::get(path);
    c.method = "POST".into();
    c.body = Some(body);
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "POST", path).expect("a ported route");
    (r.handle)(b, &c)
}

fn line(b: &Brain) -> Value {
    let get = find(&["models".to_string()], "GET", "/api/models").expect("GET /api/models");
    let v = (get.handle)(b, &Call::get("/api/models")).body;
    v["downloads"].as_array().unwrap().iter().find(|d| d["id"] == "added-tiny-brain").cloned().unwrap_or(Value::Null)
}

/// Waits for the download's line to reach a state (the shop runs on its own threads).
fn wait_for(b: &Brain, what: impl Fn(&Value) -> bool) -> Value {
    let t0 = Instant::now();
    loop {
        let l = line(b);
        if what(&l) {
            return l;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "waited too long; the line is {l}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn saved_list(root: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root.join("home/inn/bob/downloads.json")).unwrap()).unwrap()
}

fn dest(root: &Path) -> PathBuf {
    root.join("home").join("models").join("bob").join("chat").join("tiny.gguf")
}

fn part(root: &Path) -> PathBuf {
    root.join("home").join("models").join("bob").join("chat").join("tiny.gguf.part")
}

fn files_for(body: &[u8]) -> Vec<(String, Vec<u8>)> {
    vec![(format!("/{REPO}/resolve/{COMMIT}/tiny.gguf"), body.to_vec())]
}

#[test]
fn one_stream_lands_checked_and_noted() {
    let body = bytes(300_000);
    let k = Arc::new(Knobs::default());
    let port = serve(files_for(&body), k.clone());
    let h = home("one", &body, None, json!({}), port, None);
    let r = call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain" }));
    assert_eq!(r.status, 200, "{}", r.body);
    // The answer is the download's progress as Node gives it: the links are being looked up.
    assert_eq!((r.body["phase"].clone(), r.body["fileCount"].clone()), (json!("links"), json!(1)), "{}", r.body);
    let l = wait_for(&h.brain, |l| l["state"] == "done" || l["state"] == "failed");
    assert_eq!(l["state"], "done", "{l}");
    assert_eq!(std::fs::read(dest(&h.root)).unwrap(), body);
    assert!(!part(&h.root).exists());
    let saved = saved_list(&h.root);
    assert_eq!((saved[0]["state"].clone(), saved[0]["done"].clone(), saved[0]["total"].clone()), (json!("done"), json!(300_000), json!(300_000)));
    let rec: Value = serde_json::from_str(&std::fs::read_to_string(h.root.join("home/inn/bob/brain-files.json")).unwrap()).unwrap();
    let key = lightsmith_brain::js::ps(&dest(&h.root));
    assert_eq!(rec[&key]["sha256"], json!(sha256(&body)), "{rec}");
    let scan: Value = serde_json::from_str(&std::fs::read_to_string(h.root.join("home/inn/bob/model-scan.json")).unwrap()).unwrap();
    assert_eq!(scan["files"][0]["owner"], "Bob");
    assert!(k.ranges.lock().unwrap().is_empty(), "a small file comes in one stream");
}

#[test]
fn a_damaged_file_is_deleted_and_not_tried_again() {
    let body = bytes(50_000);
    let k = Arc::new(Knobs::default());
    let port = serve(files_for(&body), k.clone());
    let wrong = "f".repeat(64);
    let h = home("damaged", &body, Some(&wrong), json!({}), port, None);
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain" })).status, 200);
    let l = wait_for(&h.brain, |l| l["state"] == "failed" || l["state"] == "done");
    // The website's own checksum (x-linked-etag) already disagrees with the pin, so nothing downloads.
    assert!(l["error"].as_str().unwrap().contains("has changed on the website"), "{l}");
    assert_eq!(k.gets.load(Ordering::SeqCst), 0);
    assert!(!dest(&h.root).exists() && !part(&h.root).exists());
}

#[test]
fn pause_keeps_the_part_and_resume_picks_up_from_there() {
    let body = bytes(1_500_000);
    let k = Arc::new(Knobs::default());
    k.slow.store(true, Ordering::SeqCst);
    let port = serve(files_for(&body), k.clone());
    let h = home("pause", &body, None, json!({}), port, None);
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain" })).status, 200);
    wait_for(&h.brain, |l| l["done"].as_u64().unwrap_or(0) > 100_000);
    assert_eq!(call(&h.brain, "/api/models/pause", json!({ "id": "added-tiny-brain" })).body, json!({ "ok": true }));
    let l = wait_for(&h.brain, |l| l["state"] == "paused");
    assert_eq!(l["note"], "Paused. Resume picks up where it stopped.");
    let kept = std::fs::metadata(part(&h.root)).unwrap().len();
    assert!(kept > 0 && kept < body.len() as u64, "{kept}");
    k.slow.store(false, Ordering::SeqCst);
    assert_eq!(call(&h.brain, "/api/models/resume", json!({ "id": "added-tiny-brain" })).body, json!({ "ok": true }));
    let l = wait_for(&h.brain, |l| l["state"] == "done" || l["state"] == "failed");
    assert_eq!(l["state"], "done", "{l}");
    assert_eq!(std::fs::read(dest(&h.root)).unwrap(), body);
    let ranges = k.ranges.lock().unwrap().clone();
    assert_eq!(ranges, vec![format!("{kept}-")], "resumed with a range from the kept bytes");
}

#[test]
fn cancel_deletes_the_half_done_file() {
    let body = bytes(1_500_000);
    let k = Arc::new(Knobs::default());
    k.slow.store(true, Ordering::SeqCst);
    let port = serve(files_for(&body), k.clone());
    let h = home("cancel", &body, None, json!({}), port, None);
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain" })).status, 200);
    wait_for(&h.brain, |l| l["done"].as_u64().unwrap_or(0) > 50_000);
    assert_eq!(call(&h.brain, "/api/models/cancel", json!({ "id": "added-tiny-brain" })).body, json!({ "cancelled": true }));
    let l = wait_for(&h.brain, |l| l["state"] == "cancelled");
    assert_eq!(l["done"], 0);
    assert!(!part(&h.root).exists() && !dest(&h.root).exists());
}

#[test]
fn pieces_at_once_and_a_server_without_ranges() {
    let body = bytes(400_000);
    let k = Arc::new(Knobs::default());
    let port = serve(files_for(&body), k.clone());
    let h = home("pieces", &body, None, json!({ "downloads": { "pieces": 8 } }), port, Some(1000));
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain" })).status, 200);
    let l = wait_for(&h.brain, |l| l["state"] == "done" || l["state"] == "failed");
    assert_eq!(l["state"], "done", "{l}");
    assert_eq!(std::fs::read(dest(&h.root)).unwrap(), body);
    assert!(k.ranges.lock().unwrap().len() >= 8, "{:?}", k.ranges.lock().unwrap());
    assert!(!h.root.join("home/models/bob/chat/tiny.gguf.pieces.part").exists());

    // A server that ignores ranges: the pieces give way to one stream, and the file still lands whole.
    let k2 = Arc::new(Knobs::default());
    k2.ignore_ranges.store(true, Ordering::SeqCst);
    let port2 = serve(files_for(&body), k2.clone());
    let h2 = home("noranges", &body, None, json!({}), port2, Some(1000));
    assert_eq!(call(&h2.brain, "/api/models/download", json!({ "id": "added-tiny-brain" })).status, 200);
    let l = wait_for(&h2.brain, |l| l["state"] == "done" || l["state"] == "failed");
    assert_eq!(l["state"], "done", "{l}");
    assert_eq!(std::fs::read(dest(&h2.root)).unwrap(), body);
}

#[test]
fn a_hiccup_waits_for_another_try() {
    let body = bytes(20_000);
    let k = Arc::new(Knobs::default());
    k.fail_gets.store(1, Ordering::SeqCst);
    let port = serve(files_for(&body), k.clone());
    let h = home("retry", &body, None, json!({}), port, None);
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain" })).status, 200);
    let l = wait_for(&h.brain, |l| l["tries"] == 1);
    assert_eq!(l["state"], "queued", "{l}");
    assert_eq!(l["error"], "Download of tiny.gguf failed (503).");
    let at = l["retryAt"].as_f64().unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64;
    assert!(at > now + 5_000.0 && at < now + 20_000.0, "about 15 seconds: {}", at - now);
    // Pause takes it out of the line; Resume puts it back at once, with its tries counted from nothing.
    assert_eq!(call(&h.brain, "/api/models/pause", json!({ "id": "added-tiny-brain" })).body, json!({ "ok": true }));
    assert_eq!(call(&h.brain, "/api/models/resume", json!({ "id": "added-tiny-brain" })).body, json!({ "ok": true }));
    let l = wait_for(&h.brain, |l| l["state"] == "done" || l["state"] == "failed");
    assert_eq!(l["state"], "done", "{l}");
}

#[test]
fn what_is_not_ported_answers_before_anything_is_added() {
    let body = bytes(1000);
    let port = serve(files_for(&body), Arc::new(Knobs::default()));
    let h = home("refused", &body, None, json!({}), port, None);
    let r = call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain", "equip": { "added-tiny-brain": ["bob"] } }));
    assert_eq!(r.status, 501, "{}", r.body);
    let r = call(&h.brain, "/api/models/download", json!({ "id": "added-tiny-brain", "thenJob": "j1" }));
    assert_eq!(r.status, 501, "{}", r.body);
    assert!(!h.root.join("home/inn/bob/downloads.json").exists());
}

#[test]
fn a_maestro_model_is_picked_only_while_maestro_has_it() {
    // A fake Maestro on this computer, with one picture model and one video model.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                line.clear();
            }
            let body = r#"{"models":[{"model_type":"flux_dev","display_name":"Flux dev"},{"model_type":"t2v_14B","display_name":"Wan 14B","is_downloaded":false}]}"#;
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    let h = home("maestro", &bytes(10), None, json!({}), 9, None);
    // Where Maestro listens is config.json's only: settings.json never names an address (config.js clean).
    std::fs::write(h.root.join("config.json"), json!({ "maestro": { "enabled": true, "url": format!("http://127.0.0.1:{port}") } }).to_string()).unwrap();
    let r = call(&h.brain, "/api/models/role", json!({ "job": "image", "value": "maestro:flux_dev" }));
    assert_eq!(r.body, json!({ "ok": true, "patch": { "painter": { "engine": "maestro" }, "maestro": { "image": "flux_dev" } }, "needsEngine": null, "restart": false }));
    let r = call(&h.brain, "/api/models/role", json!({ "job": "video", "value": "maestro:t2v_14B" }));
    assert_eq!(r.body["patch"], json!({ "maestro": { "video": "t2v_14B" } }));
    let r = call(&h.brain, "/api/models/role", json!({ "job": "image", "value": "maestro:t2v_14B" }));
    assert_eq!((r.status, r.body.clone()), (409, json!({ "error": "Maestro isn't running, or doesn't have that model." })));
    let roles = (find(&["models".to_string()], "GET", "/api/roles").unwrap().handle)(&h.brain, &Call::get("/api/roles")).body;
    assert_eq!(roles["maestroRunning"], true);
    assert!(roles["options"]["video"].as_array().unwrap().iter().any(|o| o["label"] == "Maestro: Wan 14B, downloads on first use"), "{}", roles["options"]["video"]);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.root.join("home/inn/bob/settings.json")).unwrap()).unwrap();
    assert_eq!(saved["maestro"]["image"], "flux_dev");
}
