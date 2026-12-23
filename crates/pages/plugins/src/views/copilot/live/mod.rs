//! Reading the running game: find its telemetry server in Game.log, read the stream, and keep at it across game
//! restarts. Read-only: this never asks the game to do anything (the stream's action calls are not used).
//!
//! Star Citizen's local telemetry is documented by Cloud Imperium since game 5.0 (Star Citizen SDK) but its schema
//! can change with any patch; everything here survives a missing server, a changed schema (unknown fields are skipped)
//! and a damaged message. Each connection sends the telemetry passphrase: the one pasted into TACCO, else the one in
//! the user.cfg beside the Game.log the address came from.
pub mod client;
pub mod decode;
pub mod action;
pub mod discover;
pub mod gamelog;
pub mod pb;

use super::callouts::Callouts;
use super::feed::{self, Telemetry};
use super::Msg;
use decode::Names;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// Where to find the game.
#[derive(Clone, Debug)]
pub enum Source {
    /// The game's install folder (holding LIVE, PTU, ...): the address is read from the newest Game.log.
    Game(PathBuf),
    /// A known address, for tests.
    Address(String),
}

/// What the page shows about the connection.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// No server to connect to yet, and why.
    Waiting(String),
    Connecting(String),
    Connected(String),
    /// Connected before, lost now, and why; a retry follows.
    Lost(String),
}

/// How often the page hears about readings at most (the game sends about 20 a second); callouts go at once.
const UPDATE_EVERY: Duration = Duration::from_millis(100);
/// How often a recording takes a frame at most.
const RECORD_EVERY: Duration = Duration::from_millis(200);
/// How often Game.log is checked for new lines.
const LOG_EVERY: Duration = Duration::from_millis(500);
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// Waits `d`, or less if told to stop. Returns false when stopping.
fn rest(d: Duration, stop: &AtomicBool) -> bool {
    let until = Instant::now() + d;
    while Instant::now() < until {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !stop.load(Ordering::Relaxed)
}

pub struct Run<'a> {
    pub source: Source,
    /// The passphrase pasted into TACCO, which wins over the one in user.cfg.
    pub passphrase: Option<String>,
    pub names: Names,
    /// Where to write this session's recording, if recording is on.
    pub record_to: Option<PathBuf>,
    pub speak: &'a AtomicBool,
    /// Where callouts go to be spoken, if anywhere.
    pub voice: Option<Sender<super::callouts::Callout>>,
    /// The ship's speed now, for setting the speed limiter (None when not seated in a ship).
    pub speed: Option<std::sync::Arc<std::sync::Mutex<Option<f64>>>>,
    /// The second-screen dashboard's board, kept up to date here so it moves while TACCO's page isn't drawn.
    pub board: Option<std::sync::Arc<super::dash::Board>>,
    pub stop: &'a AtomicBool,
    pub tx: &'a Sender<Msg>,
    pub wake: &'a dyn Fn(),
}

/// Reads the game until stopped. Returns false if the page went away.
pub fn run(r: Run<'_>, mut engine: Callouts) -> bool {
    let start = Instant::now();
    let mut retry = FIRST_RETRY;
    let mut recorder = Recorder::new(r.record_to.clone());
    let link = |l: Link| {
        if let Some(b) = &r.board {
            let (st, text) = match &l {
                Link::Waiting(w) => ("warn", w.clone()),
                Link::Connecting(_) => ("busy", "Connecting to the game".to_string()),
                Link::Connected(_) => ("ok", "Reading the game".to_string()),
                Link::Lost(w) => ("bad", w.clone()),
            };
            b.link(st, &text);
        }
        let ok = r.tx.send(Msg::Live(l)).is_ok();
        (r.wake)();
        ok
    };
    loop {
        if r.stop.load(Ordering::Relaxed) {
            break;
        }
        let (addr, log) = match &r.source {
            Source::Address(a) => (a.clone(), None),
            Source::Game(dir) => match discover::find(dir) {
                Ok((a, log)) => (a, Some(log)),
                Err(why) => {
                    if !link(Link::Waiting(why)) || !rest(Duration::from_secs(5), r.stop) { break; }
                    continue;
                }
            },
        };
        if !link(Link::Connecting(addr.clone())) { return false; }
        let pass = r.passphrase.clone().filter(|p| !p.trim().is_empty())
            .or_else(|| log.as_deref().and_then(super::user_cfg::passphrase_beside));
        let gone = std::cell::Cell::new(false);
        let mut last_update = Instant::now() - UPDATE_EVERY;
        let mut said = Vec::new();
        let mut bad = 0usize;
        // Comms range (and armistice, for games before 5.0) come from Game.log, read alongside the stream.
        let mut tail = log.map(gamelog::Tail::open);
        let mut last_poll = Instant::now();
        let res = client::stream(&addr, pass.as_deref(), r.stop, &mut || { if !link(Link::Connected(addr.clone())) { gone.set(true); } }, &mut |m| {
            let Ok(mut state) = decode::frame(m, &r.names) else {
                bad += 1;
                return true;
            };
            if let Some(tail) = &mut tail {
                if last_poll.elapsed() >= LOG_EVERY {
                    last_poll = Instant::now();
                    tail.poll();
                }
                state.armistice = state.armistice.or(tail.zones.armistice);
                state.comms = tail.zones.comms;
            }
            let t = start.elapsed().as_millis() as u64;
            if let Some(sp) = &r.speed {
                if let Ok(mut v) = sp.lock() { *v = state.ship.as_ref().and(state.speed); }
            }
            let now = engine.step(t, &state, r.speak.load(Ordering::Relaxed));
            if let Some(v) = &r.voice { for c in &now { let _ = v.send(c.clone()); } }
            if let Some(b) = &r.board { b.update(t, &state, &now); }
            said.extend(now);
            recorder.take(t, &state);
            if !said.is_empty() || last_update.elapsed() >= UPDATE_EVERY {
                last_update = Instant::now();
                let quiet = engine.quiet(t);
                if r.tx.send(Msg::Update { t, state: Box::new(state), said: std::mem::take(&mut said), quiet }).is_err() {
                    gone.set(true);
                    return false;
                }
                (r.wake)();
            }
            !gone.get()
        });
        if gone.get() { return false; }
        let why = match res {
            Ok(client::End::Stopped) => break,
            Ok(client::End::Closed) => "The game closed the telemetry stream.".to_string(),
            Err(e) => {
                let mut e = e;
                if let Some(c) = e.get_mut(0..1) { c.make_ascii_uppercase(); }
                format!("{e}.")
            }
        };
        let why = if bad > 0 { format!("{why} {bad} damaged messages were skipped.") } else { why };
        if !link(Link::Lost(why)) || !rest(retry, r.stop) { break; }
        retry = (retry * 2).min(LAST_RETRY);
    }
    if let Some(p) = recorder.finish() {
        let _ = r.tx.send(Msg::Recorded(p));
    }
    let ok = r.tx.send(Msg::Done { stopped: true }).is_ok();
    (r.wake)();
    ok
}

/// Writes the session as JSON lines that Replay reads back: a line when the readings change, at most 5 a second.
struct Recorder {
    path: Option<PathBuf>,
    file: Option<std::io::BufWriter<std::fs::File>>,
    last: Option<(Instant, Telemetry)>,
    failed: bool,
}

impl Recorder {
    fn new(path: Option<PathBuf>) -> Self { Recorder { path, file: None, last: None, failed: false } }

    fn take(&mut self, t: u64, s: &Telemetry) {
        let Some(path) = &self.path else { return };
        if self.failed { return; }
        if let Some((at, last)) = &self.last {
            if last == s || at.elapsed() < RECORD_EVERY { return; }
        }
        if self.file.is_none() {
            let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::File::create(path));
            match made {
                Ok(f) => self.file = Some(std::io::BufWriter::new(f)),
                Err(_) => { self.failed = true; return; }
            }
        }
        if let Some(f) = &mut self.file {
            if writeln!(f, "{}", feed::to_line(t, s)).is_err() { self.failed = true; }
        }
        self.last = Some((Instant::now(), s.clone()));
    }

    /// The recording's path, if anything was written.
    fn finish(mut self) -> Option<PathBuf> {
        let mut f = self.file.take()?;
        f.flush().ok()?;
        self.path.take()
    }
}

/// A new recording's name in `dir`: session-001.jsonl, session-002.jsonl, ... after the highest one there.
pub fn next_recording(dir: &Path) -> PathBuf {
    let n = recordings(dir).iter().filter_map(|p| number(p)).max().unwrap_or(0);
    dir.join(format!("session-{:03}.jsonl", n + 1))
}

fn number(p: &Path) -> Option<u32> {
    p.file_name()?.to_str()?.strip_prefix("session-")?.strip_suffix(".jsonl")?.parse().ok()
}

/// Recordings in `dir`, highest number first.
pub fn recordings(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| number(p).is_some()).collect()).unwrap_or_default();
    v.sort_by_key(|p| std::cmp::Reverse(number(p)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::copilot::callouts::{self, Settings};
    use std::sync::mpsc::channel;

    #[test]
    fn a_live_session_reaches_the_callouts_and_is_recorded() {
        let frames = vec![
            decode::tests::seated(1.0, 1.0, false),
            decode::tests::seated(0.4, 1.0, false),
            vec![0xff], // damaged: skipped, not fatal
            decode::tests::seated(0.4, 0.0, false),
        ];
        let (addr, game) = client::tests::fake_game(frames, "0");
        let dir = std::env::temp_dir().join(format!("tacco-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rec = next_recording(&dir);
        let (rules, _, _) = callouts::load(&serde_json::Value::Null);
        let (tx, rx) = channel();
        let (speak, stop) = (AtomicBool::new(true), AtomicBool::new(false));
        let stopper = std::thread::scope(|s| {
            let h = s.spawn(|| run(Run { source: Source::Address(addr), passphrase: None, names: decode::tests::names(), record_to: Some(rec.clone()), speak: &speak, voice: None, speed: None, board: None, stop: &stop, tx: &tx, wake: &|| {} },
                Callouts::new(rules, Settings { quiet_ms: 0, dedup_ms: 5_000 })));
            // The fake game closes after its frames; stop once it has been lost.
            let mut said = Vec::new();
            let mut links = Vec::new();
            let mut recorded = None;
            loop {
                match rx.recv_timeout(Duration::from_secs(10)).expect("the live reader keeps talking") {
                    Msg::Live(l) => {
                        if matches!(l, Link::Lost(_)) { stop.store(true, Ordering::Relaxed); }
                        links.push(l);
                    }
                    Msg::Update { said: s, .. } => said.extend(s.into_iter().map(|c| c.text)),
                    Msg::Recorded(p) => recorded = Some(p),
                    Msg::Done { stopped } => { assert!(stopped); break; }
                    other => panic!("{other:?}"),
                }
            }
            assert!(h.join().unwrap());
            (said, links, recorded)
        });
        let (said, links, recorded) = stopper;
        assert!(matches!(links[0], Link::Connecting(_)) && matches!(links[1], Link::Connected(_)), "{links:?}");
        assert!(matches!(&links[2], Link::Lost(w) if w.contains("closed") && w.contains("1 damaged")), "{links:?}");
        assert!(said.iter().any(|s| s == "Hull forty percent"), "{said:?}");
        assert!(said.iter().any(|s| s == "Shields down"), "{said:?}");
        game.join().unwrap();
        let recorded = recorded.expect("a recording was written");
        assert_eq!(recorded, rec);
        let replay = feed::Replay::parse(&std::fs::read_to_string(&recorded).unwrap());
        assert!(replay.errors.is_empty() && !replay.is_empty(), "{:?}", replay.errors);
        assert_eq!(next_recording(&dir).file_name().unwrap(), "session-002.jsonl");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recordings_are_numbered_and_listed_newest_first() {
        let dir = std::env::temp_dir().join(format!("tacco-recs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(next_recording(&dir), dir.join("session-001.jsonl"));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["session-002.jsonl", "session-010.jsonl", "notes.txt", "session-x.jsonl"] { std::fs::write(dir.join(n), "").unwrap(); }
        assert_eq!(recordings(&dir), vec![dir.join("session-010.jsonl"), dir.join("session-002.jsonl")]);
        assert_eq!(next_recording(&dir), dir.join("session-011.jsonl"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
