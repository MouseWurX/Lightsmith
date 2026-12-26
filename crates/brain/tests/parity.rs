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
    set_times(&src, root);
    (cfg, home)
}

/// tests/homes/<name>/mtimes.json: { "home/inn/painter/old.png": <ms since 1970>, ... } sets those files' (and
/// folders') last-changed times in the copy, so a home can hold things that are months old (housekeeping's scan).
fn set_times(src: &Path, root: &Path) {
    let Ok(t) = std::fs::read_to_string(src.join("mtimes.json")) else { return };
    let v: Value = serde_json::from_str(&t).expect("mtimes.json is JSON");
    for (rel, ms) in v.as_object().unwrap() {
        let p = rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
        let at = std::time::UNIX_EPOCH + Duration::from_millis(ms.as_u64().expect("a time in milliseconds"));
        let mut o = std::fs::File::options();
        // A folder opens for reading on Mac and Linux; Windows needs write access and backup semantics for one.
        if p.is_dir() && !cfg!(windows) {
            o.read(true);
        } else {
            o.write(true);
        }
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, 0x0200_0000);
        let f = o.open(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        f.set_modified(at).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    }
}

/// Bob's settings folder (cfg.dataDir) for a home copy.
fn data_dir_of(cfg: &Path, home: &Path) -> PathBuf {
    Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(cfg.to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(home.to_string_lossy().into()),
        _ => None,
    })
    .unwrap()
    .data_dir
}

fn bob_app() -> Option<PathBuf> {
    bob::app("src/server.js")
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A home with a box-key.txt is a locked-box home: its made-up box key goes in a key file under the copy's root, which
/// stands in for the user's home folder (secret-box.js fileKeeper, ~/.config/bob/secret-box-<id>.key). Bob then
/// starts without BOB_TEST (which keeps a test Bob's box key in memory only) and with BOB_KEYS=store, so keys come
/// from the locked store alone. Returns the root for such a home.
fn box_root(name: &str, root: &Path, data_dir: &Path) -> Option<PathBuf> {
    let key = Path::new(HERE).join("tests/homes").join(name).join("box-key.txt");
    if !key.is_file() {
        return None;
    }
    let hex = std::fs::read_to_string(&key).unwrap().replace("\r\n", "\n");
    let mut m = Machine::test();
    m.home_dir = root.to_path_buf();
    let f = lightsmith_brain::secret_box::file_keeper_path(&m, data_dir);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, hex).unwrap();
    Some(root.to_path_buf())
}

fn start_node(app: &Path, cfg: &Path, home: &Path, boxed: Option<&Path>) -> (Kid, u16) {
    let port = free_port();
    // A second back, as some file systems keep times to the second.
    let t0 = std::time::SystemTime::now() - Duration::from_secs(1);
    let mut cmd = Command::new(node_exe());
    match boxed {
        Some(root) => cmd.env_remove("BOB_TEST").env("BOB_KEYS", "store").env("HOME", root).env("USERPROFILE", root),
        // Keys never come from the computer running the test: no keys outside the locked store (BOB_RENT_KEYS=off:
        // no environment, registry or ~/.config/bob/env).
        None => cmd.env("BOB_TEST", "1").env("BOB_RENT_KEYS", "off"),
    };
    let mut kid = cmd
        .arg(app.join("src/server.js"))
        .env("TZ", "UTC")
        .env("BOB_CONFIG", cfg)
        .env("BOB_AGENT_DIR", home)
        .env("BOB_OLLAMA_URL", "http://127.0.0.1:9")
        .env("BOB_PORT", port.to_string())
        // Nothing on the PATH: programs installed on the computer running the test (uv, ollama, ...) never change
        // Node's answers. Node itself is found with the test's own PATH.
        .env("PATH", NO_PATH)
        .env_remove("Path")
        // Claude Code's settings never come from the computer running the test: its folder is in the copy.
        .env("CLAUDE_CONFIG_DIR", home.join("claude-config"))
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

/// What a call sends: nothing, JSON, or a file from the home copy with its own content type.
enum Sent {
    None,
    Json(Value),
    /// (content type, the file's path in the copy, relative to its root).
    File(String, String),
}

impl Sent {
    fn bytes(&self, root: &Path) -> (String, Vec<u8>) {
        match self {
            Sent::None => ("application/json".into(), vec![]),
            Sent::Json(v) => ("application/json".into(), v.to_string().into_bytes()),
            Sent::File(ct, rel) => (ct.clone(), std::fs::read(rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part))).expect("the call's file is in the home")),
        }
    }
}

/// An answer as it came back: status, the headers compared (content type, content disposition) and the bytes.
struct Got {
    status: u16,
    content_type: String,
    disposition: Option<String>,
    bytes: Vec<u8>,
}

/// One plain HTTP/1.1 request, read to the end (Connection: close). No client crate needed.
fn http(port: u16, method: &str, path: &str, sent: &Sent, root: &Path) -> Got {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let (ct, b) = sent.bytes(root);
    let (method, privacy) = privacy_ok(method);
    let privacy = if privacy.is_empty() { String::new() } else { format!("x-bob-privacy-ok: {privacy}\r\n") };
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-bob: 1\r\n{privacy}Origin: http://127.0.0.1:{port}\r\ncontent-type: {ct}\r\ncontent-length: {}\r\n\r\n",
        b.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(&b).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let h = String::from_utf8_lossy(&raw[..at]).into_owned();
    let rest = &raw[at + 4..];
    let status: u16 = h.split_whitespace().nth(1).unwrap().parse().unwrap();
    let header = |name: &str| h.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
    let bytes = if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) { unchunk(rest) } else { rest.to_vec() };
    Got { status, content_type: header("content-type").unwrap_or_default(), disposition: header("content-disposition"), bytes }
}

fn unchunk(mut s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(at) = s.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&s[..at]).trim(), 16).unwrap_or(0);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&s[at + 2..at + 2 + n]);
        s = &s[at + 2 + n + 2..];
    }
    out
}

/// "GET /api/x?y=1", "POST /api/x {json}" or "POST /api/x @audio/webm:home/rec.webm" (that file of the copy, sent
/// as it is with that content type).
fn parse_call(c: &str) -> (String, String, Sent) {
    let mut it = c.splitn(3, ' ');
    let m = it.next().unwrap().to_string();
    let p = it.next().unwrap().to_string();
    let b = match it.next() {
        None => Sent::None,
        Some(f) if f.starts_with('@') => {
            let (ct, rel) = f[1..].split_once(':').expect("@<content type>:<file>");
            Sent::File(ct.into(), rel.into())
        }
        Some(j) => Sent::Json(serde_json::from_str(j).expect("call body is JSON")),
    };
    (m, p, b)
}

/// <HOME> in a call's JSON body is the home copy it is sent to (a folder for the Save folder, say), in every string.
fn at_home(sent: Sent, root: &Path) -> Sent {
    fn walk(v: Value, root: &str) -> Value {
        match v {
            Value::String(s) => Value::String(at_root(&s, "<HOME>", root, false)),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| walk(x, root)).collect()),
            Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, walk(x, root))).collect()),
            x => x,
        }
    }
    match sent {
        Sent::Json(v) => Sent::Json(walk(v, &root.to_string_lossy())),
        other => other,
    }
}

/// "POST!web-search /api/settings ..." sends x-bob-privacy-ok: web-search, as the page does once its privacy card
/// is confirmed.
fn privacy_ok(method: &str) -> (&str, &str) {
    method.split_once('!').unwrap_or((method, ""))
}

fn rust_call(brain: &Brain, method: &str, path: &str, sent: &Sent, root: &Path) -> Option<Reply> {
    let mut call = match sent {
        Sent::None => Call::get(path),
        Sent::Json(v) => {
            let (p, q) = path.split_once('?').unwrap_or((path, ""));
            let mut c = Call::post(p, v.clone());
            c.query = lightsmith_brain::parse_query(q);
            c
        }
        Sent::File(..) => {
            let (ct, b) = sent.bytes(root);
            Call::post_raw(path, &ct, b)
        }
    };
    let (method, privacy) = privacy_ok(method);
    call.method = method.into();
    call.privacy_ok = privacy.into();
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    find(&groups, method, &call.path).map(|r| (r.handle)(brain, &call))
}

/// An answer as the test compares it. JSON: { status, body }, with type and disposition too when they are not plain
/// "application/json" (a download). Anything else (a file, a picture, plain text): { status, type, disposition?, text
/// or latin1 }: the bytes as UTF-8 text, or one character per byte when they aren't UTF-8. In either, the temp root
/// becomes <HOME> and each of the case file's "masks" for this path (regular expressions) becomes <MASKED>, so a
/// download that says when it was made compares on everything else. JSON bodies and text also get the times the call
/// stamped and its new ids masked (`masked_value`), as a write's files do.
fn answer_value(got: Got, root: &Path, path_only: &str, ignore: &Value, masks: &Value, w: Window) -> Value {
    let res: Vec<regex::Regex> = masks.get(path_only).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|m| regex::Regex::new(m).expect("a mask is a regular expression")).collect();
    let mask = |t: &str| res.iter().fold(t.to_string(), |t, re| re.replace_all(&t, "<MASKED>").into_owned());
    let json_type = got.content_type.is_empty() || got.content_type.to_ascii_lowercase().starts_with("application/json");
    let mut o = json!({ "status": got.status });
    if got.content_type != "application/json" && !got.content_type.is_empty() {
        o["type"] = json!(got.content_type);
    }
    if let Some(d) = got.disposition {
        o["disposition"] = json!(mask(&d));
    }
    if json_type {
        let text = String::from_utf8_lossy(&got.bytes).into_owned();
        let v = serde_json::from_str(&text).unwrap_or(Value::String(text));
        o["body"] = masked_value(clean(v, root, path_only, ignore), root, w);
        return o;
    }
    match String::from_utf8(got.bytes) {
        Ok(t) => o["text"] = masked_value(clean(json!(mask(&t)), root, path_only, &Value::Null), root, w),
        Err(e) => o["latin1"] = json!(mask(&e.as_bytes().iter().map(|b| *b as char).collect::<String>())),
    }
    o
}

/// Catalogue entries Bob added after the recorded answers (tests/golden/BOB-COMMIT.txt): left out on both sides, so a
/// recording from a newer Bob compares as well.
const NEWER_THAN_RECORDED: &[&str] = &["qwen4-35b-a3b", "bobert-101bob-iq2-xxs", "bobert-101bob-iq2-m", "bobert-101bob-q3-k-m", "riker-89bob-iq2-xxs", "riker-89bob-iq2-m", "riker-89bob-q3-k-m", "riker-89bob-iq4-xs", "riker-89bob-q4-k-m", "bill-77bob-iq2-m", "bill-77bob-q3-k-m", "bill-77bob-iq4-xs", "bill-77bob-q4-k-m", "wicktrim-4b-heal-wick-2"];

/// Ids of the catalogue entries Lightsmith added itself (`"lightsmith": true`); Bob has never heard of them.
fn lightsmith_model_ids() -> Vec<String> {
    let c: Value = serde_json::from_str(include_str!("../data/catalog.json")).expect("catalog.json is valid");
    c["models"].as_array().into_iter().flatten().filter(|m| m["lightsmith"] == json!(true)).filter_map(|m| m["id"].as_str().map(String::from)).chain(NEWER_THAN_RECORDED.iter().map(|s| s.to_string())).collect()
}

/// Leaves Lightsmith's own catalogue entries out of a Rust answer, wherever a list carries them by id, so the rest is
/// compared with Bob's answer as before.
fn drop_lightsmith_models(v: &mut Value) {
    let ids = lightsmith_model_ids();
    fn walk(v: &mut Value, ids: &[String]) {
        match v {
            Value::Array(a) => {
                // "from": a reader the Lab offers because of a catalogue entry (GET /api/lab/senses).
                a.retain(|x| !["id", "from"].iter().any(|k| x.get(k).and_then(Value::as_str).is_some_and(|id| ids.iter().any(|i| i == id))));
                a.iter_mut().for_each(|x| walk(x, ids));
            }
            Value::Object(o) => o.values_mut().for_each(|x| walk(x, ids)),
            _ => {}
        }
    }
    walk(v, &ids);
}

/// The More tools Lightsmith has on by default (self_help.rs ON_HERE) read as Bob's defaults, in the panel's answer and
/// the settings file it saves. No recorded click switches one on, so on means unset.
fn bob_more_tools(v: &mut Value) {
    const KEYS: [&str; 4] = ["passwords", "spellCheck", "meetingNotes", "pictureText"];
    match v {
        Value::Object(o) => {
            if o.contains_key("defaultsV") {
                for k in KEYS {
                    if let Some(x) = o.get_mut(k).filter(|x| **x == json!(true)) {
                        *x = if k == "pictureText" { Value::Null } else { json!(false) };
                    }
                }
            }
            if KEYS.iter().any(|k| o.get("key") == Some(&json!(k))) && o.contains_key("on") {
                o.insert("on".into(), json!(false));
            }
            o.values_mut().for_each(bob_more_tools);
        }
        Value::Array(a) => a.iter_mut().for_each(bob_more_tools),
        // A saved file, kept as its text: only its moreTools part (hands.limits has a "passwords" of its own).
        Value::String(t) => {
            if let Some(at) = t.find("\"moreTools\": {") {
                let mut tail = t.split_off(at);
                for k in KEYS {
                    tail = tail.replacen(&format!("\"{k}\": true"), &format!("\"{k}\": {}", if k == "pictureText" { "null" } else { "false" }), 1);
                }
                t.push_str(&tail);
            }
        }
        _ => {}
    }
}

/// Lightsmith turns Edit his own messages and Quick brain sees the job on when the settings leave them unset
/// (agent/quick.rs, docs/default-on.md); Bob shipped them off. Where neither the home's config.json nor its saved
/// settings (inn/bob/settings.json) name one, Rust's answer reads as Bob's default here; a value set is compared as it is.
fn bob_defaults(v: &mut Value, root: &Path) {
    let read = |p: PathBuf| -> Value { std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(Value::Null) };
    let (cfg, saved) = (read(root.join("config.json")), read(root.join("home/inn/bob/settings.json")));
    for k in ["editOwn", "quickSeesJob", "guestChat"] {
        if cfg.get(k).is_none() && saved.get(k).is_none() {
            if let Some(x) = v.get_mut("body").and_then(|b| b.get_mut(k)).filter(|x| **x == Value::Bool(true)) {
                *x = Value::Bool(false);
            }
        }
    }
}

fn rust_got(r: Reply) -> Got {
    let content_type = r.content_type().to_string();
    let bytes = r.body_bytes();
    let disposition = r.raw.as_ref().and_then(|x| x.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-disposition")).map(|(_, v)| v.clone()));
    Got { status: r.status, content_type, disposition, bytes }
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
    match v.pointer_mut(parent) {
        Some(Value::Object(o)) => {
            o.remove(last);
        }
        // An entry of Lightsmith's own after Bob's in a list.
        Some(Value::Array(a)) => {
            if let Some(i) = last.parse::<usize>().ok().filter(|i| *i < a.len()) {
                a.remove(i);
            }
        }
        _ => {}
    }
}

/// encodeURIComponent of the temp root, for links such as /api/file?path=... that carry it.
fn encoded(root: &str) -> String {
    root.bytes()
        .map(|c| if c.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") })
        .collect()
}

fn clean(mut v: Value, root: &Path, path_only: &str, ignore: &Value) -> Value {
    scrub(&mut v, &root.to_string_lossy());
    scrub(&mut v, &encoded(&root.to_string_lossy()));
    if let Some(list) = ignore.get(path_only).and_then(Value::as_object) {
        for ptr in list.keys() {
            drop_pointer(&mut v, ptr);
        }
    }
    v
}

/// Bob's answer with Lightsmith's own defaults where the home never set the switch: Learn how-tos is on unless switched
/// off (agent/howtos.rs on), where Bob's is off unless switched on.
fn lightsmith_defaults(cfg_file: &Path, path: &str, want: &mut Value) {
    let cfg: Value = std::fs::read_to_string(cfg_file).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(Value::Null);
    if cfg.get("howtos").is_some() {
        return;
    }
    for (p, ptr) in [("/api/settings", "/body/howtos"), ("/api/howtos", "/body/on"), ("/api/own-kit", "/body/howtosOn")] {
        if path == p {
            if let Some(v) = want.pointer_mut(ptr).filter(|v| **v == Value::Bool(false)) {
                *v = Value::Bool(true);
            }
        }
    }
}

/// Lightsmith's automatic context size fits the computer (place.rs settle_auto), where Bob's is fixed: on the recorded
/// computer, with 20 GB of RAM free, Qwen3.6 35B gets 32K instead of 256K and its smaller build 64K instead of 128K.
fn fitted_sizes(want: &mut Value) {
    for b in want.pointer_mut("/body/brains").and_then(Value::as_array_mut).into_iter().flatten() {
        let (size, was, now) = match b["bobPick"].as_u64() {
            Some(262144) => (32768, "Automatic uses 256K.", "Automatic uses 32K."),
            Some(131072) => (65536, "Automatic uses 128K.", "Automatic uses 64K."),
            _ => continue,
        };
        b["bobPick"] = json!(size);
        if let Some(g) = b["guide"].as_str().map(|g| g.replace(was, now)) {
            b["guide"] = json!(g);
        }
    }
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
    let mut t = if json { mask::json(text, root) } else { mask::text(text, root) };
    let near = |ms: u128| ms + 86_400_000 >= w.0 && ms <= w.1 + 86_400_000;
    static MS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let ms = MS.get_or_init(|| regex::Regex::new(r"\b1[0-9]{12}(\.[0-9]+)?\b").unwrap());
    t = ms.replace_all(&t, |c: &regex::Captures| if c[0].split('.').next().unwrap().parse::<u128>().is_ok_and(near) { "<NOW>".to_string() } else { c[0].to_string() }).into_owned();
    static ISO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // An ISO time, a time as a saved chat writes it ("2026-11-11 09:30", in UTC here), or a logbook line's
    // ("2026-11-11, 09:30").
    let iso = ISO.get_or_init(|| regex::Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})(?:T| |, )(\d{2}):(\d{2})(?::(\d{2})(\.\d+)?Z)?").unwrap());
    t = iso.replace_all(&t, |c: &regex::Captures| {
        let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
        let days = days_from_civil(n(1), n(2), n(3));
        let at = (((days * 24 + n(4)) * 60 + n(5)) * 60 + n(6)) as u128 * 1000;
        if near(at) { "<NOW>".to_string() } else { c[0].to_string() }
    }).into_owned();
    // A file name's time stamp to the second (the Lab's saved results and Compare: "2026-12-03-09-30-15"), then a bare
    // day ("2026-12-03", the foot of a saved Lab result), each read as the start of that second or day.
    static STAMP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // The end is "not another digit" rather than \b, since the foot's day sits right before Markdown's closing "_"
    // (a word character, so \b never matched there and the day was kept as written).
    let stamp = STAMP.get_or_init(|| regex::Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})(?:-(\d{2})-(\d{2})-(\d{2}))?(\d?)").unwrap());
    t = stamp.replace_all(&t, |c: &regex::Captures| {
        if !c[7].is_empty() { return c[0].to_string(); }
        let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
        let days = days_from_civil(n(1), n(2), n(3));
        let at = (((days * 24 + n(4)) * 60 + n(5)) * 60 + n(6)) as u128 * 1000;
        // A bare day is near when the call fell on it (or a day either side).
        if near(at) || (c.get(4).is_none() && near(at + 86_399_999)) { "<NOW>".to_string() } else { c[0].to_string() }
    }).into_owned();
    // A message stamped with a new id (chats.js newMsgId: eight random hex digits), or a new rented brain's id and the
    // slot holding it (rental.js cleanRental's crypto.randomBytes(4)); ids the home came with stay.
    static ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let id = ID.get_or_init(|| regex::Regex::new(r#""(id|current)":(\s*)"([0-9a-f]{8})""#).unwrap());
    t = id.replace_all(&t, |c: &regex::Captures| if known_id(&c[3]) { c[0].to_string() } else { format!(r#""{}":{}"<NEWID>""#, &c[1], &c[2]) }).into_owned();
    // A Guard rails practice lesson's id: "guard-" and the time in base 36 (lab-guard.js guardLesson).
    static GUARD_ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let guard = GUARD_ID.get_or_init(|| regex::Regex::new(r"\bguard-([0-9a-z]{7,9})\b").unwrap());
    t = guard.replace_all(&t, |c: &regex::Captures| if u128::from_str_radix(&c[1], 36).is_ok_and(near) { "guard-<NOW>".to_string() } else { c[0].to_string() }).into_owned();
    // A Settings undo line's new id (eight random letters and digits, then its time).
    static UNDO_ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let undo = UNDO_ID.get_or_init(|| regex::Regex::new(r#""id":(\s*)"([0-9a-z]{8})"(,\s*"at":)"#).unwrap());
    undo.replace_all(&t, |c: &regex::Captures| if known_id(&c[2]) { c[0].to_string() } else { format!(r#""id":{}"<NEWID>"{}"#, &c[1], &c[3]) }).into_owned()
}

/// The next weekday check-in is up to three days away when the test runs on a Friday or a weekend, which is past the
/// day that `masked` allows: such a time is <NOW> too, if it is on a weekday and no more than three days after today.
fn next_weekday(got: &mut Value, w: Window) {
    let Some(next) = got["body"]["next"].as_str() else { return };
    let mut n = next.get(..10).unwrap_or("").split('-').map(|x| x.parse::<i64>().unwrap_or(0));
    let day = days_from_civil(n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0));
    let ahead = day - (w.1 / 86_400_000) as i64;
    // Day 0 was a Thursday, so 0 here is a Sunday and 6 a Saturday.
    if (0..=3).contains(&ahead) && !matches!((day + 4) % 7, 0 | 6) {
        got["body"]["next"] = json!("<NOW>");
    }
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
        // The logbook: only the lines this call added. Node writes lines of its own at start (one-time fixes), which
        // the copy for Rust never gets, so its whole text differs from the first line on. Left out too: Node's
        // "Bob started" line (written as it starts, so it can land in the first call) and its engine's lines ("model":
        // waking a brain after a session change), which Lightsmith's engine writes nowhere before the cut-over.
        if p.ends_with("inn/logbook.md") {
            let was = before.get(p).map(|x| String::from_utf8_lossy(x).into_owned()).unwrap_or_default();
            let now = String::from_utf8_lossy(b).into_owned();
            let line_ok = |l: &&str| l.starts_with("- ") && !l.contains(" | start | ") && !l.contains(" | model | ");
            let added: String = match now.strip_prefix(&was) {
                Some(tail) => tail.lines().filter(line_ok).map(|l| format!("{l}\n")).collect(),
                None => now.lines().filter(line_ok).filter(|l| !was.lines().any(|x| x == *l)).map(|l| format!("{l}\n")).collect(),
            };
            if !added.is_empty() {
                out.insert(dated(p), Value::String(masked(&added, &root_s, w, false)));
            }
            continue;
        }
        out.insert(dated(p), Value::String(masked(&String::from_utf8_lossy(b), &root_s, w, p.ends_with(".json") || p.ends_with(".jsonl"))));
    }
    for p in before.keys() {
        if !skip(p) && !after.contains_key(p) && !p.ends_with("inn/logbook.md") {
            out.insert(dated(p), Value::Null);
        }
    }
    Value::Object(out)
}

/// A file's path with its dates as <DATE>: Bob's trash folder is named by the day (trash/2026-12-03/...), a "before"
/// copy by the minute ("main (before forgetting 2026-12-03-09-30).json"), a saved Lab result by the second, and the
/// logbook's old lines by the day they end, so a recording compares on any later day.
fn dated(p: &str) -> String {
    static DATE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    DATE.get_or_init(|| regex::Regex::new(r"\b\d{4}-\d{2}-\d{2}(-\d{2}-\d{2}(-\d{2})?)?\b").unwrap()).replace_all(p, "<DATE>").into_owned()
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
                            // A weekday check-in's next time is the coming Monday from Friday morning on: up to three days
                            // ahead, past the one day `masked` allows. Only "next" gets the longer reach.
                            Value::String(s) if k == "next" && masked(&s, root, Window(w.0, w.1 + 2 * 86_400_000), false) == "<NOW>" => (k, json!("<NOW>")),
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
    let masks = &cases["masks"];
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
    // LIGHTSMITH_ONLY=home1,home2 runs only those homes (to record or try a few); every home runs without it.
    let only: Vec<String> = std::env::var("LIGHTSMITH_ONLY").map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default();
    for (name, calls) in cases["homes"].as_object().unwrap() {
        if !only.is_empty() && !only.contains(name) {
            continue;
        }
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
                let boxed = box_root(name, &t.0, &data_dir_of(&cfg, &home));
                let (_kid, port) = start_node(app, &cfg, &home, boxed.as_deref());
                let mut m = BTreeMap::new();
                for c in &calls {
                    let (method, path, sent) = parse_call(c);
                    let sent = at_home(sent, &t.0);
                    let write = method != "GET";
                    let before = if write { snapshot(&t.0) } else { BTreeMap::new() };
                    let t0 = now_ms();
                    let got = http(port, &method, &path, &sent, &t.0);
                    let w = Window(t0, now_ms());
                    let path_only = path.split('?').next().unwrap();
                    let mut answer = answer_value(got, &t.0, path_only, ignore, masks, w);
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
        for (k, v) in [("TZ", "UTC"), ("BOB_OLLAMA_URL", "http://127.0.0.1:9"), ("PATH", NO_PATH)] {
            machine.env.insert(k.into(), v.into());
        }
        match box_root(name, &t.0, &home_dir.data_dir) {
            Some(root) => {
                for k in ["BOB_TEST", "BOB_RENT_KEYS"] {
                    machine.env.remove(k);
                }
                machine.env.insert("BOB_KEYS".into(), "store".into());
                for k in ["HOME", "USERPROFILE"] {
                    machine.env.insert(k.into(), root.to_string_lossy().into());
                }
                machine.home_dir = root;
            }
            None => {
                machine.env.insert("BOB_TEST".into(), "1".into());
                machine.env.insert("BOB_RENT_KEYS".into(), "off".into());
            }
        }
        machine.env.insert("CLAUDE_CONFIG_DIR".into(), home.join("claude-config").to_string_lossy().into());
        machine.time_zone = "UTC".into();
        // Node runs with TZ=UTC, so its Date reads UTC as local time.
        machine.local_offset = |_| 0;
        // The temp folder the copies live in, as Node's os.tmpdir() finds it (it inherits this test's environment).
        let tmp = std::env::temp_dir().to_string_lossy().trim_end_matches(['/', '\\']).to_string();
        machine.env.insert(if cfg!(windows) { "TEMP" } else { "TMPDIR" }.into(), tmp);
        let brain = Brain::with_machine(home_dir, machine);
        for c in &calls {
            let (method, path, sent) = parse_call(c);
            let sent = at_home(sent, &t.0);
            let write = method != "GET";
            let before = if write { snapshot(&t.0) } else { BTreeMap::new() };
            let t0 = now_ms();
            let Some(r) = rust_call(&brain, &method, &path, &sent, &t.0) else { continue };
            let w = Window(t0, now_ms());
            let Some(want) = node.get(*c) else {
                failures.push(format!("{name}: {c}: no recorded Node answer (record again)"));
                continue;
            };
            compared += 1;
            let path_only = path.split('?').next().unwrap();
            let mut got = answer_value(rust_got(r), &t.0, path_only, ignore, masks, w);
            drop_lightsmith_models(&mut got);
            if matches!(path_only, "/api/settings" | "/api/harness") {
                bob_defaults(&mut got, &t.0);
            }
            // Incognito chats are on here until switched off, so Bob's "switched off" answer becomes a started chat.
            if path_only == "/api/guest" && want["status"] == 409 {
                if got["status"] != 200 {
                    failures.push(format!("{name}: {c}: an incognito chat should start: {got}"));
                }
                continue;
            }
            if write {
                got["files"] = changes(&before, &snapshot(&t.0), &t.0, w, &cases["ignoreFiles"]);
            }
            if path_only == "/api/more-tools" {
                bob_more_tools(&mut got);
            }
            if path_only == "/api/checkins" {
                next_weekday(&mut got, w);
            }
            // A recorded time that happens to fall within a day of this run (a catalogue's publish day that is
            // today) is masked the same way as Rust's, so the test doesn't fail on that one day.
            let mut want_m: Value = serde_json::from_str(&masked(&serde_json::to_string(want).unwrap_or_default(), "\u{1}no-home\u{1}", w, true)).unwrap_or_else(|_| want.clone());
            drop_lightsmith_models(&mut want_m);
            lightsmith_defaults(&cfg, path_only, &mut want_m);
            if path_only == "/api/brain-ctx" {
                fitted_sizes(&mut want_m);
            }
            // Voice messages in Lightsmith's plain words (voice.rs BOB_WORDS).
            let want_m = lightsmith_brain::voice::reworded_value(&want_m);
            if let Some(d) = first_difference(&want_m, &got, "") {
                failures.push(format!("{name}: {c}: {d}"));
            }
        }
    }
    eprintln!("parity: {compared} answers compared");
    // After the Rust side ran, so the files it found outside Bob's home are known.
    if record && only.is_empty() {
        record_machine(&golden_dir);
    }
    assert!(failures.is_empty(), "Rust differs from Node ({against}):\n  {}", failures.join("\n  "));
}
