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

#[path = "support/mask.rs"]
mod mask;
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

fn now_ms() -> u128 {
    now_nanos() / 1_000_000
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
/// folders (a project, a Save folder, a brain file) by full path. On Windows the rest of such a path takes \\, as
/// Bob there would have written it, and a home's shell-script program becomes the stand-in (see `stand_in`).
fn copy_file(from: &Path, to: &Path, root: &Path) {
    if cfg!(windows) && stand_in(from, to) {
        return;
    }
    let text = matches!(from.extension().and_then(|x| x.to_str()), Some("json" | "md")).then(|| std::fs::read_to_string(from).ok()).flatten();
    match text {
        Some(t) if t.contains("<ROOT>") => {
            // Inside JSON text the folder goes in escaped: a Windows folder's \ would otherwise break the file.
            let json = from.extension().is_some_and(|x| x == "json");
            std::fs::write(to, at_root(&t, "<ROOT>", &root.to_string_lossy(), json)).unwrap()
        }
        _ => {
            std::fs::copy(from, to).unwrap();
        }
    }
}

/// `marker` as the folder `root`, and on Windows each / in the path after it as \ (\\ in JSON text), up to the first
/// character that can't be in one of the tests' paths.
fn at_root(t: &str, marker: &str, root: &str, json: bool) -> String {
    let esc = |s: &str| if json { serde_json::to_string(s).unwrap().trim_matches('"').to_string() } else { s.to_string() };
    let sep = if cfg!(windows) { esc("\\") } else { "/".to_string() };
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find(marker) {
        out.push_str(&rest[..i]);
        out.push_str(&esc(root));
        rest = &rest[i + marker.len()..];
        while let Some(c) = rest.chars().next().filter(|c| c.is_alphanumeric() || "._-/~+ ".contains(*c)) {
            if c == '/' {
                out.push_str(&sep);
            } else {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out.push_str(rest);
    out
}

/// The homes' programs that Linux is not allowed to run (no x in their mode) and that a call does try to run, so Node
/// got EACCES there.
const NOT_RUNNABLE: [&str; 1] = ["status-coding/home/brain-engine/llama-server"];

/// On Windows a home's program, a small shell script on Linux, can't run. In its place goes the stand-in program
/// (tests/support/stand_in.rs) with what the script does added to its end, so Rust sees the same output and exit code
/// Node saw on Linux. One that a call tries to run though Linux can't is kept, with running it denied, so Windows
/// refuses to start it with "access denied" as Linux refuses the file. A script Linux can't run is copied as it is. False for any other
/// file.
fn stand_in(from: &Path, to: &Path) -> bool {
    let rel = from.strip_prefix(Path::new(HERE).join("tests/homes")).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default();
    if NOT_RUNNABLE.contains(&rel.as_str()) {
        // Copied as it is, with running it denied to everyone (Windows' own icacls), so starting it fails with access
        // denied as Linux's start fails on a file with no x. Reading it and seeing it as a file still work.
        std::fs::copy(from, to).unwrap();
        let st = std::process::Command::new("icacls").arg(to).args(["/deny", "*S-1-1-0:(X)"]).stdout(std::process::Stdio::null()).status();
        assert!(st.is_ok_and(|s| s.success()), "icacls could not deny running {}", to.display());
        return true;
    }
    let Ok(script) = std::fs::read_to_string(from) else { return false };
    if from.extension().is_some() || !script.starts_with("#!/bin/sh") || !runnable(from) {
        return false;
    }
    let (code, out) = sh_said(&script);
    let mut b = std::fs::read(env!("CARGO_BIN_EXE_stand-in")).unwrap();
    b.extend_from_slice(format!("\0stand-in\0{code}\n{out}").as_bytes());
    std::fs::write(to, b).unwrap();
    true
}

/// The homes' shell scripts that have no x in their mode, so Linux won't run them (Windows doesn't know the mode).
const RUNS_ON_LINUX_NOT: [&str; 4] = ["hands/home/audio-workshop/uvx", "lab-brains/home/trainer/venv/bin/python", "voice/home/audio-workshop/venv-kokoro/bin/python", "voice/home/piper/piper"];

fn runnable(from: &Path) -> bool {
    let rel = from.strip_prefix(Path::new(HERE).join("tests/homes")).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default();
    !RUNS_ON_LINUX_NOT.contains(&rel.as_str())
}

/// What one of the homes' shell scripts prints and its exit code. They use only comments, echo, exit and one
/// "while read ... printf" loop over a here-document.
fn sh_said(script: &str) -> (i32, String) {
    let mut out = String::new();
    let mut lines = script.lines();
    while let Some(l) = lines.next() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(x) = l.strip_prefix("echo ") {
            out.push_str(x.trim().trim_matches('\''));
            out.push('\n');
        } else if let Some(x) = l.strip_prefix("exit ") {
            return (x.trim().parse().expect("exit code"), out);
        } else if let Some(tag) = l.strip_prefix("while IFS= read -r line; do printf '%s\\n' \"$line\"; done <<'").and_then(|t| t.strip_suffix('\'')) {
            for h in lines.by_ref().take_while(|h| *h != tag) {
                out.push_str(h);
                out.push('\n');
            }
        } else {
            panic!("a home's script does more than the stand-in knows: {l}");
        }
    }
    (0, out)
}

#[cfg(unix)]
#[test]
fn the_homes_programs_are_ones_the_stand_in_can_play() {
    use std::os::unix::fs::PermissionsExt;
    fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                walk(&e.path(), out);
            } else {
                out.push(e.path());
            }
        }
    }
    let homes = Path::new(HERE).join("tests/homes");
    let mut all = vec![];
    walk(&homes, &mut all);
    for p in all {
        let rel = p.strip_prefix(&homes).unwrap().to_string_lossy().into_owned();
        let runs = std::fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0;
        let script = std::fs::read(&p).unwrap().starts_with(b"#!/bin/sh");
        if NOT_RUNNABLE.contains(&rel.as_str()) {
            assert!(!runs, "{rel} is listed as not runnable but its mode lets it run");
        } else if runs {
            assert!(script && p.extension().is_none(), "{rel}: a home's program must be a shell script with no extension");
            let _ = sh_said(&std::fs::read_to_string(&p).unwrap());
        }
        assert_eq!(runs, script && runnable(&p), "{rel}: RUNS_ON_LINUX_NOT must list the scripts Linux can't run");
    }
    assert_eq!(sh_said("#!/bin/sh\necho 'usage: x [o]'\nexit 3\n"), (3, "usage: x [o]\n".to_string()));
    assert_eq!(sh_said("#!/bin/sh\nwhile IFS= read -r line; do printf '%s\\n' \"$line\"; done <<'H'\na\n  b\nH\n"), (0, "a\n  b\n".to_string()));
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
    // A second back, as some file systems keep times to the second.
    let t0 = std::time::SystemTime::now() - Duration::from_secs(1);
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
    wait_for_first_scan(home, t0);
    (Kid(kid), port)
}

/// Node walks the model folders once at start and writes inn/bob/model-scan.json when the walk ends, which could fall
/// inside any early call (a GET /api/models before it, or a write's files after it). The calls wait for that walk, so
/// every call sees the same scan and no call is charged with its file.
fn wait_for_first_scan(home: &Path, started: std::time::SystemTime) {
    let f = home.join("inn").join("bob").join("model-scan.json");
    let t0 = std::time::Instant::now();
    loop {
        let fresh = std::fs::metadata(&f).and_then(|m| m.modified()).is_ok_and(|t| t >= started);
        let whole = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some();
        if fresh && whole {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "Node's first walk of the model folders didn't end ({})", f.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// One plain HTTP/1.1 request, read to the end (Connection: close). No client crate needed.
fn http(port: u16, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    let (method, privacy) = privacy_ok(method);
    let privacy = if privacy.is_empty() { String::new() } else { format!("x-bob-privacy-ok: {privacy}\r\n") };
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-bob: 1\r\n{privacy}Origin: http://127.0.0.1:{port}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{b}",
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

/// <HOME> in a call's body is the home copy it is sent to (a folder for the Save folder, say), in every string.
fn at_home(body: Option<Value>, root: &Path) -> Option<Value> {
    fn walk(v: Value, root: &str) -> Value {
        match v {
            Value::String(s) => Value::String(at_root(&s, "<HOME>", root, false)),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| walk(x, root)).collect()),
            Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, walk(x, root))).collect()),
            x => x,
        }
    }
    body.map(|b| walk(b, &root.to_string_lossy()))
}

/// "POST!web-search /api/settings ..." sends x-bob-privacy-ok: web-search, as the page does once its privacy card
/// is confirmed.
fn privacy_ok(method: &str) -> (&str, &str) {
    method.split_once('!').unwrap_or((method, ""))
}

fn rust_call(brain: &Brain, method: &str, path: &str, body: Option<Value>) -> Option<Reply> {
    let mut call = Call::get(path);
    let (method, privacy) = privacy_ok(method);
    call.method = method.into();
    call.privacy_ok = privacy.into();
    call.body = body;
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    find(&groups, method, &call.path).map(|r| (r.handle)(brain, &call))
}

/// The temp root as <HOME>, in every string, with either slash.
fn scrub(v: &mut Value, root: &str) {
    match v {
        Value::String(s) => {
            *s = mask::raw(s, root);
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

/// A file's bytes, or for a big one (a stand-in brain file, sparse and gigabytes long) only its size.
fn small_file(p: &Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(p).ok()?.len();
    if len > 4 << 20 {
        return Some(format!("<{len} bytes>").into_bytes());
    }
    std::fs::read(p).ok()
}

/// Every file under a home copy (config.json and home/), by its path with forward slashes.
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Some(b) = small_file(&p) {
                let rel = p.strip_prefix(root).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
                out.insert(rel, b);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The clock while a call ran, so the times it wrote can be told from the home's own.
#[derive(Clone, Copy)]
struct Window(u128, u128);

/// A file's text as compared: the temp folder as <HOME> (as written and as JSON writes it), and every time the call
/// stamped (milliseconds since 1970, or an ISO time, within a day of the call) as <NOW>.
fn masked(text: &str, root: &str, w: Window, json: bool) -> String {
    // A path after the folder reads with / as on Linux (mask.rs): in a JSON file Windows' \ is written \\.
    let mut t = if json { mask::json(text, root) } else { mask::raw(&text.replace(&root.replace('\\', "\\\\"), "<HOME>"), root) };
    let near = |ms: u128| ms + 86_400_000 >= w.0 && ms <= w.1 + 86_400_000;
    static MS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let ms = MS.get_or_init(|| regex::Regex::new(r"\b1[0-9]{12}(\.[0-9]+)?\b").unwrap());
    t = ms.replace_all(&t, |c: &regex::Captures| if c[0].split('.').next().unwrap().parse::<u128>().is_ok_and(near) { "<NOW>".to_string() } else { c[0].to_string() }).into_owned();
    static ISO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // An ISO time, or a time as a saved chat writes it ("2026-11-11 09:30", in UTC here).
    let iso = ISO.get_or_init(|| regex::Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::(\d{2})(\.\d+)?Z)?").unwrap());
    t = iso.replace_all(&t, |c: &regex::Captures| {
        let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
        let days = days_from_civil(n(1), n(2), n(3));
        let at = (((days * 24 + n(4)) * 60 + n(5)) * 60 + n(6)) as u128 * 1000;
        if near(at) { "<NOW>".to_string() } else { c[0].to_string() }
    }).into_owned();
    // A message stamped with a new id (chats.js newMsgId: eight random hex digits); ids the home came with stay.
    static ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let id = ID.get_or_init(|| regex::Regex::new(r#""id":(\s*)"([0-9a-f]{8})""#).unwrap());
    t = id.replace_all(&t, |c: &regex::Captures| if known_id(&c[2]) { c[0].to_string() } else { format!(r#""id":{}"<NEWID>""#, &c[1]) }).into_owned();
    // A Settings undo line's new id (eight random letters and digits, then its time).
    static UNDO_ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let undo = UNDO_ID.get_or_init(|| regex::Regex::new(r#""id":(\s*)"([0-9a-z]{8})"(,\s*"at":)"#).unwrap());
    undo.replace_all(&t, |c: &regex::Captures| if known_id(&c[2]) { c[0].to_string() } else { format!(r#""id":{}"<NEWID>"{}"#, &c[1], &c[3]) }).into_owned()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The eight-letter-or-digit words already in the home being tested: ids the home came with, never masked as new.
static KNOWN_IDS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn known_id(s: &str) -> bool {
    KNOWN_IDS.lock().unwrap().iter().any(|k| k == s)
}

fn learn_ids(root: &Path) {
    let re = regex::Regex::new(r"\b[0-9a-z]{8}\b").unwrap();
    let mut known = KNOWN_IDS.lock().unwrap();
    known.clear();
    for b in snapshot(root).values() {
        for m in re.find_iter(&String::from_utf8_lossy(b)) {
            known.push(m.as_str().to_string());
        }
    }
}

/// What a call changed on disk: each file made or changed, with its text (masked), and each one deleted as null.
/// Files in "ignoreFiles" (cases.json) are left out, each with its reason.
fn changes(before: &BTreeMap<String, Vec<u8>>, after: &BTreeMap<String, Vec<u8>>, root: &Path, w: Window, ignore: &Value) -> Value {
    let skip = |p: &str| ignore.as_object().is_some_and(|o| o.keys().any(|pat| match pat.strip_prefix('*') {
        Some(end) => p.ends_with(end),
        None => p == pat,
    }));
    let root_s = root.to_string_lossy();
    let mut out = serde_json::Map::new();
    for (p, b) in after {
        if skip(p) || before.get(p) == Some(b) {
            continue;
        }
        out.insert(p.clone(), Value::String(masked(&String::from_utf8_lossy(b), &root_s, w, p.ends_with(".json") || p.ends_with(".jsonl"))));
    }
    for p in before.keys() {
        if !skip(p) && !after.contains_key(p) {
            out.insert(p.clone(), Value::Null);
        }
    }
    Value::Object(out)
}

/// An answer is compared with the times the call stamped (and the new message ids) masked as in `masked`.
fn masked_value(v: Value, root: &Path, w: Window) -> Value {
    fn walk(v: Value, root: &str, w: Window) -> Value {
        let near = |ms: f64| ms + 86_400_000.0 >= w.0 as f64 && ms <= (w.1 + 86_400_000) as f64;
        match v {
            Value::Number(n) if n.as_f64().is_some_and(|f| (1e12..2e12).contains(&f) && near(f)) => json!("<NOW>"),
            Value::String(s) if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && !known_id(&s) => json!("<NEWID>"),
            Value::String(s) => Value::String(masked(&s, root, w, false)),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| walk(x, root, w)).collect()),
            // A Settings undo line (id, at, changes): its new id is eight random letters and digits.
            Value::Object(o) => {
                let undo_line = o.contains_key("at") && o.contains_key("changes");
                Value::Object(
                    o.into_iter()
                        .map(|(k, x)| match x {
                            Value::String(s) if undo_line && k == "id" && !known_id(&s) => (k, json!("<NEWID>")),
                            x => (k, walk(x, root, w)),
                        })
                        .collect(),
                )
            }
            other => other,
        }
    }
    walk(v, &root.to_string_lossy(), w)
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

/// The recorded computer's path as a key: on Windows a Linux path joined with Path::join gets \ before its last
/// parts ("/usr/lib/libreoffice\program"), which still names the same recorded file.
fn outside_key(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    if cfg!(windows) && s.starts_with('/') {
        s.replace('\\', "/")
    } else {
        s
    }
}

fn recorded_exists(p: &Path) -> bool {
    RECORDED_OUTSIDE.get().is_some_and(|m| m.contains_key(&outside_key(p)))
}

fn recorded_read(p: &Path) -> Option<String> {
    RECORDED_OUTSIDE.get().and_then(|m| m.get(&outside_key(p)).cloned().flatten())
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
        // Answers are kept by call: a write sent twice the same way would keep only its second answer.
        for (i, c) in calls.iter().enumerate() {
            assert!(c.starts_with("GET ") || !calls[..i].contains(c), "{name}: {c} is sent twice; add a field to tell them apart");
        }
        let golden_file = Path::new(HERE).join("tests/golden").join(format!("{name}.json"));
        // Node's answers: live, or as recorded.
        let node: BTreeMap<String, Value> = match &app {
            Some(app) => {
                let t = temp(&format!("node-{name}"));
                let (cfg, home) = lay_out(name, &t.0);
                learn_ids(&t.0);
                let (_kid, port) = start_node(app, &cfg, &home);
                let mut m = BTreeMap::new();
                for c in &calls {
                    let (method, path, body) = parse_call(c);
                    let body = at_home(body, &t.0);
                    let write = method != "GET";
                    let before = if write { snapshot(&t.0) } else { BTreeMap::new() };
                    let t0 = now_ms();
                    let (status, v) = http(port, &method, &path, body.as_ref());
                    let w = Window(t0, now_ms());
                    let path_only = path.split('?').next().unwrap();
                    let mut answer = json!({ "status": status, "body": masked_value(clean(v, &t.0, path_only, ignore), &t.0, w) });
                    if write {
                        answer["files"] = changes(&before, &snapshot(&t.0), &t.0, w, &cases["ignoreFiles"]);
                    }
                    m.insert(c.to_string(), answer);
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
        learn_ids(&t.0);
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
            let body = at_home(body, &t.0);
            let write = method != "GET";
            let before = if write { snapshot(&t.0) } else { BTreeMap::new() };
            let t0 = now_ms();
            let Some(r) = rust_call(&brain, &method, &path, body) else { continue };
            let w = Window(t0, now_ms());
            let Some(want) = node.get(*c) else {
                failures.push(format!("{name}: {c}: no recorded Node answer (record again)"));
                continue;
            };
            compared += 1;
            let path_only = path.split('?').next().unwrap();
            // A file answer goes out as its text; Node's text is read as JSON when it is JSON (http), so this is too.
            let body = match (&r.file, r.body) {
                (Some(_), Value::String(text)) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
                (_, b) => b,
            };
            let mut got = json!({ "status": r.status, "body": masked_value(clean(body, &t.0, path_only, ignore), &t.0, w) });
            if write {
                got["files"] = changes(&before, &snapshot(&t.0), &t.0, w, &cases["ignoreFiles"]);
            }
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
