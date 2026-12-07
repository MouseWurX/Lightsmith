//! Callouts read aloud, one at a time, in the voice you set up for Lightsmith (the brain's POST /api/speak, played
//! by the same player Chat uses).
//!
//! Callouts are about now, so the queue is short and sorted by urgency: a line that waited longer than a few seconds
//! is dropped rather than said late, and an urgent one (priority 8 or 9, such as "Missile warning" or "Sink rate")
//! cuts off a less urgent line that is playing.
use super::callouts::Callout;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A line not started within this long is dropped.
pub const STALE: Duration = Duration::from_secs(6);
/// Lines waiting at most; past this the least urgent goes.
pub const QUEUE: usize = 4;
/// Priority from which a line cuts off a less urgent one.
pub const URGENT: u8 = 8;

/// Turns text into sound and plays it. The app's is [`System`]; tests pass a fake.
pub trait Voice: Send + 'static {
    fn wav(&mut self, text: &str) -> Result<Vec<u8>, String>;
    fn play(&mut self, wav: &[u8]) -> Result<(), String>;
    fn stop(&mut self);
    fn playing(&self) -> bool;
}

/// The brain's voice through the computer's speakers.
pub struct System {
    base: String,
    player: lightsmith_page_chat::voice::Player,
}

impl System {
    pub fn new(base: String) -> Self { System { base, player: lightsmith_page_chat::voice::Player::new() } }
}

impl Voice for System {
    fn wav(&mut self, text: &str) -> Result<Vec<u8>, String> {
        // A connect time limit only, never a whole-request one.
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).http_status_as_error(false).build().into();
        let mut r = agent.post(&format!("{}/api/speak", self.base)).header("x-bob", "1").send_json(serde_json::json!({ "text": text }))
            .map_err(|_| "Can't reach Lightsmith's brain to speak. Check that it is running.".to_string())?;
        let ok = r.status().is_success();
        let bytes = r.body_mut().with_config().limit(32 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
        if ok {
            return Ok(bytes);
        }
        let why = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string));
        Err(match why {
            Some(w) => format!("Couldn't speak: {w}"),
            None => "Couldn't speak. Set up a voice in Settings, Voice.".to_string(),
        })
    }
    fn play(&mut self, wav: &[u8]) -> Result<(), String> { self.player.play(wav) }
    fn stop(&mut self) { self.player.stop() }
    fn playing(&self) -> bool { self.player.playing() }
}

/// Speaks callouts on its own thread. Dropping it stops the thread.
pub struct Speaker {
    tx: Option<Sender<Callout>>,
    /// What went wrong last, cleared by the next line that plays.
    pub problem: Arc<Mutex<Option<String>>>,
}

impl Speaker {
    pub fn start(voice: impl Voice, wake: impl Fn() + Send + 'static) -> Speaker {
        let (tx, rx) = channel();
        let problem = Arc::new(Mutex::new(None));
        let p = problem.clone();
        std::thread::spawn(move || work(voice, rx, &p, &wake));
        Speaker { tx: Some(tx), problem }
    }

    pub fn say(&self, c: Callout) {
        if let Some(tx) = &self.tx { let _ = tx.send(c); }
    }

    /// A line to this speaker for another thread. The speaker stops once it and every sender are gone.
    pub fn sender(&self) -> Sender<Callout> { self.tx.clone().expect("set until dropped") }

    pub fn problem(&self) -> Option<String> { self.problem.lock().ok().and_then(|p| p.clone()) }
}

impl Drop for Speaker {
    fn drop(&mut self) { self.tx.take(); }
}

/// The line to say next: most urgent first, then oldest. Drops what went stale and what doesn't fit.
pub fn next(queue: &mut Vec<(Instant, Callout)>, now: Instant) -> Option<Callout> {
    queue.retain(|(at, _)| now.duration_since(*at) < STALE);
    let i = (0..queue.len()).max_by(|&a, &b| queue[a].1.priority.cmp(&queue[b].1.priority).then(b.cmp(&a)))?;
    Some(queue.remove(i).1)
}

fn push(queue: &mut Vec<(Instant, Callout)>, c: Callout) {
    queue.push((Instant::now(), c));
    if queue.len() > QUEUE {
        // The least urgent, newest of those, goes.
        let i = (0..queue.len()).min_by(|&a, &b| queue[a].1.priority.cmp(&queue[b].1.priority).then(b.cmp(&a))).unwrap();
        queue.remove(i);
    }
}

fn work(mut voice: impl Voice, rx: Receiver<Callout>, problem: &Mutex<Option<String>>, wake: &dyn Fn()) {
    let mut queue: Vec<(Instant, Callout)> = Vec::new();
    let mut playing: Option<u8> = None;
    let report = |p: Option<String>| {
        if let Ok(mut g) = problem.lock() {
            if *g != p { *g = p; wake(); }
        }
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(c) => {
                if c.priority >= URGENT && playing.is_some_and(|p| p < c.priority) && voice.playing() {
                    voice.stop();
                }
                push(&mut queue, c);
                while let Ok(c) = rx.try_recv() { push(&mut queue, c); }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => { voice.stop(); return; }
        }
        if voice.playing() {
            continue;
        }
        playing = None;
        let Some(c) = next(&mut queue, Instant::now()) else { continue };
        match voice.wav(&c.text).and_then(|w| voice.play(&w)) {
            Ok(()) => { playing = Some(c.priority); report(None); }
            Err(e) => report(Some(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(text: &str, priority: u8) -> Callout {
        Callout { t: 0, rule: text.to_lowercase(), key: text.to_lowercase(), text: text.into(), priority }
    }

    #[test]
    fn the_most_urgent_fresh_line_goes_first() {
        let now = Instant::now();
        let mut q = vec![(now, c("Gear down", 2)), (now, c("Hull thirty percent", 7)), (now - STALE, c("Old news", 9)), (now, c("Oxygen low", 7))];
        assert_eq!(next(&mut q, now).unwrap().text, "Hull thirty percent", "urgent first, then oldest");
        assert_eq!(next(&mut q, now).unwrap().text, "Oxygen low");
        assert_eq!(next(&mut q, now).unwrap().text, "Gear down");
        assert!(next(&mut q, now).is_none(), "the stale line was dropped, not said late");
    }

    #[test]
    fn a_full_queue_drops_the_least_urgent() {
        let mut q = Vec::new();
        for (t, p) in [("a", 5), ("b", 1), ("c", 5), ("d", 6), ("e", 3)] { push(&mut q, c(t, p)); }
        let left: Vec<_> = q.iter().map(|(_, c)| c.text.as_str()).collect();
        assert_eq!(left, ["a", "c", "d", "e"]);
    }

    #[derive(Clone, Default)]
    struct Fake { said: Arc<Mutex<Vec<String>>>, busy_until: Arc<Mutex<Option<Instant>>>, fail: bool }

    impl Voice for Fake {
        fn wav(&mut self, text: &str) -> Result<Vec<u8>, String> {
            if self.fail { return Err("Couldn't speak: no voice is set up.".into()); }
            Ok(text.as_bytes().to_vec())
        }
        fn play(&mut self, wav: &[u8]) -> Result<(), String> {
            self.said.lock().unwrap().push(String::from_utf8_lossy(wav).into_owned());
            *self.busy_until.lock().unwrap() = Some(Instant::now() + Duration::from_millis(300));
            Ok(())
        }
        fn stop(&mut self) { *self.busy_until.lock().unwrap() = None; }
        fn playing(&self) -> bool { self.busy_until.lock().unwrap().is_some_and(|u| Instant::now() < u) }
    }

    fn wait_for(f: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while !f() { assert!(Instant::now() < until, "timed out"); std::thread::sleep(Duration::from_millis(10)); }
    }

    #[test]
    fn lines_play_one_at_a_time_and_urgent_ones_cut_in() {
        let fake = Fake::default();
        let said = fake.said.clone();
        let s = Speaker::start(fake, || {});
        s.say(c("Gear down", 2));
        wait_for(|| said.lock().unwrap().len() == 1);
        s.say(c("Missile warning", 9));
        wait_for(|| said.lock().unwrap().len() == 2);
        assert_eq!(*said.lock().unwrap(), ["Gear down", "Missile warning"]);
        assert!(s.problem().is_none());
    }

    #[test]
    fn a_voice_that_fails_says_why_on_the_page() {
        let s = Speaker::start(Fake { fail: true, ..Default::default() }, || {});
        s.say(c("Hull thirty percent", 7));
        wait_for(|| s.problem().is_some());
        assert!(s.problem().unwrap().contains("no voice"));
    }
}
