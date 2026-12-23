// The brain's host: finds a running brain, or starts the brain program (bob-core --window, the Rust brain; no Node)
// and answers what it asks of its window on stdin and stdout, the way Bob Light's window program did (Bob's
// app/light/shell). Lines from the brain that start with "\u{1}bob " are ours, one JSON object each; everything else
// is the brain's own log and passes through.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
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
    /// Close and open again (the Restart button after a freeze, POST /api/watchdog/restart).
    Restart,
    /// The brain cannot go on; show the text, then close.
    Problem(String),
    /// The brain stopped by itself.
    Stopped,
}

pub struct Host {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
}

impl Host {
    pub fn attached() -> Arc<Self> { Arc::new(Host { stdin: Mutex::new(None), child: Mutex::new(None) }) }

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
        *self.stdin.lock().unwrap() = None; // the brain stops when its stdin ends
        if let Some(mut c) = self.child.lock().unwrap().take() {
            // Up to 10 seconds: the Rust brain stops its engines first (each is given 5 to stop).
            for _ in 0..100 { if matches!(c.try_wait(), Ok(Some(_))) { return; } std::thread::sleep(Duration::from_millis(100)); }
            let _ = c.kill();
        }
    }
}

/// True when something answers on the brain's port.
pub fn brain_up(port: u16) -> bool { TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(400)).is_ok() }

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
        "quit" => Some(Ask::Quit),
        "restart" => Some(Ask::Restart),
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

/// bob-core's command line when it is the whole brain: it finds the home, asks what it must ask through us, and takes
/// config.json's port (crates/core/src/starter.rs).
pub fn rust_args() -> Vec<String> { vec!["--window".into()] }

/// Starts the brain (bob-core --window) and forwards what it asks to `tx`. `wake` asks the window to draw.
pub fn start(host: &Arc<Host>, tx: Sender<Ask>, wake: impl Fn() + Send + 'static, opener: impl Fn(&str, &str) + Send + 'static) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_window_starts_the_rust_brain_alone() {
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
