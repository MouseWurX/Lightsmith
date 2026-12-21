// Bob's own ears (hearing.js Ears): a small llama-server on the processor with the brain that hears (Gemma 4 E4B and
// its sound-and-picture reader), started on the first recording and stopped after ten minutes unused, or at once
// when Gaming mode is on. It lives here because only the engine launcher starts Lamplight; what it is started with
// is voice.rs's `ears_cmd` (checked against Node's in tests/voice_args.rs).
//
// The program is started through `Outside::keep` and asked through `Fetch`, so tests pass fakes. Lightsmith's rule
// for calls to a model server holds: a connect limit only, never a whole-request limit (Node gives one hearing 90
// seconds in all), and /health is asked before the ears are called lost.

use crate::outside::{Cut, Fetch, Outside};
use crate::runner::{tail, Kid};
use crate::voice::{self, Cmd};
use serde_json::Value;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the ears may take to load before they are given up on (hearing.js start).
pub const LOAD_LIMIT: Duration = Duration::from_secs(120);

/// The ears while they run.
struct Up {
    kid: Box<dyn Kid>,
    model: String,
    port: String,
    used: Instant,
    /// Whether Gaming mode is on now (read from the settings each time it is asked).
    gaming: Box<dyn Fn() -> bool + Send>,
}

/// One pair of ears per brain (hearing.js earsFor).
#[derive(Default)]
pub struct Ears {
    up: Mutex<Option<Up>>,
    /// How long one wait between /health asks lasts while they load (Node: 300 ms).
    pub poll: Option<Duration>,
}

/// What one hearing needs: the program and its files, the port it listens on, and how long it may load.
pub struct Hearing<'a> {
    /// The program, or None when the brain or its reader isn't here (only ears already up can hear then).
    pub cmd: Option<Cmd>,
    pub model: &'a str,
    pub port: String,
    pub load_limit: Duration,
    pub gaming: Box<dyn Fn() -> bool + Send>,
}

fn health(fetch: &dyn Fetch, port: &str) -> bool {
    let cut = Cut::new();
    fetch.send_web("GET", &format!("http://127.0.0.1:{port}/health"), &[], &[], &cut).is_ok_and(|o| (200..300).contains(&o.status))
}

fn code_words(code: Option<i32>) -> String {
    code.map_or("null".into(), |c| c.to_string())
}

impl Ears {
    pub fn running(&self) -> bool {
        self.up.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// hearing.js stop.
    pub fn stop(&self) {
        if let Some(mut u) = self.up.lock().unwrap_or_else(|e| e.into_inner()).take() {
            u.kid.stop();
        }
    }

    /// Every half minute (hearing.js tick): let go after `idle` unused, and at once when Gaming is on. True when
    /// they were stopped.
    pub fn tidy(&self, idle: Duration) -> bool {
        let mut g = self.up.lock().unwrap_or_else(|e| e.into_inner());
        let stop = g.as_ref().is_some_and(|u| u.used.elapsed() > idle || (u.gaming)());
        if stop {
            if let Some(mut u) = g.take() {
                u.kid.stop();
            }
        }
        stop
    }

    /// hearing.js hear: the ears started (or started again for another brain), then one recording heard. The words
    /// come back as the brain said them; stt.js's clean is the caller's.
    pub fn hear(&self, outside: &dyn Outside, fetch: &dyn Fetch, h: Hearing, wav: &[u8], language: &str, cfg: &Value) -> Result<String, String> {
        let mut g = self.up.lock().unwrap_or_else(|e| e.into_inner());
        if (h.gaming)() {
            if let Some(mut u) = g.take() {
                u.kid.stop();
            }
            return Err(voice::PAUSED_IN_GAMING.into());
        }
        let alive = g.as_mut().is_some_and(|u| u.model == h.model && u.port == h.port && u.kid.ended().is_none());
        if !alive {
            if let Some(mut u) = g.take() {
                u.kid.stop();
            }
            *g = Some(self.start(outside, fetch, h)?);
        }
        let u = g.as_mut().expect("just started");
        u.used = Instant::now();
        while u.kid.line(Duration::ZERO).is_some() {} // what it printed is only kept as a tail
        let body = voice::ears_ask(cfg, wav, language);
        let headers: Vec<(String, String)> = body.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let sent = serde_json::to_vec(body.json.as_ref().unwrap_or(&Value::Null)).unwrap_or_default();
        let ask = || fetch.send_web("POST", &body.url, &headers, &sent, &Cut::new());
        // A failed connection is only a lost engine once /health says so too; then it is asked once more.
        let opened = match ask() {
            Ok(o) => Ok(o),
            Err(e) => {
                if health(fetch, &u.port) {
                    ask()
                } else {
                    Err(e)
                }
            }
        };
        u.used = Instant::now();
        let mut o = opened?;
        let mut text = Vec::new();
        let read = o.body.read_to_end(&mut text);
        u.used = Instant::now();
        let text = String::from_utf8_lossy(&text).into_owned();
        if !(200..300).contains(&o.status) {
            return Err(format!("Couldn't transcribe that (the engine returned {}: {})", o.status, crate::js::slice(&text, 200)));
        }
        read.map_err(|e| e.to_string())?;
        let j: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Ok(match j.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")) {
            None | Some(Value::Null) => String::new(),
            Some(v) => crate::js::string(Some(v)),
        })
    }

    /// hearing.js start: the program started, then /health asked until it answers, it ends, or the load limit passes.
    fn start(&self, outside: &dyn Outside, fetch: &dyn Fetch, h: Hearing) -> Result<Up, String> {
        let Some(cmd) = &h.cmd else { return Err(voice::NO_EARS.into()) };
        let mut kid = outside.keep(&cmd.exe, &cmd.args, &cmd.env).map_err(|e| format!("Couldn't start built-in speech recognition ({e})."))?;
        let began = Instant::now();
        let poll = self.poll.unwrap_or(Duration::from_millis(300));
        loop {
            if let Some(code) = kid.ended() {
                let log = tail(&kid.log(), 2000);
                kid.stop();
                return Err(format!("Built-in speech recognition stopped while loading (code {}). {}", code_words(code), tail(&log, 300)));
            }
            if health(fetch, &h.port) {
                break;
            }
            if began.elapsed() >= h.load_limit {
                kid.stop();
                return Err("Built-in speech recognition took too long to load.".into());
            }
            while kid.line(Duration::ZERO).is_some() {}
            std::thread::sleep(poll);
        }
        Ok(Up { kid, model: h.model.to_string(), port: h.port, used: Instant::now(), gaming: h.gaming })
    }
}
