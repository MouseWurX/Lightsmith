// Node's reminders reach the window while the Rust agent answers /api/events (group "agent").
//
// Bob's Node brain still runs beside bob-core, and its own timer (brain.js checkReminders) pops due reminders and its
// routines' taps on the shoulder as `reminder` events on Node's /api/events, which the window no longer listens to once
// the Rust agent streams that route. This thread listens to Node's stream and hands each `reminder` event to the Rust
// desk, so the window hears it. The Rust brain's own timer (lightsmith_brain::reminders) shares reminders.json with
// Node under one lock, so a due reminder is popped by one of them, never both.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// The event types handed on from Node's stream.
const HANDED_ON: &[&str] = &["reminder"];

/// One line of Node's stream: the event to hand on, if it is one.
pub fn handed_on(line: &str) -> Option<Value> {
    let data = line.strip_prefix("data:")?.trim();
    let ev: Value = serde_json::from_str(data).ok()?;
    HANDED_ON.contains(&ev.get("type")?.as_str()?).then_some(ev)
}

/// Reads Node's /api/events until it closes, handing each matching event to `give`. Err when Node can't be reached.
fn listen_once(node: SocketAddr, give: &dyn Fn(Value)) -> std::io::Result<()> {
    let mut s = TcpStream::connect_timeout(&node, Duration::from_secs(3))?;
    // HTTP/1.0: Node answers without chunks, one event per "data:" line.
    write!(s, "GET /api/events HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nAccept: text/event-stream\r\n\r\n", node.port())?;
    for line in BufReader::new(s).lines() {
        if let Some(ev) = handed_on(&line?) {
            give(ev);
        }
    }
    Ok(())
}

/// Starts the listener for this brain; it tries again every 5 seconds while Node is away, and ends with the brain.
pub fn start(brain: &lightsmith_brain::Brain, node: SocketAddr) {
    let b = brain.twin();
    let loops = brain.loops.clone();
    brain.loops.spawn("node-reminders", move || loop {
        let _ = listen_once(node, &|ev| b.desk().broadcast(ev));
        if !loops.sleep(Duration::from_secs(5)) {
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_reminders_are_handed_on() {
        assert_eq!(handed_on(r#"data: {"type":"reminder","text":"Stretch","local":"2026-03-16T18:00","quiet":false}"#), Some(json!({ "type": "reminder", "text": "Stretch", "local": "2026-03-16T18:00", "quiet": false })));
        assert_eq!(handed_on(r#"data: {"type":"status","state":"idle"}"#), None);
        assert_eq!(handed_on(": beat"), None);
        assert_eq!(handed_on("data: not json"), None);
    }

    #[test]
    fn a_reminder_on_nodes_stream_is_handed_on() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            // The whole request is read before answering: closing with unread bytes resets the connection.
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            assert_eq!(first, "GET /api/events HTTP/1.0\r\n");
            let mut line = String::new();
            while r.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            write!(c, "HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {{\"type\":\"status\"}}\n\ndata: {{\"type\":\"reminder\",\"text\":\"Tea\"}}\n\n").unwrap();
        });
        let got = std::sync::Mutex::new(Vec::new());
        listen_once(addr, &|ev| got.lock().unwrap().push(ev)).unwrap();
        t.join().unwrap();
        assert_eq!(got.into_inner().unwrap(), vec![json!({ "type": "reminder", "text": "Tea" })]);
    }
}
