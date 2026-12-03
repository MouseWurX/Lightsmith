// Engine installs and updates (engine_install.rs through the model shop), against a fake GitHub on this computer:
// never the internet, and no real program is run.
//
// GitHub's release list is asked through `Outside::get`, answered here from a table; the release files come through
// `Fetch`, which sends every github.com and githubusercontent.com address (and one untrusted host, to see it refused)
// to a small HTTP server here. A release file is a made-up archive: JSON naming the files inside and their text, which
// the fake `tar` (through `Outside::start`) writes into the folder it is asked to unpack into. Each test checks what
// Bob leaves: the engine's folder, its marker, the build kept for Go back, an update kept aside, downloads.json.

use lightsmith_brain::outside::{Cut, Fetch, Opened, Outside, Plain, WebReply};
use lightsmith_brain::runner::Ran;
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn sha256(b: &[u8]) -> String {
    lightsmith_brain::hash::sha256_hex(b)
}

/// A made-up archive: the files inside it, by path, with their text.
fn archive(files: &[(&str, &str)]) -> Vec<u8> {
    let m: serde_json::Map<String, Value> = files.iter().map(|(p, t)| (p.to_string(), json!(t))).collect();
    // Padding, so a slow server takes a while over it.
    json!({ "files": m, "pad": "x".repeat(200_000) }).to_string().into_bytes()
}

#[derive(Default)]
struct Knobs {
    /// Holds a download part way through.
    slow: AtomicBool,
    gets: Mutex<Vec<String>>,
}

/// The fake release server: /dl/<name> is the file; a release link (/<repo>/releases/download/<tag>/<name>)
/// redirects to githubusercontent.com as GitHub does; /bad/<name> redirects to an untrusted host.
fn serve(files: Vec<(String, Vec<u8>)>, k: Arc<Knobs>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let files = Arc::new(files);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (files, k) = (files.clone(), k.clone());
            std::thread::spawn(move || answer(s, &files, &k));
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
    let mut host = String::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some(v) = h.strip_prefix("x-host:") {
            host = v.trim().to_string();
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
    k.gets.lock().unwrap().push(format!("{host}{path}"));
    let name = path.rsplit('/').next().unwrap_or("").to_string();
    if path.contains("/releases/download/") {
        let _ = s.write_all(format!("HTTP/1.1 302 Found\r\nlocation: https://release-assets.githubusercontent.com/dl/{name}\r\ncontent-length: 0\r\n\r\n").as_bytes());
        return;
    }
    if path.starts_with("/bad/") {
        let _ = s.write_all(format!("HTTP/1.1 302 Found\r\nlocation: https://untrusted.example/dl/{name}\r\ncontent-length: 0\r\n\r\n").as_bytes());
        return;
    }
    let Some((_, body)) = files.iter().find(|(n, _)| *n == name) else {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
        return;
    };
    if s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len()).as_bytes()).is_err() {
        return;
    }
    for (i, c) in body.chunks(4096).enumerate() {
        // Held: part of the file goes, then the rest waits until the knob is let go.
        while i >= 8 && k.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(15));
        }
        if s.write_all(c).is_err() {
            return;
        }
    }
}

/// github.com, githubusercontent.com and the untrusted host all go to the fake server (the host goes in a header,
/// so the server can tell them apart); anything else is refused.
struct ToFake(u16);
impl Fetch for ToFake {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        let rest = url.strip_prefix("https://").ok_or("not https")?;
        let (host, path) = rest.split_once('/').ok_or("no path")?;
        if !(host == "github.com" || host.ends_with(".githubusercontent.com") || host == "untrusted.example") {
            return Err("not the fake's address".into());
        }
        let mut h = headers.to_vec();
        h.push(("x-host".into(), host.into()));
        Plain.open(method, &format!("http://127.0.0.1:{}/{path}", self.0), &h, cut)
    }
}

/// GitHub's release list from a table, and a `tar` that unpacks the made-up archives. Every program run is kept.
struct Gh {
    pages: Mutex<BTreeMap<String, Value>>,
    ran: Mutex<Vec<(String, Vec<String>)>>,
}

impl Outside for Gh {
    fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
        None
    }
    fn get(&self, url: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
        match self.pages.lock().unwrap().get(url) {
            Some(v) => Ok(WebReply { status: 200, body: v.to_string() }),
            None => Ok(WebReply { status: 404, body: "{}".into() }),
        }
    }
    fn start(&self, exe: &str, args: &[String], _env: &BTreeMap<String, String>, _input: &[u8], _t: Duration) -> Result<Ran, String> {
        self.ran.lock().unwrap().push((exe.to_string(), args.to_vec()));
        if exe != "tar" || args.len() != 4 || args[0] != "-xf" || args[2] != "-C" {
            return Err(format!("spawn {exe} ENOENT"));
        }
        let text = std::fs::read_to_string(&args[1]).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&text).map_err(|_| "not an archive".to_string())?;
        for (p, t) in v["files"].as_object().unwrap() {
            let to = p.split('/').fold(PathBuf::from(&args[3]), |d, part| d.join(part));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, t.as_str().unwrap()).unwrap();
        }
        Ok(Ran { code: Some(0), stdout: vec![], stderr: vec![] })
    }
}

struct Home_ {
    root: PathBuf,
    brain: Brain,
    gh: Arc<Gh>,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        // Nothing left running: every download stopped before the folder goes.
        let _ = call(&self.brain, "/api/models/cancel", json!({}));
        std::thread::sleep(Duration::from_millis(50));
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str, port: u16) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-engines-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), "{}").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut brain = Brain::with_machine(h, Machine::test());
    brain.fetch = Arc::new(ToFake(port));
    let gh = Arc::new(Gh { pages: Mutex::new(BTreeMap::new()), ran: Mutex::new(vec![]) });
    brain.outside = gh.clone();
    Home_ { root, brain, gh }
}

fn call(b: &Brain, path: &str, body: Value) -> Reply {
    let mut c = Call::get(path);
    c.method = "POST".into();
    c.body = Some(body);
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "POST", path).expect("a ported route");
    (r.handle)(b, &c)
}

fn line(b: &Brain, id: &str) -> Value {
    let get = find(&["models".to_string()], "GET", "/api/models").expect("GET /api/models");
    let v = (get.handle)(b, &Call::get("/api/models")).body;
    v["downloads"].as_array().unwrap().iter().find(|d| d["id"] == id).cloned().unwrap_or(Value::Null)
}

fn wait_for(b: &Brain, id: &str, what: impl Fn(&Value) -> bool) -> Value {
    let t0 = Instant::now();
    loop {
        let l = line(b, id);
        if what(&l) {
            return l;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "waited too long; the line is {l}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn finished(l: &Value) -> bool {
    matches!(l["state"].as_str(), Some("done" | "failed" | "cancelled")) || l["tries"].as_u64().unwrap_or(0) > 0
}

/// A release asset as GitHub lists it: its link, size and sha256 (or none, or a wrong one).
fn asset(repo: &str, tag: &str, name: &str, body: &[u8], digest: Option<String>) -> Value {
    let mut a = json!({ "name": name, "size": body.len(), "id": 1, "updated_at": "2026-11-30T10:00:00Z", "browser_download_url": format!("https://github.com/{repo}/releases/download/{tag}/{name}") });
    if let Some(d) = digest {
        a["digest"] = json!(d);
    }
    a
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default().replace("\r\n", "\n")
}

fn marker(p: &Path) -> Value {
    serde_json::from_str(&read(p)).unwrap_or(Value::Null)
}

const LLAMA: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases";
const TESTED: &str = "b12359";

fn whole_llama() -> Vec<u8> {
    archive(&[("build/bin/llama-server", "new server"), ("build/bin/libggml.so", "ggml"), ("build/bin/libllama.so", "llama")])
}

/// The tested llama.cpp build: found by its tag, downloaded through GitHub's redirect, checked, unpacked, moved up
/// out of build/bin and marked. Again over it, the new build goes in beside the old one, which is kept for Go back;
/// Go back swaps them (and holds the build left, until Try again), and Remove takes both.
#[test]
fn the_tested_llama_cpp_build_goes_in_and_an_update_keeps_the_old_one() {
    let body = whole_llama();
    let name = format!("llama-{TESTED}-bin-ubuntu-x64.tar.gz");
    let port = serve(vec![(name.clone(), body.clone())], Arc::new(Knobs::default()));
    let h = home("llama", port);
    h.gh.pages.lock().unwrap().insert(format!("{LLAMA}/tags/{TESTED}"), json!({ "tag_name": TESTED, "assets": [asset("ggml-org/llama.cpp", TESTED, &name, &body, Some(format!("sha256:{}", sha256(&body))))] }));
    let r = call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!((r.body["phase"].clone(), r.body["steps"].clone()), (json!("finding"), json!(["finding", "downloading", "checking", "unpacking", "done"])), "{}", r.body);
    let l = wait_for(&h.brain, "engine:llamacpp", finished);
    assert_eq!((l["state"].clone(), l["note"].clone()), (json!("done"), json!(format!("{name} ({TESTED})"))), "{l}");
    let dir = h.root.join("home").join("llama.cpp");
    assert_eq!(read(&dir.join("llama-server")), "new server");
    assert!(dir.join("libggml.so").exists() && !dir.join("build/bin/llama-server").exists() && !dir.join(format!("{name}.part")).exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.join("llama-server")).unwrap().permissions().mode() & 0o777, 0o755);
    }
    let m = marker(&dir.join("bob-llamacpp.json"));
    assert_eq!((m["version"].clone(), m["asset"].clone(), m["print"].clone()), (json!(TESTED), json!(name), json!(format!("sha256:{}", sha256(&body)))));
    let ran = h.gh.ran.lock().unwrap().clone();
    assert_eq!(ran.len(), 1);
    assert_eq!((ran[0].0.as_str(), ran[0].1[0].as_str(), ran[0].1[3].as_str()), ("tar", "-xf", dir.to_str().unwrap()));

    // Again: it goes in beside the old one and takes its place; the old one is kept.
    std::fs::write(dir.join("bob-llamacpp.json"), json!({ "version": "b12000", "print": "old" }).to_string()).unwrap();
    std::fs::write(dir.join("llama-server"), "old server").unwrap();
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp" })).status, 200);
    let l = wait_for(&h.brain, "engine:llamacpp", finished);
    assert_eq!(l["state"], "done", "{l}");
    let prev = h.root.join("home/llama.cpp.previous");
    assert_eq!((read(&dir.join("llama-server")), read(&prev.join("llama-server"))), ("new server".to_string(), "old server".to_string()));
    assert!(!h.root.join("home/llama.cpp.new").exists());
    assert_eq!(marker(&dir.join("bob-llamacpp.json"))["version"], TESTED);

    // Go back: the two change places, and the build left is held until Try again.
    let r = call(&h.brain, "/api/engines/back", json!({ "id": "llamacpp" }));
    assert_eq!(r.body, json!({ "version": "b12000", "previous": TESTED, "restart": true }));
    assert_eq!(read(&dir.join("llama-server")), "old server");
    let held = marker(&h.root.join("home/engine-blocked.json"));
    assert_eq!((held["engine"].clone(), held["version"].clone(), held["previous"].clone(), held["manual"].clone()), (json!("llamacpp"), json!(TESTED), json!("b12000"), json!(true)), "{held}");
    // Try again: back the other way, and the hold goes.
    let r = call(&h.brain, "/api/engines/back", json!({ "id": "llamacpp" }));
    assert_eq!(r.body, json!({ "version": TESTED, "previous": "b12000", "restart": true }));
    assert!(!h.root.join("home/engine-blocked.json").exists());
    // Remove: Bob's own copy and the one kept go.
    assert_eq!(call(&h.brain, "/api/engines/remove", json!({ "id": "llamacpp" })).body, json!({ "removed": "llamacpp", "restart": true }));
    assert!(!dir.exists() && !prev.exists());
    let r = call(&h.brain, "/api/engines/remove", json!({ "id": "llamacpp" }));
    assert_eq!((r.status, r.body.clone()), (409, json!({ "error": "llama.cpp isn't here." })));
}

/// An update with its library files missing never takes the old one's place: it is kept aside with what it lacks.
/// "Download the missing files" fetches only those, from the release the kept update came from, and puts it in.
#[test]
fn an_incomplete_update_is_kept_aside_until_its_files_come() {
    let part = archive(&[("llama-server", "newest server")]);
    let whole = archive(&[("llama-server", "other server"), ("libggml.so", "ggml"), ("libggml-base.so", "base")]);
    let (pn, wn) = ("llama-b12400-bin-ubuntu-x64.tar.gz".to_string(), "llama-b12400-bin-ubuntu-vulkan-x64.tar.gz".to_string());
    let port = serve(vec![(pn.clone(), part.clone()), (wn.clone(), whole.clone())], Arc::new(Knobs::default()));
    let h = home("incomplete", port);
    // The newest build ("Get newer build"): the processor build, which (here) came without its libraries.
    let newest = json!({ "tag_name": "b12400", "assets": [asset("ggml-org/llama.cpp", "b12400", &pn, &part, Some(format!("sha256:{}", sha256(&part))))] });
    h.gh.pages.lock().unwrap().insert(format!("{LLAMA}?per_page=15"), json!([{ "tag_name": "b12401", "draft": true, "assets": [] }, newest]));
    let dir = h.root.join("home").join("llama.cpp");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("llama-server"), "old server").unwrap();
    std::fs::write(dir.join("libggml.so"), "old ggml").unwrap();
    std::fs::write(dir.join("bob-llamacpp.json"), json!({ "version": "b12000" }).to_string()).unwrap();
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp@newest" })).status, 200);
    let l = wait_for(&h.brain, "engine:llamacpp@newest", finished);
    assert_eq!(l["state"], "failed", "a missing part is not worth another try: {l}");
    assert_eq!(l["error"], "The new llama.cpp download is missing the llama.cpp library files (ggml), so I didn't put it in: it couldn't run a brain. I kept the llama.cpp you have, so nothing changed. Press Download the missing files on llama.cpp in Settings, Engines, and I'll fetch only those.");
    assert_eq!(read(&dir.join("llama-server")), "old server");
    let kept = h.root.join("home/llama.cpp.incomplete");
    let note = marker(&kept.join("bob-incomplete.json"));
    assert_eq!((note["missing"].clone(), note["mark"]["version"].clone()), (json!(["llama"]), json!("b12400")), "{note}");

    // The missing files: the release named in the kept update's mark (b12400), its vulkan build this time. What is
    // there already stays (its llama-server), only the libraries come.
    h.gh.pages.lock().unwrap().insert(format!("{LLAMA}/tags/b12400"), json!({ "tag_name": "b12400", "assets": [asset("ggml-org/llama.cpp", "b12400", &wn, &whole, Some(format!("sha256:{}", sha256(&whole))))] }));
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp@missing" })).status, 200);
    let l = wait_for(&h.brain, "engine:llamacpp@missing", finished);
    assert_eq!((l["state"].clone(), l["note"].clone()), (json!("done"), json!(format!("{wn} (b12400)"))), "{l}");
    assert_eq!((read(&dir.join("llama-server")), read(&dir.join("libggml-base.so"))), ("newest server".to_string(), "base".to_string()));
    assert_eq!(read(&h.root.join("home/llama.cpp.previous/llama-server")), "old server");
    assert!(!kept.exists() && !dir.join("bob-incomplete.json").exists());
    assert_eq!(marker(&dir.join("bob-llamacpp.json"))["version"], "b12400");
    // Nothing waits for files now.
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp@missing", "again": 1 })).status, 200);
    let l = wait_for(&h.brain, "engine:llamacpp@missing", |l| l["state"] == "failed" || l["tries"].as_u64().unwrap_or(0) > 0);
    assert_eq!(l["error"], "There's no unfinished llama.cpp update waiting for files.");
}

/// Brain Engine: llama.cpp's tested build with Brain Engine's own files on top (its pre-release), put together beside
/// the engine and swapped in; the marker names both releases.
#[test]
fn brain_engine_goes_on_top_of_the_tested_llama_cpp() {
    let base = archive(&[("llama-server", "plain server"), ("libggml.so", "ggml"), ("libllama.so", "plain llama")]);
    let tag = lightsmith_brain::releases::engine_for(&Machine::test(), "brainengine").unwrap()["tag"].as_str().unwrap().to_string();
    let own = archive(&[("llama-server", "brain engine server"), ("libllama.so", "brain llama"), ("libggml-cuda.so", "own cuda")]);
    let (bn, on) = (format!("llama-{TESTED}-bin-ubuntu-x64.tar.gz"), format!("{tag}-linux-x64.tar.gz"));
    let port = serve(vec![(bn.clone(), base.clone()), (on.clone(), own.clone())], Arc::new(Knobs::default()));
    let h = home("overlay", port);
    {
        let mut p = h.gh.pages.lock().unwrap();
        p.insert(format!("{LLAMA}/tags/{TESTED}"), json!({ "tag_name": TESTED, "assets": [asset("ggml-org/llama.cpp", TESTED, &bn, &base, Some(format!("sha256:{}", sha256(&base))))] }));
        p.insert(format!("https://api.github.com/repos/MouseWurX/Bob/releases/tags/{tag}"), json!({ "tag_name": tag, "prerelease": true, "assets": [asset("MouseWurX/Bob", &tag, &on, &own, Some(format!("sha256:{}", sha256(&own))))] }));
    }
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:brainengine" })).status, 200);
    let l = wait_for(&h.brain, "engine:brainengine", finished);
    assert_eq!((l["state"].clone(), l["note"].clone()), (json!("done"), json!(format!("{on} ({tag})"))), "{l}");
    let dir = h.root.join("home/brain-engine");
    assert_eq!((read(&dir.join("llama-server")), read(&dir.join("libllama.so")), read(&dir.join("libggml.so"))), ("brain engine server".into(), "brain llama".into(), "ggml".into()));
    // Over a build that isn't the CUDA one, Lamplight's own CUDA file stays out (it could not load there).
    assert!(!dir.join("libggml-cuda.so").exists());
    let m = marker(&dir.join("bob-brainengine.json"));
    assert_eq!((m["version"].clone(), m["base"].clone(), m["asset"].clone()), (json!(tag), json!(TESTED), json!(on)));
    assert!(!h.root.join("home/brain-engine.new").exists() && !h.root.join("home/brain-engine.new.own").exists());
}

/// What is refused: a file that came through damaged, one with no checksum, a link redirected somewhere untrusted,
/// an engine with no build for this computer (with its reason), and the engines this port can't set up yet (501,
/// before anything is added).
#[test]
fn damaged_unchecked_and_untrusted_downloads_are_refused() {
    let body = whole_llama();
    let name = format!("llama-{TESTED}-bin-ubuntu-x64.tar.gz");
    let port = serve(vec![(name.clone(), body.clone())], Arc::new(Knobs::default()));
    let h = home("refused", port);
    let dir = h.root.join("home").join("llama.cpp");
    let set = |a: Value| {
        h.gh.pages.lock().unwrap().insert(format!("{LLAMA}/tags/{TESTED}"), json!({ "tag_name": TESTED, "assets": [a] }));
    };
    // Each try ends failed (not worth another try) or waiting for another (the rest); either way it is taken off.
    let try_once = |again: u32| -> Value {
        assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp", "n": again })).status, 200);
        let l = wait_for(&h.brain, "engine:llamacpp", finished);
        call(&h.brain, "/api/models/cancel", json!({ "id": "engine:llamacpp" }));
        call(&h.brain, "/api/models/remove", json!({ "id": "engine:llamacpp" }));
        l
    };
    set(asset("ggml-org/llama.cpp", TESTED, &name, &body, Some(format!("sha256:{}", "0".repeat(64)))));
    assert_eq!(try_once(1)["error"], format!("{name} came through damaged (checksum didn't match)."));
    set(asset("ggml-org/llama.cpp", TESTED, &name, &body, None));
    assert_eq!(try_once(2)["error"], format!("GitHub gave no checksum for {name}, so I won't install it."));
    let mut bad = asset("ggml-org/llama.cpp", TESTED, &name, &body, Some(format!("sha256:{}", sha256(&body))));
    bad["browser_download_url"] = json!(format!("https://github.com/bad/{name}"));
    set(bad);
    assert_eq!(try_once(3)["error"], "The download was redirected somewhere I don't trust. Stopped.");
    let mut off = asset("ggml-org/llama.cpp", TESTED, &name, &body, Some(format!("sha256:{}", sha256(&body))));
    off["browser_download_url"] = json!(format!("https://example.com/{name}"));
    set(off);
    assert_eq!(try_once(4)["error"], "That download isn't from where it should be. Stopped.");
    assert!(!dir.join("llama-server").exists());
    // No build for this computer: the reason, after the usual tries.
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:ffmpeg" })).status, 200);
    let l = wait_for(&h.brain, "engine:ffmpeg", |l| l["tries"].as_u64().unwrap_or(0) > 0);
    assert!(l["error"].as_str().unwrap().starts_with("On Linux, install FFmpeg"), "{l}");
    call(&h.brain, "/api/models/cancel", json!({ "id": "engine:ffmpeg" }));
    // Set up after its download (the Python workshop): not ported, refused before anything is added.
    let before = read(&h.root.join("home/inn/bob/downloads.json"));
    let r = call(&h.brain, "/api/models/download", json!({ "id": "engine:kokoro" }));
    assert_eq!(r.status, 501, "{}", r.body);
    assert_eq!(read(&h.root.join("home/inn/bob/downloads.json")), before);
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:nope" })).status, 409);
}

/// Pause stops an engine's download (it starts over when resumed), and nothing is left in its folder.
#[test]
fn a_paused_engine_starts_over() {
    let body = whole_llama();
    let name = format!("llama-{TESTED}-bin-ubuntu-x64.tar.gz");
    let k = Arc::new(Knobs::default());
    k.slow.store(true, Ordering::SeqCst);
    let port = serve(vec![(name.clone(), body.clone())], k.clone());
    let h = home("pause", port);
    h.gh.pages.lock().unwrap().insert(format!("{LLAMA}/tags/{TESTED}"), json!({ "tag_name": TESTED, "assets": [asset("ggml-org/llama.cpp", TESTED, &name, &body, Some(format!("sha256:{}", sha256(&body))))] }));
    assert_eq!(call(&h.brain, "/api/models/download", json!({ "id": "engine:llamacpp" })).status, 200);
    wait_for(&h.brain, "engine:llamacpp", |l| l["done"].as_u64().unwrap_or(0) > 20_000);
    assert_eq!(call(&h.brain, "/api/models/pause", json!({ "id": "engine:llamacpp" })).body, json!({ "ok": true }));
    let l = wait_for(&h.brain, "engine:llamacpp", |l| l["state"] == "paused");
    assert_eq!(l["note"], "Paused. An engine starts over when resumed.");
    k.slow.store(false, Ordering::SeqCst);
    assert_eq!(call(&h.brain, "/api/models/resume", json!({ "id": "engine:llamacpp" })).body, json!({ "ok": true }));
    let l = wait_for(&h.brain, "engine:llamacpp", finished);
    assert_eq!(l["state"], "done", "{l}");
    assert_eq!(read(&h.root.join("home/llama.cpp/llama-server")), "new server");
    // The release link went through GitHub's redirect each time.
    assert!(k.gets.lock().unwrap().iter().any(|g| g.starts_with("release-assets.githubusercontent.com/dl/")));
}
