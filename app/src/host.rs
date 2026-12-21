// The brain's host: finds a running brain, or starts Bob's brain program (Node, src/server.js through
// light/start-core.mjs) and answers what it asks of its window program on stdin and stdout, the way Bob Light's
// window program did (Bob's app/light/shell). Lines from the brain that start with "\u{1}bob " are ours, one JSON
// object each; everything else is the brain's own log and passes through.
//
// Node: BOB_NODE, else node beside this program, else Bob.exe (or Bob) in Node mode (ELECTRON_RUN_AS_NODE=1, so
// nothing new is installed), else node on the PATH.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// The off switches for usage data, shared with the brain by path (the window does not depend on the brain crate).
#[path = "../../brain/src/no_data_out.rs"]
#[allow(dead_code)]
mod no_data_out;

const TAG: &str = "\u{1}bob ";

/// What the brain asks the window for, handed to the drawing thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The brain told us its port.
    Port(u16),
    /// A question with one or two buttons; answer with the button's index.
    Message { id: Value, kind: String, title: String, text: String, buttons: Vec<String> },
    /// A "please wait" note (moving files), until BusyDone.
    Busy(String),
    BusyDone,
    /// Bring the window to the front.
    Show,
    Quit,
    /// The brain cannot go on; show the text, then close.
    Problem(String),
    /// The brain stopped by itself.
    Stopped,
}

pub struct Host {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    /// bob-core, when the window started it in front of the brain (front_door_on).
    core: Mutex<Option<Child>>,
}

impl Host {
    pub fn attached() -> Arc<Self> { Arc::new(Host { stdin: Mutex::new(None), child: Mutex::new(None), core: Mutex::new(None) }) }

    /// Answers a question the brain asked (by its id).
    pub fn answer(&self, id: &Value, value: Value) { self.send(json!({ "id": id, "value": value })); }

    fn send(&self, v: Value) {
        if let Some(s) = self.stdin.lock().unwrap().as_mut() {
            let _ = writeln!(s, "{}", v);
            let _ = s.flush();
        }
    }

    pub fn owns_brain(&self) -> bool { self.child.lock().unwrap().is_some() }

    /// Stops the brain we started (never one that was already running).
    pub fn stop(&self) {
        if let Some(mut c) = self.core.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        *self.stdin.lock().unwrap() = None; // the starter quits when its stdin ends
        if let Some(mut c) = self.child.lock().unwrap().take() {
            // Up to 10 seconds: the Rust brain stops its engines first (each is given 5 to stop).
            for _ in 0..100 { if matches!(c.try_wait(), Ok(Some(_))) { return; } std::thread::sleep(Duration::from_millis(100)); }
            let _ = c.kill();
        }
    }
}

/// True when something answers on the brain's port.
pub fn brain_up(port: u16) -> bool { TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(400)).is_ok() }

/// Bob's files: BOB_APP_ROOT, else the folder holding src/server.js at or above `exe_dir`: brain/ in the Lightsmith
/// kit, resources/app beside an unpacked Bob, or app/ in a Bob checkout.
pub fn app_root(exe_dir: &Path, env_root: Option<PathBuf>, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    if let Some(r) = env_root { return Some(r); }
    let mut d = Some(exe_dir.to_path_buf());
    while let Some(dir) = d {
        for c in [dir.join("brain"), dir.clone(), dir.join("resources").join("app"), dir.join("app")] {
            if is_file(&c.join("src").join("server.js")) { return Some(c); }
        }
        d = dir.parent().map(|p| p.to_path_buf());
    }
    None
}

/// The program that runs the brain and whether it needs Node mode.
pub fn node_for(exe_dir: &Path, root: &Path, env_node: Option<PathBuf>, windows: bool, is_file: &dyn Fn(&Path) -> bool) -> (PathBuf, bool) {
    if let Some(n) = env_node { return (n, false); }
    let node = if windows { "node.exe" } else { "node" };
    for c in [exe_dir.join("node").join(node), exe_dir.join("node").join("bin").join(node), exe_dir.join(node)] {
        if is_file(&c) { return (c, false); }
    }
    // Bob's own program, beside us or two folders above its files (resources/app -> the install folder).
    let bob = if windows { "Bob.exe" } else { "bob" };
    let mut near = vec![exe_dir.join(bob)];
    if let Some(install) = root.parent().and_then(|p| p.parent()) { near.push(install.join(bob)); }
    for c in near { if is_file(&c) { return (c, true); } }
    (PathBuf::from(node), false)
}

/// The front door (bob-core, with the Rust brain's routes) in front of Node. On by default; LIGHTSMITH_CORE=0 turns
/// it off. Without it the window talks to Node alone, and Node answers nothing for the pages Bob never had.
/// Node then listens on a port of its own (BOB_PORT), bob-core takes Bob's usual port, and the window talks to bob-core.
/// While it is on, phones and other computers with remote access reach Node on that inner port, not the usual one.
pub fn front_door_on(v: Option<&str>) -> bool { v.map(str::trim) != Some("0") }

/// The route groups the Rust brain answers by default: the ones Bob's Node brain has no routes for at all (the Lab's
/// Quality dials and lesson filter, the knowledge library, RunPod serverless), so the pages built on them work and
/// nothing Node answers changes hands. BOB_CORE_RUST, when set, names the groups instead.
/// Phone and other-computer access ("Linked device access") as Bob's brain reads it from config.json: on with a
/// passcode of 6 or more characters. bob-core listens on this computer only, so while it is on the front door stays
/// off and the brain keeps the usual port, or phones would lose their way in.
pub fn phone_access_on(config: Option<&str>) -> bool {
    let Some(v) = config.and_then(|c| serde_json::from_str::<Value>(c.trim_start_matches('\u{feff}')).ok()) else { return false };
    let r = &v["remote"];
    r["enabled"].as_bool() == Some(true) && r["passcode"].as_str().is_some_and(|p| p.chars().count() >= 6)
}

pub const RUST_GROUPS: &str = "knowledge,lab-dials,lab-filter,serverless";

/// What to do with a line from the brain while the front door is on.
#[derive(Debug, PartialEq)]
pub enum Front {
    /// Not ours to change: hand it to `handle`.
    Pass,
    /// The brain names its usual port before it listens: the window waits for bob-core instead.
    Hold,
    /// The brain is listening (on its inner port); start bob-core on this, the usual, port.
    StartCore(u16),
}

pub fn front(m: &Value) -> Front {
    let port = m.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok());
    match (m.get("do").and_then(Value::as_str), port) {
        (Some("starting"), Some(_)) => Front::Hold,
        (Some("ready"), Some(p)) => Front::StartCore(p),
        _ => Front::Pass,
    }
}

/// bob-core's command line: the usual port in front, the brain's own port behind, Bob's home for the Rust routes.
pub fn core_args(public: u16, inner: u16, home: Option<&str>, rust_env: Option<&str>) -> Vec<String> {
    let mut a = vec!["--listen".to_string(), public.to_string(), "--brain".into(), inner.to_string(), "--brain-own-port".into()];
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        a.extend(["--home".into(), h.to_string()]);
        // The groups need the home; without one bob-core runs as a plain front door. BOB_CORE_RUST, if set, reaches
        // bob-core through its environment instead.
        if rust_env.is_none() { a.extend(["--rust".into(), RUST_GROUPS.into()]); }
    }
    a
}

fn free_port() -> Option<u16> { std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok().map(|a| a.port()) }

/// Bob's home as the brain reports it (GET /api/settings, "home"): one plain request, a connect limit only.
fn brain_home(port: u16) -> Option<String> {
    use std::io::Read;
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).ok()?;
    write!(s, "GET /api/settings HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let body = text.split_once("\r\n\r\n")?.1;
    let start = body.find('{')?;
    let v: Value = serde_json::from_str(&body[start..body.rfind('}')? + 1]).ok()?;
    v.get("home").and_then(Value::as_str).map(String::from)
}

/// Starts bob-core on `public` in front of the brain on `inner` and says which port the window should use: `public`
/// once bob-core listens, else `inner` (the brain itself, so the window still works).
fn start_core(host: &Host, exe_dir: &Path, public: u16, inner: u16) -> u16 {
    for _ in 0..600 {
        if brain_up(inner) { break; }
        std::thread::sleep(Duration::from_millis(100));
    }
    let core = exe_dir.join(format!("bob-core{}", std::env::consts::EXE_SUFFIX));
    let home = brain_home(inner);
    let mut cmd = Command::new(&core);
    cmd.args(core_args(public, inner, home.as_deref(), std::env::var("BOB_CORE_RUST").ok().as_deref())).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    no_data_out::apply(&mut cmd);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let Ok(mut child) = cmd.spawn() else {
        eprintln!("Lightsmith: couldn't start {}; using the brain directly on port {inner}", core.display());
        return inner;
    };
    let mut line = String::new();
    let ok = child.stdout.take().map(|o| BufReader::new(o).read_line(&mut line).is_ok() && line.contains("listening")).unwrap_or(false);
    if !ok {
        let _ = child.kill();
        eprintln!("Lightsmith: bob-core didn't start ({}); using the brain directly on port {inner}", line.trim());
        return inner;
    }
    *host.core.lock().unwrap() = Some(child);
    public
}

/// Reads one line from the brain: our message, or None for its own log line.
pub fn parse(line: &str) -> Option<Value> { line.strip_prefix(TAG).and_then(|j| serde_json::from_str(j).ok()) }

/// Turns one message into what the window must do; answers the ones it can answer itself on `host`.
pub fn handle(host: &Host, m: &Value, opener: &dyn Fn(&str, &str)) -> Option<Ask> {
    let s = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let id = m.get("id").cloned().unwrap_or(Value::Null);
    match s("do").as_str() {
        "starting" | "ready" => m.get("port").and_then(|v| v.as_u64()).map(|p| Ask::Port(p as u16)),
        "message" => {
            let buttons: Vec<String> = m.get("buttons").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|b| b.as_str().map(String::from)).collect()).unwrap_or_default();
            let text = if s("detail").is_empty() { s("message") } else { format!("{}\n\n{}", s("message"), s("detail")) };
            Some(Ask::Message { id, kind: s("kind"), title: if s("title").is_empty() { "Lightsmith".into() } else { s("title") }, text, buttons: if buttons.is_empty() { vec!["OK".into()] } else { buttons } })
        }
        "busy" => Some(Ask::Busy(strip_tags(&s("html")))),
        "busy-done" => Some(Ask::BusyDone),
        "show" => Some(Ask::Show),
        "quit" | "restart" => Some(Ask::Quit),
        "problem" => Some(Ask::Problem(s("text"))),
        "open" => { opener("open", &s("path")); None }
        "reveal" => { opener("reveal", &s("path")); None }
        "url" => { opener("url", &s("url")); None }
        "copy" => { opener("copy", &s("text")); None }
        "pick" => {
            let folder = m.get("folder").and_then(|v| v.as_bool()).unwrap_or(false);
            opener(if folder { "pick-folder" } else { "pick-file" }, &json!({ "id": id, "title": s("title"), "filters": m.get("filters").cloned().unwrap_or(json!([])) }).to_string());
            None
        }
        // Launch at start-up and the global ask key come with the installer; until then the brain hears "off".
        "login-get" => { host.answer(&id, json!(false)); None }
        "browser" => { host.answer(&id, json!({ "error": "The browser tool is not available in Lightsmith yet." })); None }
        _ => None,
    }
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c { '<' => inside = true, '>' => { inside = false; out.push(' '); } _ if !inside => out.push(c), _ => {} }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether the window starts Bob's Node brain behind bob-core instead of the Rust brain alone: only while
/// LIGHTSMITH_NODE is exactly "1". Rust alone is the default (Dec 21: Lightsmith runs on the Rust brain only); the Node
/// path leaves with Node itself (docs/handoffs/rust-only.md).
pub fn node_wanted(v: Option<&str>) -> bool { v.map(str::trim) == Some("1") }

/// bob-core's command line when it is the whole brain: it finds the home, asks what it must ask through us, and takes
/// config.json's port (core/src/starter.rs).
pub fn rust_args() -> Vec<String> { vec!["--window".into()] }

/// Starts the brain and forwards what it asks to `tx`: the Rust brain alone (bob-core --window), or Bob's Node brain
/// behind bob-core while LIGHTSMITH_NODE=1. `wake` asks the window to draw.
pub fn start(host: &Arc<Host>, tx: Sender<Ask>, wake: impl Fn() + Clone + Send + 'static, opener: impl Fn(&str, &str) + Send + 'static) -> Result<(), String> {
    if node_wanted(std::env::var("LIGHTSMITH_NODE").ok().as_deref()) {
        return start_node(host, tx, wake, opener);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    let core = exe_dir.join(format!("bob-core{}", std::env::consts::EXE_SUFFIX));
    if !core.is_file() {
        return Err(format!("Lightsmith can't find its brain program ({}). Reinstall Lightsmith.", core.display()));
    }
    let mut cmd = Command::new(&core);
    cmd.args(rust_args()).env("BOB_APP_DIR", &exe_dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    // The brain passes its environment to what it starts (Lamplight, tools, MCP servers), so the switches reach them too.
    no_data_out::apply(&mut cmd);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let mut child = cmd.spawn().map_err(|e| format!("Lightsmith couldn't start its brain program ({}): {}", core.display(), e))?;
    let out = child.stdout.take().ok_or("no output from the brain program")?;
    *host.stdin.lock().unwrap() = child.stdin.take();
    *host.child.lock().unwrap() = Some(child);
    let h = host.clone();
    std::thread::spawn(move || {
        let mut log = std::io::stdout();
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match parse(&line) {
                // "starting" comes before it listens; the window waits for "ready".
                Some(m) if m.get("do").and_then(Value::as_str) == Some("starting") => {}
                Some(m) => { if let Some(a) = handle(&h, &m, &opener) { let _ = tx.send(a); wake(); } }
                None => { let _ = writeln!(log, "{}", line); }
            }
        }
        let _ = tx.send(Ask::Stopped);
        wake();
    });
    Ok(())
}

/// Bob's Node brain (light/start-core.mjs) with bob-core in front, as before Dec 21. Only while LIGHTSMITH_NODE=1.
fn start_node(host: &Arc<Host>, tx: Sender<Ask>, wake: impl Fn() + Clone + Send + 'static, opener: impl Fn(&str, &str) + Send + 'static) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    let is_file = |p: &Path| p.is_file();
    let root = app_root(&exe_dir, std::env::var_os("BOB_APP_ROOT").map(PathBuf::from), &is_file)
        .ok_or("Lightsmith can't find the brain program. Put Lightsmith beside Bob, or set BOB_APP_ROOT.")?;
    let starter = [exe_dir.join("light").join("start-core.mjs"), root.join("light").join("start-core.mjs")].into_iter().find(|f| f.is_file())
        .ok_or("Lightsmith can't find light/start-core.mjs in Bob's files.")?;
    let (node, node_mode) = node_for(&exe_dir, &root, std::env::var_os("BOB_NODE").map(PathBuf::from), cfg!(windows), &is_file);
    let mut cmd = Command::new(&node);
    cmd.arg(starter).current_dir(&root)
        .env("BOB_APP_ROOT", &root).env("BOB_APP_DIR", &exe_dir).env("BOB_LIGHT", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    if node_mode { cmd.env("ELECTRON_RUN_AS_NODE", "1"); }
    // Bob's brain passes its environment to what it starts (npm, MCP servers, coding agents), so the switches reach them too.
    no_data_out::apply(&mut cmd);
    // The front door: the brain gets a port of its own and bob-core takes the usual one (front_door_on).
    let config = std::env::var("BOB_CONFIG").ok().filter(|c| !c.is_empty()).map(PathBuf::from).unwrap_or_else(|| root.join("config.json"));
    let phones = phone_access_on(std::fs::read_to_string(&config).ok().as_deref());
    let door = front_door_on(std::env::var("LIGHTSMITH_CORE").ok().as_deref());
    if door && phones {
        eprintln!("Lightsmith: linked device access is on, so the Rust brain's pages (Quality dials, lesson filter, knowledge library, serverless) are off this run; bob-core would block phones");
    }
    let inner = if door && !phones { free_port() } else { None };
    if let Some(p) = inner { cmd.env("BOB_PORT", p.to_string()); }
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let mut child = cmd.spawn().map_err(|e| format!("Lightsmith couldn't start the brain program ({}): {}", node.display(), e))?;
    let out = child.stdout.take().ok_or("no output from the brain program")?;
    *host.stdin.lock().unwrap() = child.stdin.take();
    *host.child.lock().unwrap() = Some(child);
    let h = host.clone();
    std::thread::spawn(move || {
        let mut log = std::io::stdout();
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match parse(&line) {
                Some(m) => {
                    if let Some(inner) = inner {
                        match front(&m) {
                            Front::Hold => continue,
                            Front::StartCore(public) => {
                                let (h, tx, exe_dir) = (h.clone(), tx.clone(), exe_dir.clone());
                                let wake = wake.clone();
                                std::thread::spawn(move || { let p = start_core(&h, &exe_dir, public, inner); let _ = tx.send(Ask::Port(p)); wake(); });
                                continue;
                            }
                            Front::Pass => {}
                        }
                    }
                    if let Some(a) = handle(&h, &m, &opener) { let _ = tx.send(a); wake(); }
                }
                None => { let _ = writeln!(log, "{}", line); }
            }
        }
        let _ = tx.send(Ask::Stopped);
        wake();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn finds_bobs_files_beside_bob_exe() {
        let kit = ["/k/brain/src/server.js"];
        assert_eq!(app_root(Path::new("/k"), None, &|p: &Path| kit.iter().any(|f| Path::new(f) == p)), Some(PathBuf::from("/k/brain")));
        let files = ["/i/resources/app/src/server.js"];
        let is = |p: &Path| files.iter().any(|f| Path::new(f) == p);
        assert_eq!(app_root(Path::new("/i"), None, &is), Some(PathBuf::from("/i/resources/app")));
        assert_eq!(app_root(Path::new("/elsewhere"), None, &is), None);
        assert_eq!(app_root(Path::new("/x"), Some("/r".into()), &is), Some(PathBuf::from("/r")));
    }

    #[test]
    fn prefers_node_then_bob_in_node_mode() {
        let files = ["/i/Bob.exe"];
        let is = |p: &Path| files.iter().any(|f| Path::new(f) == p);
        assert_eq!(node_for(Path::new("/k"), Path::new("/i/resources/app"), None, true, &is), (PathBuf::from("/i/Bob.exe"), true));
        let files2 = ["/k/node/node.exe", "/i/Bob.exe"];
        let is2 = |p: &Path| files2.iter().any(|f| Path::new(f) == p);
        assert_eq!(node_for(Path::new("/k"), Path::new("/i/resources/app"), None, true, &is2), (PathBuf::from("/k/node/node.exe"), false));
        assert_eq!(node_for(Path::new("/k"), Path::new("/r"), None, false, &|_| false), (PathBuf::from("node"), false));
    }

    #[test]
    fn the_front_door_is_on_unless_turned_off() {
        assert!(front_door_on(None));
        assert!(front_door_on(Some("1")));
        assert!(!front_door_on(Some("0")));
        assert!(!front_door_on(Some(" 0 ")));
    }

    #[test]
    fn phone_access_keeps_the_usual_port() {
        assert!(phone_access_on(Some(r#"{"remote":{"enabled":true,"passcode":"123456"}}"#)));
        assert!(phone_access_on(Some("\u{feff}{\"remote\":{\"enabled\":true,\"passcode\":\"bx1:abcdef\"}}")));
        assert!(!phone_access_on(Some(r#"{"remote":{"enabled":true,"passcode":"123"}}"#)));
        assert!(!phone_access_on(Some(r#"{"remote":{"enabled":false,"passcode":"123456"}}"#)));
        assert!(!phone_access_on(Some("{}")));
        assert!(!phone_access_on(Some("not json")));
        assert!(!phone_access_on(None));
    }

    #[test]
    fn the_rust_brain_answers_only_groups_node_has_no_routes_for() {
        let known = lightsmith_brain::groups();
        for g in RUST_GROUPS.split(',') {
            assert!(known.contains(&g), "{g} is not a route group");
            for r in lightsmith_brain::ROUTES.iter().filter(|r| r.group == g) {
                assert!(r.path.starts_with("/api/"), "{}", r.path);
            }
        }
    }

    #[test]
    fn with_the_front_door_the_window_waits_for_bob_core_on_the_usual_port() {
        // Start order: the brain says its usual port before listening (held), then that it is ready (bob-core starts
        // there, in front of the brain's own port); every other line goes on as before.
        assert_eq!(front(&json!({"do":"starting","port":7777})), Front::Hold);
        assert_eq!(front(&json!({"do":"ready","port":7777})), Front::StartCore(7777));
        assert_eq!(front(&json!({"do":"message","port":7777})), Front::Pass);
        assert_eq!(front(&json!({"do":"ready"})), Front::Pass);
        assert_eq!(core_args(7777, 50123, Some("/h"), None), ["--listen", "7777", "--brain", "50123", "--brain-own-port", "--home", "/h", "--rust", RUST_GROUPS]);
        assert_eq!(core_args(7777, 50123, Some("/h"), Some("all")), ["--listen", "7777", "--brain", "50123", "--brain-own-port", "--home", "/h"]);
        assert_eq!(core_args(7777, 50123, Some(""), None), ["--listen", "7777", "--brain", "50123", "--brain-own-port"]);
    }

    #[test]
    fn the_rust_brain_runs_alone_unless_node_is_asked_for() {
        assert!(!node_wanted(None));
        assert!(!node_wanted(Some("0")));
        assert!(node_wanted(Some(" 1 ")));
        assert_eq!(rust_args(), vec!["--window".to_string()]);
    }

    #[test]
    fn reads_only_tagged_lines() {
        assert_eq!(parse("\u{1}bob {\"do\":\"ready\",\"port\":7777}"), Some(json!({"do":"ready","port":7777})));
        assert_eq!(parse("Bob is listening on 7777"), None);
        assert_eq!(parse("\u{1}bob not json"), None);
    }

    #[test]
    fn turns_messages_into_asks() {
        let host = Host::attached();
        let seen = RefCell::new(vec![]);
        let op = |k: &str, v: &str| seen.borrow_mut().push((k.to_string(), v.to_string()));
        assert_eq!(handle(&host, &json!({"do":"ready","port":7781}), &op), Some(Ask::Port(7781)));
        let m = handle(&host, &json!({"do":"message","id":3,"title":"","message":"Move files?","detail":"It takes a minute.","buttons":["Move","Cancel"]}), &op);
        assert_eq!(m, Some(Ask::Message { id: json!(3), kind: String::new(), title: "Lightsmith".into(), text: "Move files?\n\nIt takes a minute.".into(), buttons: vec!["Move".into(), "Cancel".into()] }));
        assert_eq!(handle(&host, &json!({"do":"busy","html":"<b>Moving</b> files"}), &op), Some(Ask::Busy("Moving files".into())));
        assert_eq!(handle(&host, &json!({"do":"copy","text":"hi"}), &op), None);
        assert_eq!(handle(&host, &json!({"do":"pick","id":5,"folder":true,"title":"Choose"}), &op), None);
        let s = seen.borrow();
        assert_eq!(s[0], ("copy".into(), "hi".into()));
        assert_eq!(s[1].0, "pick-folder");
        assert!(s[1].1.contains("\"id\":5"));
    }
}
