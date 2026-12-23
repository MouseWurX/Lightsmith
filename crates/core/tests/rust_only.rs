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
        // No key keeper of the real computer (its Keychain, Secret Service) is asked for anything.
        .env("BOB_TEST", "1")
        .env("BOB_APP_DIR", root.join("app"));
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
    let file = if cfg!(target_os = "macos") { root.join("user/Library/Application Support/Lightsmith/home.json") } else { root.join("app/home.json") };
    let noted: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(noted["agentDir"], json!(suggested.to_string_lossy()));
    assert!(suggested.join("config.json").is_file());
    drop(stdin);
    drop(kid);
    let _ = std::fs::remove_dir_all(&root);
}

/// One request with the window's headers and cookie: (status, body, the bob_lock cookie it set).
fn ask(port: u16, method: &str, path: &str, body: Option<Value>, cookie: &str) -> (u16, Value, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let b = body.map(|b| b.to_string()).unwrap_or_default();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-bob: 1\r\nContent-Type: application/json\r\nCookie: bob_lock={cookie}\r\nContent-Length: {}\r\n\r\n{b}", b.len()).unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    let code = raw.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or_default();
    let set = head.lines().find_map(|l| l.to_ascii_lowercase().starts_with("set-cookie: bob_lock=").then(|| l["set-cookie: bob_lock=".len()..].split(';').next().unwrap_or("").to_string())).unwrap_or_default();
    (code, serde_json::from_str(body).unwrap_or(Value::Null), set)
}

/// The passcode lock, two people and a waiting restore, through the real door with no Node behind it.
#[test]
fn the_lock_and_the_people_stand_in_front_of_every_route() {
    let root = std::env::temp_dir().join(format!("bob-core-people-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let h = home(&root, 0);
    // No key keeper is asked in tests, so no box: the spare key's half is kept plain here.
    std::fs::write(h.join("config.json"), json!({ "port": 0, "models": { "bob": "" }, "lockSecrets": false }).to_string()).unwrap();
    let inn = h.join("inn");
    std::fs::create_dir_all(inn.join("bob/sessions")).unwrap();
    std::fs::write(inn.join("bob/sessions/main.json"), json!([{ "role": "user", "content": "the owner's own words" }]).to_string()).unwrap();
    // A restore that waits goes in before anything is read.
    let waiting = inn.join("restore-waiting");
    std::fs::create_dir_all(waiting.join("inn/bob")).unwrap();
    std::fs::write(waiting.join("inn/bob/settings.json"), json!({ "profilesOn": true }).to_string()).unwrap();
    std::fs::write(waiting.join("plan.json"), json!({ "from": "x.zip", "parts": ["settings"], "files": 1 }).to_string()).unwrap();
    let port = free_port();
    let mut c = core(&root, &["--listen", &port.to_string(), "--brain", "none", "--rust", "all", "--home", &h.to_string_lossy()]);
    c.env("BOB_CONFIG", h.join("config.json"));
    let mut kid = Kid(c.spawn().unwrap());
    let mut line = String::new();
    BufReader::new(kid.0.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    let post = |path: &str, body: Value, cookie: &str| ask(port, "POST", path, Some(body), cookie);
    let get = |path: &str, cookie: &str| ask(port, "GET", path, None, cookie);

    let (_, v, _) = get("/api/everyday/profiles", "");
    assert!(!waiting.exists());
    assert_eq!(v["on"], true, "the restored settings are in use: {v}");
    let (code, v, _) = post("/api/everyday/profiles", json!({ "add": "Sam", "passcode": "open-sesame" }), "");
    assert_eq!(code, 200, "{v}");
    let sam = v["list"][0]["id"].as_str().unwrap().to_string();
    let (code, v, owner) = post("/api/lock", json!({ "enabled": true, "newPasscode": "owner-code-1" }), "");
    assert_eq!((code, owner.is_empty()), (200, false), "turning it on lets this window stay in: {v}");

    // No cookie: nothing but the way in.
    for path in ["/api/chats", "/api/settings", "/api/history", "/api/events", "/api/core/config", "/api/no-such-thing"] {
        let (code, v, _) = get(path, "");
        assert_eq!((code, v["locked"].as_bool()), (401, Some(true)), "{path}: {v}");
    }
    assert_eq!(get("/api/core/health", "").0, 200);
    assert_eq!(get("/api/lock/state", "").1["people"][0]["name"], "Sam");
    assert_eq!(get("/api/chats", &owner).0, 200);
    let (code, v, none) = post("/unlock", json!({ "who": "main", "code": "not it" }), "");
    assert_eq!((code, none.as_str()), (401, ""), "{v}");

    // "Forgot it?" answers behind the lock, and only that: what it may offer, and no way in without one.
    let (code, v, _) = get("/unlock/forgot", "");
    assert_eq!((code, v["spare"].as_bool(), v["email"].as_bool(), v["minLength"].as_u64()), (200, Some(false), Some(false), Some(4)), "{v}");
    for (step, body) in [("spare-ask", json!({})), ("spare-new", json!({ "next": "new-code", "again": "new-code" })), ("send-code", json!({ "via": "email" })), ("code", json!({ "code": "12345678", "next": "new-code", "again": "new-code" }))] {
        let (code, v, set) = post(&format!("/unlock/{step}"), body, "");
        assert_eq!((code, set.as_str()), (400, ""), "{step}: {v}");
    }
    assert_eq!(get("/api/lock/reset", "").0, 401);
    assert_eq!(get("/api/spares", &owner).0, 200);
    let (code, v, _) = post("/api/lock/reset", json!({ "offer": true }), &owner);
    assert!(code == 200 && v["offerUntil"].as_f64().unwrap() > 0.0, "{v}");
    assert_eq!(post("/api/lock/spare/pickup", json!({ "name": "x" }), &owner).0, 403, "only another device picks it up");

    // The owner's events stream ends when Sam signs in, and the owner's cookie is no good any more.
    let mut events = TcpStream::connect(("127.0.0.1", port)).unwrap();
    events.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(events, "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: bob_lock={owner}\r\n\r\n").unwrap();
    let mut first = [0u8; 12];
    events.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"HTTP/1.1 200");
    let (code, v, cookie) = post("/unlock", json!({ "who": sam, "code": "open-sesame" }), "");
    assert_eq!(code, 200, "{v}");
    let mut rest = Vec::new();
    // Chunked, on a connection that stays open: the stream has ended when its last chunk comes.
    let mut buf = [0u8; 4096];
    while !rest.ends_with(b"0\r\n\r\n") {
        let n = events.read(&mut buf).expect("the stream ends");
        if n == 0 {
            break;
        }
        rest.extend_from_slice(&buf[..n]);
    }
    assert_eq!(get("/api/chats", &owner).0, 401);
    let (code, v, _) = get("/api/history", &cookie);
    assert_eq!(code, 200);
    assert!(!v.to_string().contains("the owner's own words"), "{v}");
    let (code, v, _) = post("/api/backup/now", json!({}), &cookie);
    assert!(code == 200 && v["error"].as_str().unwrap_or("").starts_with("Only the owner"), "{v}");

    // Back to the owner is through the lock.
    assert_eq!(post("/api/users/switch", json!({ "who": "main" }), &cookie).1["lock"], true);
    assert_eq!(get("/api/history", &cookie).0, 401);
    let (code, _, cookie) = post("/unlock", json!({ "who": "main", "code": "owner-code-1" }), "");
    assert_eq!(code, 200);
    assert!(get("/api/history", &cookie).1.to_string().contains("the owner's own words"));

    // The same gates as every other write: no x-bob header, no unlock.
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "POST /unlock HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    assert!(raw.starts_with("HTTP/1.1 403"), "{raw}");
    drop(kid);
    let _ = std::fs::remove_dir_all(&root);
}
