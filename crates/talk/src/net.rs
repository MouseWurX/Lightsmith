// Talking to Bob's brain over his own local API, the same way his page does (public/ask.js, public/app.js):
// POST /api/chat to ask, POST /api/approve to answer a card, POST /api/stop, GET /api/history, and the
// /api/events stream (one "data: {json}" line per event) for his replies as they're written.
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::sync::mpsc::Sender;
use std::time::Duration;

#[derive(Clone)]
pub struct Bob {
    pub base: String,
}

impl Bob {
    pub fn new(port: u16) -> Self { Bob { base: format!("http://127.0.0.1:{}", port) } }

    // A time limit on connecting only, never on the whole request: a slow answer from a healthy brain is not a lost
    // one (a whole-request limit made healthy servers look lost). The event stream has none at all.
    fn agent(connect: Option<Duration>) -> ureq::Agent {
        crate::lock::agent(connect)
    }

    // Every POST carries Bob's own header and JSON, as his page's do (the brain refuses others).
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let mut r = Self::agent(Some(Duration::from_secs(5)))
            .post(&format!("{}{}", self.base, path))
            .header("x-bob", "1")
            .send_json(body)
            .map_err(|_| "Can't reach the brain. Check that it is running.".to_string())?;
        let ok = r.status().is_success();
        let v: Value = r.body_mut().read_json().unwrap_or(Value::Null);
        if ok { Ok(v) } else { Err(v.get("error").and_then(|e| e.as_str()).unwrap_or("Bob said no.").to_string()) }
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        let mut r = Self::agent(Some(Duration::from_secs(5)))
            .get(&format!("{}{}", self.base, path))
            .call()
            .map_err(|_| "Can't reach the brain. Check that it is running.".to_string())?;
        r.body_mut().read_json().map_err(|e| e.to_string())
    }

    // The event stream, read on its own thread. Each event goes to `tx`; `wake` asks the window to draw again.
    // If the brain goes away (a restart), it tries again every 2 s and says so.
    pub fn listen(self, tx: Sender<Value>, wake: impl Fn() + Send + 'static) { self.listen_at("/api/events", tx, wake) }

    // The same stream at another address: quick view's brain cube (off by default) asks for
    // /api/events?cube=1&live=1, which carries every event above plus the brain's shape and the experts he picks.
    pub fn listen_at(self, path: &str, tx: Sender<Value>, wake: impl Fn() + Send + 'static) {
        let path = path.to_string();
        std::thread::spawn(move || loop {
            let (began, mut ended) = (std::time::Instant::now(), false);
            let res = Self::agent(None).get(&format!("{}{}", self.base, path)).call();
            match res {
                Ok(mut r) if r.status().is_success() => {
                    let _ = tx.send(serde_json::json!({ "type": "quick-connected" }));
                    wake();
                    let reader = BufReader::new(r.body_mut().as_reader());
                    for line in reader.lines() {
                        let Ok(line) = line else { break };
                        let Some(data) = line.strip_prefix("data: ") else { continue };
                        if let Ok(v) = serde_json::from_str::<Value>(data) {
                            if v.get("type").and_then(|t| t.as_str()) == Some("beat") { continue; }
                            if tx.send(v).is_err() { return; }
                            wake();
                        }
                    }
                    ended = true;
                }
                _ => {}
            }
            // The brain ends the stream when someone else signs in or the passcode lock closes: ask again at once. Only
            // a brain that then doesn't answer is lost.
            if ended && began.elapsed() > Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if tx.send(serde_json::json!({ "type": "quick-lost" })).is_err() { return; }
            wake();
            std::thread::sleep(Duration::from_secs(2));
        });
    }
}
