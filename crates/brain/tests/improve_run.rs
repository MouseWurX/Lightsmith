//! The self-improvement run against a made-up llama-server that answers right only when the guide says "step by step".
use lightsmith_brain::improve_run::{doors, Run};
use lightsmith_brain::{improve, Home};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Server {
    /// Chat requests answered, and the slots they asked for.
    chats: AtomicUsize,
    slots: Mutex<Vec<u64>>,
    rewrites: Mutex<Vec<String>>,
    /// Hangs up on every chat, as an engine that died does.
    dead: AtomicBool,
}

fn serve(s: Arc<Server>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let s = s.clone();
            std::thread::spawn(move || {
                let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
                let (head, at) = loop {
                    let n = c.read(&mut buf).unwrap_or(0);
                    if n == 0 { return; }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") { break (String::from_utf8_lossy(&raw[..i]).to_string(), i + 4); }
                };
                let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                while raw.len() < at + len {
                    let n = c.read(&mut buf).unwrap_or(0);
                    if n == 0 { return; }
                    raw.extend_from_slice(&buf[..n]);
                }
                if head.starts_with("GET /health") {
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}");
                    return;
                }
                if s.dead.load(Ordering::SeqCst) { return; }
                let v: Value = serde_json::from_slice(&raw[at..at + len]).unwrap_or(Value::Null);
                let text = v["messages"].to_string();
                s.chats.fetch_add(1, Ordering::SeqCst);
                s.slots.lock().unwrap().push(v["id_slot"].as_u64().unwrap_or(99));
                let answer = if text.contains("You are improving a short guide") {
                    s.rewrites.lock().unwrap().push(text);
                    "- Work through every problem step by step before you answer, then check the result against what was asked."
                } else if text.contains("Work through every problem step by step") { "Answer: 4" } else { "Answer: 5" };
                let ev = |d: Value| format!("data: {d}\n\n");
                let body = ev(json!({ "choices": [{ "delta": { "content": answer }, "finish_reason": null }] })) + &ev(json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "timings": { "predicted_n": 7 } })) + "data: [DONE]\n\n";
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}");
            });
        }
    });
    url
}

#[test]
fn a_run_finds_a_better_skill_once_carries_on_where_it_stopped_and_shows_no_hidden_question() {
    let d = std::env::temp_dir().join(format!("ls-improve-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("improve/tests")).unwrap();
    let home = Home { config_file: d.join("config.json"), agent_dir: d.clone(), inn_dir: d.join("inn"), data_dir: d.join("inn/bob") };
    let q = |set: &str, n: usize| (0..n).map(|i| json!({ "id": format!("{set}{i}"), "skill": "chat", "date": "2026-12-26", "question": format!("{set} number {i}: what is 2+2? End with a line: Answer: <number>"), "check": { "kind": "number", "answer": 4 } }).to_string() + "\n").collect::<String>();
    std::fs::write(d.join("improve/tests/practice.jsonl"), q("open", 6)).unwrap();
    std::fs::write(d.join("improve/tests/hidden.jsonl"), q("secret", 6)).unwrap();
    std::fs::write(d.join("improve/tests/rules.json"), r#"{"practice":{"min_net":3,"max_p":0.05},"hidden":{"min_net":3,"max_p":0.05},"max_slower":1.2,"hidden_uses":3}"#).unwrap();
    let cfg = json!({ "models": { "bob": "qwen3.6:27b" } });
    let server = Arc::new(Server::default());
    let url = serve(server.clone());
    let go = || Run::new(&home, cfg.clone(), improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384, "one build".into()).go();

    // An engine that died is no wrong answer: the run fails and nothing is kept.
    server.dead.store(true, Ordering::SeqCst);
    assert!(go().is_err());
    server.dead.store(false, Ordering::SeqCst);
    go().unwrap();
    let record = improve::read(&home, "record.json");
    let p = &record["proposals"][0];
    assert!(p["skill"] == "chat" && p["text"].as_str().unwrap().contains("step by step") && p["hidden"]["better"] == 6 && p["practice"]["tokensAfter"] == 42, "{record:#}");
    assert_eq!(record["check"]["result"]["of"], 6);
    // Off, on, new over 6 practice questions; on and new over 6 hidden ones; one rewrite.
    assert_eq!(server.chats.load(Ordering::SeqCst), 18 + 12 + 1);
    let mut slots = server.slots.lock().unwrap().clone();
    slots.sort();
    slots.dedup();
    assert_eq!(slots, [0, 1, 2], "several at once, each in its own slot");
    assert!(server.rewrites.lock().unwrap().iter().all(|t| t.contains("open number") && !t.contains("secret number")));
    let work: String = std::fs::read_dir(d.join("improve/work")).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    assert!(work.contains("open0") && !work.contains("secret"));
    assert!(!d.join("skills").exists(), "nothing went live");

    // The next run has nothing to do again.
    go().unwrap();
    assert_eq!(server.chats.load(Ordering::SeqCst), 31);

    // A run stopped half way: the answers that are there are not asked again, and neither is the rewrite.
    let _ = std::fs::remove_file(d.join("improve/record.json"));
    for e in std::fs::read_dir(d.join("improve/work")).unwrap().flatten() {
        let t = std::fs::read_to_string(e.path()).unwrap();
        std::fs::write(e.path(), &t[..t.len() - 5]).unwrap(); // the last line cut short
    }
    go().unwrap();
    assert_eq!(server.chats.load(Ordering::SeqCst), 31 + 3 + 1, "the three cut answers and the rewrite, whose record was gone");
    let _ = std::fs::remove_dir_all(&d);
}
