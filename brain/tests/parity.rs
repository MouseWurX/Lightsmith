// Parity: lightsmith-brain must answer exactly as Bob's Node brain does, on the same home folder.
//
// For each home in tests/homes/ and its calls in tests/cases.json, two fresh copies of the home are made in a temp
// folder. Bob's real brain (src/server.js from a Bob checkout) is started on one copy, with nothing reachable (no
// engine, a dead Ollama address, TZ=UTC), and answers the calls; lightsmith-brain answers the same calls on the other.
// Status and JSON bodies must match, with the temp folder written as <HOME> and the pointers in "ignore" left out.
//
// Which Bob: only BOB_APP (its app/ folder) names one, never a checkout that happens to sit nearby. Without it, the
// answers recorded last time (tests/golden/<home>.json) stand in for Node, so the test still runs on any computer.
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test parity
// Needs Node 20 or newer on the PATH only when a Bob checkout is used.

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// node from the test's own PATH, found here because the brain's PATH is NO_PATH (a command is looked up in the
/// child's PATH once that is set).
fn node_exe() -> PathBuf {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|f| f.is_file()))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// The PATH both brains get: a folder that doesn't exist.
const NO_PATH: &str = if cfg!(windows) { "C:\\nonexistent-path" } else { "/nonexistent-path" };
const HERE: &str = env!("CARGO_MANIFEST_DIR");

struct Kid(Child);
impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let p = std::env::temp_dir().join(format!("ls-parity-{tag}-{}-{}", std::process::id(), now_nanos()));
    std::fs::create_dir_all(&p).unwrap();
    Temp(p)
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
}

fn copy_dir(from: &Path, to: &Path, root: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &t, root);
        } else if let Some((real, size)) = name.rsplit_once(".sparse-").and_then(|(r, n)| n.parse::<u64>().ok().map(|n| (r.to_string(), n))) {
            // A big model file kept small in the repository: "<name>.sparse-<bytes>" is copied as <name> and stretched
            // to that many bytes without writing them (a sparse file), so model scans and size checks see a real size.
            let to = to.join(real);
            std::fs::copy(e.path(), &to).unwrap();
            lightsmith_brain::engine::gguf::stretch(&std::fs::OpenOptions::new().write(true).open(&to).unwrap(), size).unwrap();
        } else {
            copy_file(&e.path(), &t, root);
        }
    }
}

/// Copies one file. In a .json or .md file, <ROOT> becomes the copy's root folder, so a home can name its own
/// folders (a project, a Save folder, a brain file) by full path.
fn copy_file(from: &Path, to: &Path, root: &Path) {
    let text = matches!(from.extension().and_then(|x| x.to_str()), Some("json" | "md")).then(|| std::fs::read_to_string(from).ok()).flatten();
    match text {
        Some(t) if t.contains("<ROOT>") => std::fs::write(to, t.replace("<ROOT>", &root.to_string_lossy())).unwrap(),
        _ => {
            std::fs::copy(from, to).unwrap();
        }
    }
}

/// A home copy laid out as Bob expects: <root>/config.json and <root>/home (BOB_AGENT_DIR).
/// tests/homes/<name>/config.json is the config; anything in tests/homes/<name>/home/ is the home's files.
fn lay_out(name: &str, root: &Path) -> (PathBuf, PathBuf) {
    let src = Path::new(HERE).join("tests/homes").join(name);
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    if src.join("home").is_dir() {
        copy_dir(&src.join("home"), &home, root);
    }
    let cfg = root.join("config.json");
    copy_file(&src.join("config.json"), &cfg, root);
    (cfg, home)
}

fn bob_app() -> Option<PathBuf> {
    bob::app("src/server.js")
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start_node(app: &Path, cfg: &Path, home: &Path) -> (Kid, u16) {
    let port = free_port();
    let mut kid = Command::new(node_exe())
        .arg(app.join("src/server.js"))
        .env("BOB_TEST", "1")
        .env("TZ", "UTC")
        .env("BOB_CONFIG", cfg)
        .env("BOB_AGENT_DIR", home)
        .env("BOB_OLLAMA_URL", "http://127.0.0.1:9")
        .env("BOB_PORT", port.to_string())
        // Nothing on the PATH: programs installed on the computer running the test (uv, ollama, ...) never change
        // Node's answers. Node itself is found with the test's own PATH.
        .env("PATH", NO_PATH)
        .env_remove("Path")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("node on the PATH (Node 20 or newer)");
    let mut line = String::new();
    BufReader::new(kid.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    assert!(line.contains("open for business"), "Bob's brain said {line:?}");
    (Kid(kid), port)
}

/// One plain HTTP/1.1 request, read to the end (Connection: close). No client crate needed.
fn http(port: u16, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-bob: 1\r\nOrigin: http://127.0.0.1:{port}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{b}",
        b.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8_lossy(&raw);
    let (h, rest) = text.split_once("\r\n\r\n").unwrap();
    let status: u16 = h.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = if h.to_ascii_lowercase().contains("transfer-encoding: chunked") { unchunk(rest) } else { rest.to_string() };
    (status, serde_json::from_str(&body).unwrap_or(Value::String(body)))
}

fn unchunk(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((n, rest)) = s.split_once("\r\n") {
        let n = usize::from_str_radix(n.trim(), 16).unwrap_or(0);
        if n == 0 {
            break;
        }
        out.push_str(&rest[..n]);
        s = &rest[n + 2..];
    }
    out
}

/// "GET /api/x?y=1" or "POST /api/x {json}".
fn parse_call(c: &str) -> (String, String, Option<Value>) {
    let mut it = c.splitn(3, ' ');
    let m = it.next().unwrap().to_string();
    let p = it.next().unwrap().to_string();
    let b = it.next().map(|j| serde_json::from_str(j).expect("call body is JSON"));
    (m, p, b)
}

fn rust_call(brain: &Brain, method: &str, path: &str, body: Option<Value>) -> Option<Reply> {
    let mut call = Call::get(path);
    call.method = method.into();
    call.body = body;
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    find(&groups, method, &call.path).map(|r| (r.handle)(brain, &call))
}

/// The temp root as <HOME>, in every string, with either slash.
fn scrub(v: &mut Value, root: &str) {
    match v {
        Value::String(s) => {
            if s.contains(root) {
                *s = s.replace(root, "<HOME>");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, root)),
        Value::Object(o) => o.values_mut().for_each(|x| scrub(x, root)),
        _ => {}
    }
}

fn drop_pointer(v: &mut Value, ptr: &str) {
    let (parent, last) = ptr.rsplit_once('/').unwrap();
    if let Some(Value::Object(o)) = v.pointer_mut(parent) {
        o.remove(last);
    }
}

fn clean(mut v: Value, root: &Path, path_only: &str, ignore: &Value) -> Value {
    scrub(&mut v, &root.to_string_lossy());
    if let Some(list) = ignore.get(path_only).and_then(Value::as_object) {
        for ptr in list.keys() {
            drop_pointer(&mut v, ptr);
        }
    }
    v
}

fn first_difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                let p = format!("{at}/{k}");
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => {
                        if let Some(d) = first_difference(l, r, &p) {
                            return Some(d);
                        }
                    }
                    (l, r) => return Some(format!("{p}: node {l:?}, rust {r:?}")),
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (l, r))| first_difference(l, r, &format!("{at}/{i}"))),
        _ if a == b => None,
        _ => Some(format!("{at}: node {a}, rust {b}")),
    }
}

/// Every file outside Bob's home the Rust side looked for and found while recording, with its text (null when it
/// isn't text), so a recorded run sees the same installed programs on any computer.
static OUTSIDE_SEEN: std::sync::Mutex<BTreeMap<String, Option<String>>> = std::sync::Mutex::new(BTreeMap::new());

fn logged_exists(p: &Path) -> bool {
    let found = p.exists();
    if found {
        OUTSIDE_SEEN.lock().unwrap().insert(p.to_string_lossy().into_owned(), std::fs::read_to_string(p).ok());
    }
    found
}

fn logged_read(p: &Path) -> Option<String> {
    let t = std::fs::read_to_string(p).ok();
    if t.is_some() {
        OUTSIDE_SEEN.lock().unwrap().insert(p.to_string_lossy().into_owned(), t.clone());
    }
    t
}

static RECORDED_OUTSIDE: std::sync::OnceLock<BTreeMap<String, Option<String>>> = std::sync::OnceLock::new();

fn recorded_exists(p: &Path) -> bool {
    RECORDED_OUTSIDE.get().is_some_and(|m| m.contains_key(p.to_string_lossy().as_ref()))
}

fn recorded_read(p: &Path) -> Option<String> {
    RECORDED_OUTSIDE.get().and_then(|m| m.get(p.to_string_lossy().as_ref()).cloned().flatten())
}

/// What the answers depend on about the computer they were recorded on.
fn record_machine(golden_dir: &Path) {
    let m = Machine::this_computer();
    let free = (m.disk_free)(&std::env::temp_dir());
    let v = json!({
        "outside": *OUTSIDE_SEEN.lock().unwrap(),
        "platform": m.platform, "arch": m.arch, "homeDir": m.home_dir, "userName": m.user_name, "totalMem": m.total_mem,
        "cpuModel": m.cpu_model, "gpu": m.gpu, "appDir": m.app_dir, "diskFree": free,
        "env": m.env.iter().filter(|(k, _)| ["USER", "USERNAME", "HOME", "USERPROFILE", "APPDATA", "XDG_CONFIG_HOME", "OLLAMA_MODELS"].contains(&k.as_str())).collect::<BTreeMap<_, _>>(),
    });
    std::fs::write(golden_dir.join("MACHINE.json"), serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
}

static RECORDED_FREE: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();

fn recorded_free(_: &Path) -> Option<u64> {
    RECORDED_FREE.get().copied().flatten()
}

fn recorded_machine(golden_dir: &Path) -> Machine {
    let t = std::fs::read_to_string(golden_dir.join("MACHINE.json")).expect("tests/golden/MACHINE.json (record again with BOB_APP)");
    let v: Value = serde_json::from_str(&t).unwrap();
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let _ = RECORDED_FREE.set(v["diskFree"].as_u64());
    let mut m = Machine::test();
    m.platform = s("platform");
    m.arch = s("arch");
    m.home_dir = PathBuf::from(s("homeDir"));
    m.user_name = s("userName");
    m.total_mem = v["totalMem"].as_u64();
    m.cpu_model = s("cpuModel");
    m.gpu = Some(v["gpu"].clone()).filter(|g| !g.is_null());
    m.app_dir = PathBuf::from(s("appDir"));
    m.disk_free = recorded_free;
    let outside: BTreeMap<String, Option<String>> = v["outside"].as_object().map(|o| o.iter().map(|(k, x)| (k.clone(), x.as_str().map(String::from))).collect()).unwrap_or_default();
    let _ = RECORDED_OUTSIDE.set(outside);
    m.outside_exists = recorded_exists;
    m.outside_read = recorded_read;
    m.env = v["env"].as_object().map(|o| o.iter().map(|(k, x)| (k.clone(), x.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
    m
}

#[test]
fn rust_answers_as_node_does() {
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(HERE).join("tests/cases.json")).unwrap()).unwrap();
    let ignore = &cases["ignore"];
    let app = bob_app();
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    assert!(!record || app.is_some(), "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
    let golden_dir = Path::new(HERE).join("tests/golden");
    let against = bob::against(app.as_deref(), &golden_dir);
    eprintln!("parity: {against}");
    if record {
        bob::record(&golden_dir, app.as_deref().unwrap());
    }
    let mut failures = Vec::new();
    let mut compared = 0;
    for (name, calls) in cases["homes"].as_object().unwrap() {
        let calls: Vec<&str> = calls.as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
        let golden_file = Path::new(HERE).join("tests/golden").join(format!("{name}.json"));
        // Node's answers: live, or as recorded.
        let node: BTreeMap<String, Value> = match &app {
            Some(app) => {
                let t = temp(&format!("node-{name}"));
                let (cfg, home) = lay_out(name, &t.0);
                let (_kid, port) = start_node(app, &cfg, &home);
                let mut m = BTreeMap::new();
                for c in &calls {
                    let (method, path, body) = parse_call(c);
                    let (status, v) = http(port, &method, &path, body.as_ref());
                    let path_only = path.split('?').next().unwrap();
                    m.insert(c.to_string(), json!({ "status": status, "body": clean(v, &t.0, path_only, ignore) }));
                }
                if record {
                    std::fs::create_dir_all(golden_file.parent().unwrap()).unwrap();
                    std::fs::write(&golden_file, serde_json::to_string_pretty(&m).unwrap() + "\n").unwrap();
                }
                m
            }
            None => match std::fs::read_to_string(&golden_file) {
                // The pointers in "ignore" are left out of recorded answers too, so one added later needs no new recording.
                Ok(t) => {
                    let mut m: BTreeMap<String, Value> = serde_json::from_str(&t).unwrap();
                    for (c, v) in m.iter_mut() {
                        let path_only = parse_call(c).1.split('?').next().unwrap().to_string();
                        if let (Some(list), Some(body)) = (ignore.get(&path_only).and_then(Value::as_object), v.get_mut("body")) {
                            list.keys().for_each(|ptr| drop_pointer(body, ptr));
                        }
                    }
                    m
                }
                Err(_) => {
                    eprintln!("parity: {name}: nothing recorded yet");
                    continue;
                }
            },
        };
        // Rust's answers on a fresh copy.
        let t = temp(&format!("rust-{name}"));
        let (cfg, home) = lay_out(name, &t.0);
        let home_dir = Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(cfg.to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(home.to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        // Live: this computer, as Node sees it. Recorded: the computer the answers were recorded on (MACHINE.json),
        // so the test never depends on the one it runs on (memory, disk, user name, system). Either way with the
        // environment keys Node is started with (start_node).
        let mut machine = if app.is_some() { Machine::this_computer() } else { recorded_machine(&golden_dir) };
        if app.is_some() {
            machine.outside_exists = logged_exists;
            machine.outside_read = logged_read;
        }
        machine.env.remove("Path");
        for (k, v) in [("BOB_TEST", "1"), ("TZ", "UTC"), ("BOB_OLLAMA_URL", "http://127.0.0.1:9"), ("PATH", NO_PATH)] {
            machine.env.insert(k.into(), v.into());
        }
        machine.time_zone = "UTC".into();
        let brain = Brain::with_machine(home_dir, machine);
        for c in &calls {
            let (method, path, body) = parse_call(c);
            let Some(r) = rust_call(&brain, &method, &path, body) else { continue };
            let Some(want) = node.get(*c) else {
                failures.push(format!("{name}: {c}: no recorded Node answer (record again)"));
                continue;
            };
            compared += 1;
            let path_only = path.split('?').next().unwrap();
            let got = json!({ "status": r.status, "body": clean(r.body, &t.0, path_only, ignore) });
            if let Some(d) = first_difference(want, &got, "") {
                failures.push(format!("{name}: {c}: {d}"));
            }
        }
    }
    eprintln!("parity: {compared} answers compared");
    // After the Rust side ran, so the files it found outside Bob's home are known.
    if record {
        record_machine(&golden_dir);
    }
    assert!(failures.is_empty(), "Rust differs from Node ({against}):\n  {}", failures.join("\n  "));
}
