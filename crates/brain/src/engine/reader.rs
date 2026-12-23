// The picture text reader (Bob's picture-text.js Reader): a small llama-server on the processor with a model made only
// for reading text in pictures (GLM-OCR or PaddleOCR-VL), started on the first picture and stopped after ten minutes
// unused, or at once when Gaming mode is on. It lives here because only the engine launcher starts Lamplight.
//
// It never takes the chat model's graphics memory: the card is hidden from it and nothing is offloaded. It starts only
// when RAM has room for it. Lightsmith's rule for calls to a model server holds: a connect limit only (Bob gave one
// read 5 minutes in all), Stop ends a read under way, and /health is asked before the reader is called lost.

use crate::outside::{Cut, Fetch, Outside};
use crate::runner::{tail, Kid};
use crate::voice::Cmd;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the reader may take to load before it is given up on.
pub const LOAD_LIMIT: Duration = Duration::from_secs(120);
/// A full page of picture plus a long table back.
pub const CTX: u32 = 16384;
pub const MAX_TOKENS: u32 = 8192;
pub const PAUSED_IN_GAMING: &str = "Reading text in pictures is paused while Gaming mode is on, so the game keeps the processor. Turn Gaming mode off and ask again.";

struct Up {
    kid: Box<dyn Kid>,
    model: String,
    port: String,
    used: Instant,
    gaming: Box<dyn Fn() -> bool + Send>,
}

/// One reader per brain.
#[derive(Default)]
pub struct Reader {
    up: Mutex<Option<Up>>,
    /// The read under way, so closing the app or Gaming mode ends it at once.
    now: Mutex<Option<Arc<Cut>>>,
    /// How long one wait between /health asks lasts while it loads (300 ms).
    pub poll: Option<Duration>,
    /// How long it may load (tests shorten it).
    pub load_limit: Option<Duration>,
}

/// What one read needs.
pub struct Job<'a> {
    pub cmd: Cmd,
    pub model: &'a str,
    pub port: String,
    pub gaming: Box<dyn Fn() -> bool + Send>,
    /// Asked just before a start: why there is no room for it now, if there isn't.
    pub room: &'a dyn Fn() -> Result<(), String>,
}

/// picture-text.js readThreads: half the threads, 2 to 8.
pub fn threads(cpus: usize) -> usize {
    (cpus / 2).clamp(2, 8)
}

/// picture-text.js readArgs.
pub fn args(gguf: &str, mmproj: &str, port: &str, threads: usize) -> Vec<String> {
    let (ctx, t) = (CTX.to_string(), threads.to_string());
    ["-m", gguf, "--mmproj", mmproj, "--no-mmproj-offload", "--host", "127.0.0.1", "--port", port, "-c", &ctx, "-ngl", "0", "-t", &t, "-np", "1"].iter().map(|x| x.to_string()).collect()
}

/// The same on the graphics card, for reading a book's worth of equations (equation_reader_run.rs), which only asks for
/// it when the card is free and has room.
pub fn card_args(gguf: &str, mmproj: &str, port: &str) -> Vec<String> {
    let ctx = CTX.to_string();
    ["-m", gguf, "--mmproj", mmproj, "--host", "127.0.0.1", "--port", port, "-c", &ctx, "-ngl", "99", "-np", "1"].iter().map(|x| x.to_string()).collect()
}

/// picture-text.js readBody: one picture and the words the reader was trained on.
pub fn body(picture: &[u8], mime: &str, prompt: &str) -> Value {
    json!({
        "messages": [{ "role": "user", "content": [
            { "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{}", crate::refs::base64(picture)) } },
            { "type": "text", "text": prompt }
        ] }],
        "temperature": 0, "max_tokens": MAX_TOKENS, "stream": false
    })
}

fn health(fetch: &dyn Fetch, port: &str) -> bool {
    fetch.send_web("GET", &format!("http://127.0.0.1:{port}/health"), &[], &[], &Cut::new()).is_ok_and(|o| (200..300).contains(&o.status))
}

impl Reader {
    pub fn running(&self) -> bool {
        self.up.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// The model that is up, if one is.
    pub fn model(&self) -> Option<String> {
        self.up.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|u| u.model.clone())
    }

    pub fn stop(&self) {
        if let Some(c) = self.now.lock().unwrap_or_else(|e| e.into_inner()).take() {
            c.cut();
        }
        if let Some(mut u) = self.up.lock().unwrap_or_else(|e| e.into_inner()).take() {
            u.kid.stop();
        }
    }

    /// Every half minute: let go after `idle` unused, and at once when Gaming is on. A read under way is left alone.
    pub fn tidy(&self, idle: Duration) -> bool {
        let Ok(mut g) = self.up.try_lock() else { return false };
        let stop = g.as_ref().is_some_and(|u| u.used.elapsed() > idle || (u.gaming)());
        if stop {
            if let Some(mut u) = g.take() {
                u.kid.stop();
            }
        }
        stop
    }

    /// One picture to the reader's words, starting it (or starting it again for another model) first.
    pub fn read(&self, outside: &dyn Outside, fetch: &dyn Fetch, j: Job, sent: &Value, cut: &Arc<Cut>) -> Result<String, String> {
        let mut g = self.up.lock().unwrap_or_else(|e| e.into_inner());
        if (j.gaming)() {
            if let Some(mut u) = g.take() {
                u.kid.stop();
            }
            return Err(PAUSED_IN_GAMING.into());
        }
        *self.now.lock().unwrap_or_else(|e| e.into_inner()) = Some(cut.clone());
        let alive = g.as_mut().is_some_and(|u| u.model == j.model && u.port == j.port && u.kid.ended().is_none());
        if !alive {
            if let Some(mut u) = g.take() {
                u.kid.stop();
            }
            (j.room)()?;
            *g = Some(self.start(outside, fetch, j, cut)?);
        }
        let u = g.as_mut().expect("just started");
        u.used = Instant::now();
        while u.kid.line(Duration::ZERO).is_some() {}
        let url = format!("http://127.0.0.1:{}/v1/chat/completions", u.port);
        let headers = [("content-type".to_string(), "application/json".to_string())];
        let bytes = serde_json::to_vec(sent).unwrap_or_default();
        let ask = || fetch.send_web("POST", &url, &headers, &bytes, cut);
        // A failed connection is only a lost engine once /health says so too; then it is asked once more.
        let opened = match ask() {
            Err(_) if !cut.is_cut() && health(fetch, &u.port) => ask(),
            r => r,
        };
        let stopped = |e: String| if cut.is_cut() { "Stopped.".to_string() } else { e };
        let mut o = opened.map_err(stopped)?;
        let mut text = Vec::new();
        let read = o.body.read_to_end(&mut text);
        u.used = Instant::now();
        let text = String::from_utf8_lossy(&text).into_owned();
        if !(200..300).contains(&o.status) {
            return Err(format!("The picture text reader couldn't read that (it returned {}: {}).", o.status, crate::js::slice(&text, 200)));
        }
        read.map_err(|e| stopped(e.to_string()))?;
        if cut.is_cut() {
            return Err("Stopped.".into());
        }
        let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Ok(crate::js::trim(v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("")).to_string())
    }

    fn start(&self, outside: &dyn Outside, fetch: &dyn Fetch, j: Job, cut: &Arc<Cut>) -> Result<Up, String> {
        let mut kid = outside.keep(&j.cmd.exe, &j.cmd.args, &j.cmd.env).map_err(|e| format!("Couldn't start the picture text reader ({e})."))?;
        let began = Instant::now();
        loop {
            if let Some(code) = kid.ended() {
                let log = tail(&kid.log(), 300);
                kid.stop();
                return Err(format!("The picture text reader stopped while loading (code {}). {log}", code.map_or("null".into(), |c| c.to_string())));
            }
            if health(fetch, &j.port) {
                break;
            }
            if cut.is_cut() || began.elapsed() >= self.load_limit.unwrap_or(LOAD_LIMIT) {
                kid.stop();
                return Err(if cut.is_cut() { "Stopped." } else { "The picture text reader took too long to load." }.into());
            }
            while kid.line(Duration::ZERO).is_some() {}
            std::thread::sleep(self.poll.unwrap_or(Duration::from_millis(300)));
        }
        Ok(Up { kid, model: j.model.to_string(), port: j.port, used: Instant::now(), gaming: j.gaming })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::{Opened, WebReply};
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    /// A made-up llama-server: what it was asked, whether it is up, how often it was started and stopped.
    #[derive(Default)]
    struct Pc {
        up: Arc<AtomicBool>,
        starts: AtomicUsize,
        stops: Arc<AtomicUsize>,
        dies: bool,
        /// The next call finds the connection closed.
        slip: AtomicBool,
        asked: AtomicUsize,
    }
    struct Server(Arc<AtomicBool>, Arc<AtomicUsize>, bool);
    impl Kid for Server {
        fn send(&mut self, _: &str) -> bool {
            true
        }
        fn line(&mut self, _: Duration) -> Option<String> {
            None
        }
        fn ended(&mut self) -> Option<Option<i32>> {
            self.2.then_some(Some(3))
        }
        fn err(&self) -> String {
            String::new()
        }
        fn log(&self) -> String {
            "bad file".into()
        }
        fn pid(&self) -> u32 {
            1
        }
        fn stop(&mut self) {
            self.0.store(false, SeqCst);
            self.1.fetch_add(1, SeqCst);
        }
    }
    impl Outside for Pc {
        fn run(&self, _: &str, _: &[String], _: Duration) -> Option<String> {
            None
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<WebReply, String> {
            Err("fetch failed".into())
        }
        fn keep(&self, _: &str, _: &[String], _: &BTreeMap<String, String>) -> Result<Box<dyn Kid>, String> {
            self.starts.fetch_add(1, SeqCst);
            self.up.store(!self.dies, SeqCst);
            Ok(Box::new(Server(self.up.clone(), self.stops.clone(), self.dies)))
        }
    }
    impl Fetch for Pc {
        fn open(&self, _: &str, _: &str, _: &[(String, String)], _: &Arc<Cut>) -> Result<Opened, String> {
            Err("fetch failed".into())
        }
        fn send_web(&self, _: &str, url: &str, _: &[(String, String)], _: &[u8], _: &Arc<Cut>) -> Result<Opened, String> {
            let read = url.ends_with("/v1/chat/completions");
            if read {
                self.asked.fetch_add(1, SeqCst);
            }
            if !self.up.load(SeqCst) || (read && self.slip.swap(false, SeqCst)) {
                return Err("fetch failed".into());
            }
            Ok(Opened { status: 200, headers: vec![], body: Box::new(&br#"{"choices":[{"message":{"content":" Hello \n"}}]}"#[..]) })
        }
    }

    fn read(r: &Reader, pc: &Pc, model: &str, gaming: bool, room: Result<(), String>) -> Result<String, String> {
        let cmd = Cmd { exe: "llama-server".into(), args: vec![], env: BTreeMap::new(), stdin: String::new() };
        r.read(pc, pc, Job { cmd, model, port: "8095".into(), gaming: Box::new(move || gaming), room: &|| room.clone() }, &json!({}), &Cut::new())
    }

    #[test]
    fn the_reader_starts_once_and_stops_when_unused_or_for_a_game() {
        let (r, pc) = (Reader::default(), Pc::default());
        assert_eq!(read(&r, &pc, "a", false, Err("No room.".into())), Err("No room.".into()));
        assert_eq!(pc.starts.load(SeqCst), 0);
        assert_eq!(read(&r, &pc, "a", false, Ok(())), Ok("Hello".into()));
        // Up already: no memory question, no second start. A dropped connection is asked again while /health answers.
        pc.slip.store(true, SeqCst);
        assert_eq!(read(&r, &pc, "a", false, Err("No room.".into())), Ok("Hello".into()));
        assert_eq!((pc.starts.load(SeqCst), pc.asked.load(SeqCst)), (1, 3));
        assert_eq!(read(&r, &pc, "b", false, Ok(())), Ok("Hello".into()));
        assert_eq!((pc.starts.load(SeqCst), pc.stops.load(SeqCst)), (2, 1));
        assert!(!r.tidy(Duration::from_secs(600)) && r.running());
        std::thread::sleep(Duration::from_millis(5));
        assert!(r.tidy(Duration::ZERO) && !r.running());
        assert_eq!(read(&r, &pc, "a", true, Ok(())), Err(PAUSED_IN_GAMING.into()));
        assert_eq!(pc.starts.load(SeqCst), 2);
    }

    #[test]
    fn a_reader_that_dies_says_why() {
        let (r, pc) = (Reader::default(), Pc { dies: true, ..Default::default() });
        assert_eq!(read(&r, &pc, "a", false, Ok(())), Err("The picture text reader stopped while loading (code 3). bad file".into()));
        assert!(!r.running());
        assert_eq!((threads(4), threads(1), threads(64)), (2, 2, 8));
        assert!(args("m", "p", "1", 2).join(" ").contains("--no-mmproj-offload") && args("m", "p", "1", 2).join(" ").contains("-ngl 0"));
    }
}
