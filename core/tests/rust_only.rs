// bob-core with no Node behind it (--brain none, and --window as Lightsmith's window starts it): the Rust brain
// answers what it has, anything else gets a plain 501 naming the route, and in window mode the home folder is found
// (or asked for) the way Bob's starter found it, over the tagged stdin/stdout lines. Nothing real is touched: a temp
// home and temp folders stand in for the computer's (HOME, USERPROFILE, APPDATA, XDG_*), and ports are free ones on
// 127.0.0.1.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

struct Kid(Child);
impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn get(port: u16, path: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    let code = raw.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (code, raw.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
}

/// bob-core with the computer's folders all inside `root`.
fn core(root: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bob-core"));
    let user = root.join("user");
    std::fs::create_dir_all(&user).unwrap();
    c.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .env_remove("BOB_CORE_RUST")
        .env_remove("BOB_CORE_BRAIN")
        .env_remove("BOB_CORE_LISTEN")
        .env_remove("BOB_CONFIG")
        .env_remove("BOB_AGENT_DIR")
        .env("HOME", &user)
        .env("USERPROFILE", &user)
        .env("APPDATA", root.join("appdata"))
        .env("LOCALAPPDATA", root.join("localappdata"))
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("BOB_APP_DIR", root.join("app"))
        // Never this computer's own key keeper.
        .env("BOB_TEST", "1");
    c
}

/// The tagged lines from the window side, skipping log lines, until `want` (a "do" value) comes.
fn until(out: &mut BufReader<ChildStdout>, want: &str) -> Value {
    loop {
        let mut line = String::new();
        if out.read_line(&mut line).unwrap() == 0 {
            panic!("bob-core ended before saying {want}");
        }
        if let Some(j) = line.trim_end().strip_prefix("\u{1}bob ") {
            let v: Value = serde_json::from_str(j).unwrap();
            if v["do"] == want {
                return v;
            }
        }
    }
}

fn home(root: &Path, port: u16) -> std::path::PathBuf {
    let h = root.join("home");
    std::fs::create_dir_all(h.join("inn/bob")).unwrap();
    std::fs::write(h.join("config.json"), json!({ "port": port, "models": { "bob": "" } }).to_string()).unwrap();
    h
}

#[test]
fn with_no_node_a_missing_route_says_so_by_name() {
    let root = std::env::temp_dir().join(format!("bob-core-rust-only-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let h = home(&root, 0);
    let port = free_port();
    let mut c = core(&root, &["--listen", &port.to_string(), "--brain", "none", "--rust", "all", "--home", &h.to_string_lossy()]);
    c.env("BOB_CONFIG", h.join("config.json"));
    let mut kid = Kid(c.spawn().unwrap());
    let mut line = String::new();
    BufReader::new(kid.0.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    assert!(line.contains("listening") && line.contains("brain none"), "{line}");
    let (code, body) = get(port, "/api/no-such-thing");
    assert_eq!(code, 501, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["error"], "Not in Lightsmith yet: GET /api/no-such-thing");
    let (code, body) = get(port, "/api/home");
    assert_eq!(code, 200, "a Rust route still answers: {body}");
    drop(kid);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_window_mode_finds_the_home_from_home_json_and_says_its_port() {
    let root = std::env::temp_dir().join(format!("bob-core-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let port = free_port();
    let h = home(&root, port);
    std::fs::create_dir_all(root.join("app")).unwrap();
    std::fs::write(root.join("app/home.json"), json!({ "agentDir": h.to_string_lossy() }).to_string()).unwrap();
    let mut kid = Kid(core(&root, &["--window"]).spawn().unwrap());
    let mut out = BufReader::new(kid.0.stdout.take().unwrap());
    assert_eq!(until(&mut out, "starting")["port"], json!(port));
    assert_eq!(until(&mut out, "ready")["port"], json!(port));
    let (code, _) = get(port, "/api/no-such-thing");
    assert_eq!(code, 501);
    // The window goes (its end of stdin closes): bob-core goes too.
    drop(kid.0.stdin.take());
    let mut gone = false;
    for _ in 0..100 {
        if matches!(kid.0.try_wait(), Ok(Some(_))) {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(gone, "bob-core ends with its window");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn on_a_fresh_computer_the_window_is_asked_where_the_home_goes() {
    let root = std::env::temp_dir().join(format!("bob-core-fresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("app")).unwrap();
    let mut kid = Kid(core(&root, &["--window"]).spawn().unwrap());
    let mut out = BufReader::new(kid.0.stdout.take().unwrap());
    let q = until(&mut out, "message");
    assert_eq!(q["message"], "Where should Lightsmith keep your models and settings?");
    let suggested = root.join("user").join("Lightsmith");
    assert_eq!(q["buttons"][0], json!(format!("Use {}", suggested.display())));
    let mut stdin = kid.0.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "id": q["id"], "value": 0 })).unwrap();
    stdin.flush().unwrap();
    // The answer is noted beside the program (a portable copy's folder can be written; on a Mac, in Application
    // Support) and the home gets a config.
    until(&mut out, "starting");
    let file = if cfg!(target_os = "macos") { root.join("user/Library/Application Support/Bob/home.json") } else { root.join("app/home.json") };
    let noted: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(noted["agentDir"], json!(suggested.to_string_lossy()));
    assert!(suggested.join("config.json").is_file());
    drop(stdin);
    drop(kid);
    let _ = std::fs::remove_dir_all(&root);
}
