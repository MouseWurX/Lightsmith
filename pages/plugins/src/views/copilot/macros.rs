//! Keypresses for the game: macros you write, wiggle, auto-run and the speed limiter, all on one thread ("the
//! hands") so two of them never fight over a key.
//!
//! A macro is one line, "phrase: steps", with steps separated by commas:
//! `open up: press f, wait 300, hold w 2000, press mouse wheel up`. Steps are `press KEY` (a short tap), `hold KEY MS`,
//! `down KEY`, `up KEY` and `wait MS`. Saying the phrase runs it.
//!
//! - Wiggle taps strafe left then right about once a minute, so the game doesn't log you out while you are away.
//! - Auto-walk holds forward; auto-run holds forward and sprint. Pressing back yourself stops it.
//! - The speed limiter is set with its own keys (the mouse wheel unless you bound others), one notch at a time,
//!   watching the ship's speed until it is where you asked.
//!
//! - Target cycling presses the game's cycle key (hostiles, then friendlies) and reads the screen after each press
//!   until the name you said shows up as the target (see `target.rs` and `screen.rs`).
//!
//! Every key we hold is let go when a job ends, is stopped, or the page goes away.
use super::keys::{self, Input, Key};
use super::screen::{self, Screen};
use super::target::{self, Kind};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One step of a macro.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Down, a short hold, up.
    Press(Key),
    Hold(Key, u64),
    Down(Key),
    Up(Key),
    Wait(u64),
}

/// A macro: the words that run it and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Macro {
    pub phrase: String,
    pub steps: Vec<Step>,
}

/// How long a tap holds a key: long enough for a game reading input once a frame at 20 frames a second.
pub const TAP_MS: u64 = 60;
/// The longest wait or hold in a macro.
pub const MAX_MS: u64 = 60_000;
/// Steps in one macro at most.
pub const MAX_STEPS: usize = 64;

/// Reads macros, one per line. Blank lines and lines starting with "#" are skipped; a line that doesn't make sense is
/// named in the second list and skipped.
pub fn parse_macros(text: &str) -> (Vec<Macro>, Vec<String>) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match parse_macro(line) {
            Ok(m) => out.push(m),
            Err(e) => errors.push(format!("line {}: {e}", i + 1)),
        }
    }
    (out, errors)
}

fn parse_macro(line: &str) -> Result<Macro, String> {
    let (phrase, steps) = line.split_once(':').ok_or("write it as \"phrase: steps\"")?;
    let phrase = super::command::normalize(phrase);
    if phrase.is_empty() {
        return Err("the phrase is empty".into());
    }
    let steps = steps.split(',').map(str::trim).filter(|s| !s.is_empty()).map(parse_step).collect::<Result<Vec<_>, _>>()?;
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(format!("a macro needs 1 to {MAX_STEPS} steps"));
    }
    Ok(Macro { phrase, steps })
}

fn ms(s: &str) -> Result<u64, String> {
    let n: u64 = s.trim().trim_end_matches("ms").trim().parse().map_err(|_| format!("\"{s}\" isn't a number of milliseconds"))?;
    if n > MAX_MS { return Err(format!("{n} ms is longer than a minute")); }
    Ok(n)
}

fn key(s: &str) -> Result<Key, String> { keys::parse(s).ok_or(format!("\"{}\" isn't a key name this knows", s.trim())) }

fn parse_step(s: &str) -> Result<Step, String> {
    let lower = s.to_ascii_lowercase();
    let (verb, rest) = lower.split_once(char::is_whitespace).unwrap_or((&lower, ""));
    let rest = rest.trim();
    match verb {
        "press" | "tap" => Ok(Step::Press(key(rest)?)),
        "down" => Ok(Step::Down(key(rest)?)),
        "up" => Ok(Step::Up(key(rest)?)),
        "wait" => Ok(Step::Wait(ms(rest)?)),
        "hold" => {
            let (k, t) = rest.rsplit_once(char::is_whitespace).ok_or("write \"hold KEY MS\"")?;
            Ok(Step::Hold(key(k)?, ms(t)?))
        }
        _ => Err(format!("\"{s}\" isn't a step (press, hold, down, up or wait)")),
    }
}

/// The keys the hands use for the game's own controls. Defaults are the game's default binds.
#[derive(Clone, Debug, PartialEq)]
pub struct Binds {
    pub forward: Key,
    pub back: Key,
    pub left: Key,
    pub right: Key,
    pub sprint: Key,
    pub limiter_up: Key,
    pub limiter_down: Key,
    pub cycle_hostile: Key,
    pub cycle_friendly: Key,
    pub cycle_attacker: Key,
}

impl Default for Binds {
    fn default() -> Self {
        let k = |n| keys::parse(n).expect("default bind");
        Binds { forward: k("w"), back: k("s"), left: k("a"), right: k("d"), sprint: k("lshift"), limiter_up: k("mwheel_up"), limiter_down: k("mwheel_down"), cycle_hostile: k("5"), cycle_friendly: k("6"), cycle_attacker: k("4") }
    }
}

/// What the hands are asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Run(Vec<Step>),
    Wiggle(bool),
    /// Hold forward (Some(false)), forward and sprint (Some(true)), or let go (None).
    AutoRun(Option<bool>),
    /// Set the speed limiter so the ship flies at this many meters per second.
    Speed(f64),
    /// Set the speed limiter to this share of its range, 0 to 1.
    Limiter(f64),
    Binds(Binds),
    /// Cycle targets until this name is the target, and say its distance.
    Target(String),
    /// Press a cycle key once.
    NextTarget(Kind),
    /// Stop whatever is running and let go of every key.
    Stop,
}

/// Time for the game to draw the new target after a cycle press (unproven in our lab, as we have yet to test).
pub const SETTLE_MS: u64 = 250;

/// What the hands say back, to be spoken and shown.
pub type Say = Box<dyn Fn(&str) + Send>;

/// Settings for the speed limiter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limiter {
    /// Notches of the limiter from its lowest to its highest setting (unproven in our lab, as we have yet to test).
    pub notches: u32,
    /// Time between notches while watching the speed.
    pub step_ms: u64,
    /// Give up when the speed hasn't moved toward the target for this long.
    pub patience_ms: u64,
}

impl Default for Limiter {
    fn default() -> Self { Limiter { notches: 20, step_ms: 300, patience_ms: 4_000 } }
}

/// The hands' thread. Dropping it stops the thread, which lets go of every key.
pub struct Hands {
    tx: Option<Sender<Job>>,
    pub state: Arc<Mutex<HandsState>>,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HandsState {
    pub wiggle: bool,
    /// None, or Some(sprint).
    pub auto_run: Option<bool>,
    pub busy: Option<String>,
    pub problem: Option<String>,
}

impl Hands {
    /// `speed` reads the ship's speed now (meters per second), None when not in a ship.
    pub fn start(input: impl Input, speed: impl Fn() -> Option<f64> + Send + 'static, say: Say, wake: impl Fn() + Send + 'static, limiter: Limiter) -> Hands {
        Hands::start_with(input, screen::System::default(), speed, say, wake, limiter)
    }

    /// As [`Hands::start`], reading the screen through `screen` (tests pass a fake).
    pub fn start_with(input: impl Input, screen: impl Screen, speed: impl Fn() -> Option<f64> + Send + 'static, say: Say, wake: impl Fn() + Send + 'static, limiter: Limiter) -> Hands {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(HandsState::default()));
        let st = state.clone();
        std::thread::spawn(move || {
            let mut w = Worker { input, screen: Box::new(screen), rx, binds: Binds::default(), held: Vec::new(), state: st, say, wake: Box::new(wake), speed: Box::new(speed), limiter, wiggle_next: None, running: None, stop: false };
            w.run();
        });
        Hands { tx: Some(tx), state }
    }

    pub fn send(&self, j: Job) {
        if let Some(tx) = &self.tx { let _ = tx.send(j); }
    }

    pub fn sender(&self) -> Sender<Job> { self.tx.clone().expect("set until dropped") }

    pub fn state(&self) -> HandsState { self.state.lock().map(|s| s.clone()).unwrap_or_default() }
}

impl Drop for Hands {
    fn drop(&mut self) {
        self.send(Job::Stop);
        self.tx.take();
    }
}

/// How often wiggle moves, plus up to a quarter of this at random so it isn't a fixed beat.
pub const WIGGLE_EVERY: Duration = Duration::from_secs(50);

struct Worker<I: Input> {
    input: I,
    screen: Box<dyn Screen>,
    rx: Receiver<Job>,
    binds: Binds,
    /// Keys we are holding now.
    held: Vec<Key>,
    state: Arc<Mutex<HandsState>>,
    say: Say,
    wake: Box<dyn Fn() + Send>,
    speed: Box<dyn Fn() -> Option<f64> + Send>,
    limiter: Limiter,
    wiggle_next: Option<Instant>,
    /// Auto-run: Some(sprint) while holding.
    running: Option<bool>,
    /// Set by a Stop that arrives while a job runs.
    stop: bool,
}

impl<I: Input> Worker<I> {
    fn run(&mut self) {
        loop {
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(j) => self.job(j),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.tick();
        }
        self.let_go();
    }

    fn update(&self, f: impl FnOnce(&mut HandsState)) {
        if let Ok(mut s) = self.state.lock() { f(&mut s); }
        (self.wake)();
    }

    fn problem(&self, e: String) { self.update(|s| s.problem = Some(e)); }

    fn down(&mut self, k: Key) -> bool {
        match self.input.down(k) {
            Ok(()) => { if !self.held.contains(&k) { self.held.push(k); } true }
            Err(e) => { self.problem(e); false }
        }
    }

    fn up(&mut self, k: Key) {
        self.held.retain(|h| *h != k);
        if let Err(e) = self.input.up(k) { self.problem(e); }
    }

    fn let_go(&mut self) {
        for k in std::mem::take(&mut self.held) { let _ = self.input.up(k); }
    }

    /// Waits up to `ms`, taking in jobs that arrive; false if told to stop.
    fn wait(&mut self, ms: u64) -> bool {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            match self.rx.recv_timeout((until - Instant::now()).min(Duration::from_millis(20))) {
                Ok(Job::Stop) => { self.stop = true; return false; }
                Ok(j) => self.job(j),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => { self.stop = true; return false; }
            }
            if self.stop { return false; }
        }
        true
    }

    fn tap(&mut self, k: Key) -> bool {
        if !self.down(k) { return false; }
        let ok = self.wait(TAP_MS);
        self.up(k);
        ok
    }

    fn job(&mut self, j: Job) {
        match j {
            Job::Stop => {
                self.stop = true;
                self.set_run(None);
                self.let_go();
                self.wiggle_next = None;
                self.update(|s| { s.wiggle = false; s.busy = None; });
            }
            Job::Binds(b) => self.binds = b,
            Job::Wiggle(on) => {
                self.wiggle_next = on.then(Instant::now);
                self.update(|s| s.wiggle = on);
            }
            Job::AutoRun(r) => self.set_run(r),
            Job::Run(steps) => self.busy("Running a macro", |w| w.steps(&steps)),
            Job::Speed(v) => self.busy("Setting speed", |w| w.speed_to(v)),
            Job::Limiter(f) => self.busy("Setting the speed limiter", |w| w.limiter_to(f)),
            Job::Target(name) => self.busy("Cycling targets", |w| w.target(&name)),
            Job::NextTarget(kind) => {
                let k = self.cycle_key(kind);
                self.tap(k);
            }
        }
    }

    fn busy(&mut self, what: &str, f: impl FnOnce(&mut Self)) {
        self.stop = false;
        let what = what.to_string();
        self.update(|s| { s.busy = Some(what); s.problem = None; });
        f(self);
        self.stop = false;
        self.update(|s| s.busy = None);
    }

    fn steps(&mut self, steps: &[Step]) {
        for s in steps {
            let ok = match *s {
                Step::Press(k) => self.tap(k),
                Step::Hold(k, ms) => { let ok = self.down(k) && self.wait(ms); self.up(k); ok }
                Step::Down(k) => self.down(k),
                Step::Up(k) => { self.up(k); true }
                Step::Wait(ms) => self.wait(ms),
            };
            if !ok { break; }
        }
        // A macro never leaves a key held unless auto-run holds it.
        let keep: Vec<Key> = self.run_keys();
        for k in self.held.clone() { if !keep.contains(&k) { self.up(k); } }
    }

    fn run_keys(&self) -> Vec<Key> {
        match self.running {
            Some(true) => vec![self.binds.forward, self.binds.sprint],
            Some(false) => vec![self.binds.forward],
            None => vec![],
        }
    }

    fn set_run(&mut self, r: Option<bool>) {
        for k in self.run_keys() { self.up(k); }
        self.running = r;
        for k in self.run_keys() {
            if !self.down(k) { self.running = None; break; }
        }
        let now = self.running;
        self.update(|s| s.auto_run = now);
    }

    fn tick(&mut self) {
        // You pressing back takes the controls again.
        if self.running.is_some() && self.input.held(self.binds.back) {
            self.set_run(None);
            (self.say)("Auto-run off");
        }
        if let Some(at) = self.wiggle_next {
            if Instant::now() >= at {
                let (l, r) = (self.binds.left, self.binds.right);
                let _ = self.tap(l) && self.wait(120) && self.tap(r);
                let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
                let jitter = Duration::from_millis(u64::from(nanos) % (WIGGLE_EVERY.as_millis() as u64 / 4));
                if self.wiggle_next.is_some() { self.wiggle_next = Some(Instant::now() + WIGGLE_EVERY + jitter); }
            }
        }
    }

    fn speed_to(&mut self, target: f64) {
        let Some(start) = (self.speed)() else {
            (self.say)("Get in a ship's seat first");
            return;
        };
        let near = |v: f64| (v - target).abs() <= (target * 0.03).max(3.0);
        if near(start) {
            (self.say)("Holding speed");
            return;
        }
        let up = start < target;
        (self.say)(if up { "Increasing velocity" } else { "Decreasing velocity" });
        let notch = if up { self.binds.limiter_up } else { self.binds.limiter_down };
        let (mut best, mut since) = ((start - target).abs(), Instant::now());
        let started = Instant::now();
        loop {
            if !self.tap(notch) || !self.wait(self.limiter.step_ms) { return; }
            let Some(v) = (self.speed)() else { return };
            if near(v) || (up && v >= target) || (!up && v <= target) { break; }
            let gap = (v - target).abs();
            if gap < best - 1.0 { best = gap; since = Instant::now(); }
            if since.elapsed() >= Duration::from_millis(self.limiter.patience_ms) || started.elapsed() >= Duration::from_secs(20) {
                (self.say)("Speed isn't changing. Keep the throttle forward and try again");
                return;
            }
        }
        (self.say)(&format!("Speed {}", super::speak::int(target.round() as i64)));
    }

    fn cycle_key(&self, kind: Kind) -> Key {
        match kind { Kind::Hostile => self.binds.cycle_hostile, Kind::Friendly => self.binds.cycle_friendly, Kind::Attacker => self.binds.cycle_attacker }
    }

    fn target(&mut self, name: &str) {
        let mut before = match self.screen.read() {
            Ok(l) => l,
            Err(e) => { (self.say)(&e); return; }
        };
        for kind in [Kind::Hostile, Kind::Friendly] {
            let key = self.cycle_key(kind);
            for _ in 0..target::MAX_PRESSES {
                if !self.tap(key) || !self.wait(SETTLE_MS) { return; }
                let after = match self.screen.read() {
                    Ok(l) => l,
                    Err(e) => { (self.say)(&e); return; }
                };
                if let Some(hit) = target::find(name, &before, &after).cloned() {
                    let mut d = target::distance_near(&hit, &after);
                    if d.is_none() {
                        let (x, y, w, h) = target::around(&hit);
                        if let Ok(close) = self.screen.read_closer(x, y, w, h) { d = target::distance_near(&hit, &close); }
                    }
                    let range = d.map(target::say_distance).unwrap_or_else(|| "range unknown".into());
                    (self.say)(&format!("Target {name}, {range}"));
                    return;
                }
                before = after;
            }
        }
        (self.say)(&format!("No {name} on the scope"));
    }

    fn limiter_to(&mut self, share: f64) {
        let n = self.limiter.notches.max(1);
        let (down, up) = (self.binds.limiter_down, self.binds.limiter_up);
        // All the way down, then up to the share: the game doesn't report where the limiter is.
        for _ in 0..n + 2 {
            if !self.tap(down) || !self.wait(30) { return; }
        }
        let steps = (share.clamp(0.0, 1.0) * f64::from(n)).round() as u32;
        for _ in 0..steps {
            if !self.tap(up) || !self.wait(30) { return; }
        }
        (self.say)(&format!("Limiter {} percent", super::speak::int((share * 100.0).round() as i64)));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Records presses; `back` held is scripted.
    #[derive(Clone, Default)]
    pub struct Fake { pub log: Arc<Mutex<Vec<String>>>, pub back: Arc<Mutex<bool>> }

    impl Input for Fake {
        fn down(&mut self, k: Key) -> Result<(), String> { self.log.lock().unwrap().push(format!("down {k:?}")); Ok(()) }
        fn up(&mut self, k: Key) -> Result<(), String> { self.log.lock().unwrap().push(format!("up {k:?}")); Ok(()) }
        fn held(&self, k: Key) -> bool { k == Binds::default().back && *self.back.lock().unwrap() }
    }

    fn wait_for(f: impl Fn() -> bool) {
        wait_within(Duration::from_secs(10), f)
    }

    fn wait_within(limit: Duration, f: impl Fn() -> bool) {
        let until = Instant::now() + limit;
        while !f() { assert!(Instant::now() < until, "timed out"); std::thread::sleep(Duration::from_millis(10)); }
    }

    #[test]
    fn macros_read_from_lines() {
        let (m, e) = parse_macros("# mine\nOpen up: press f, wait 300, hold w 2000, press mouse wheel up\n\nbad line\nx: jump w\n");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].phrase, "open up");
        assert_eq!(m[0].steps, vec![Step::Press(keys::parse("f").unwrap()), Step::Wait(300), Step::Hold(keys::parse("w").unwrap(), 2000), Step::Press(Key::Wheel(true))]);
        assert_eq!(e.len(), 2, "{e:?}");
        assert!(e[0].starts_with("line 4") && e[1].contains("isn't a step"), "{e:?}");
        assert!(parse_macros("x: wait 999999").1[0].contains("longer than a minute"));
    }

    fn hands(fake: &Fake, speed: Arc<Mutex<Option<f64>>>, said: Arc<Mutex<Vec<String>>>) -> Hands {
        let s = said.clone();
        Hands::start(fake.clone(), move || *speed.lock().unwrap(), Box::new(move |t| s.lock().unwrap().push(t.to_string())), || {}, Limiter { notches: 4, step_ms: 20, patience_ms: 300 })
    }

    #[test]
    fn a_macro_presses_in_order_and_lets_go() {
        let fake = Fake::default();
        let h = hands(&fake, Arc::new(Mutex::new(None)), Arc::default());
        let f = keys::parse("f").unwrap();
        h.send(Job::Run(vec![Step::Press(f), Step::Down(Key::Mouse(1))]));
        wait_for(|| fake.log.lock().unwrap().len() >= 4);
        assert_eq!(*fake.log.lock().unwrap(), [format!("down {f:?}"), format!("up {f:?}"), "down Mouse(1)".into(), "up Mouse(1)".into()], "nothing is left held");
    }

    #[test]
    fn auto_run_holds_until_you_press_back_and_stop_lets_go() {
        let fake = Fake::default();
        let said = Arc::new(Mutex::new(Vec::new()));
        let h = hands(&fake, Arc::new(Mutex::new(None)), said.clone());
        let b = Binds::default();
        h.send(Job::AutoRun(Some(true)));
        wait_for(|| h.state().auto_run == Some(true));
        assert_eq!(*fake.log.lock().unwrap(), [format!("down {:?}", b.forward), format!("down {:?}", b.sprint)]);
        *fake.back.lock().unwrap() = true;
        wait_for(|| h.state().auto_run.is_none());
        assert!(said.lock().unwrap().contains(&"Auto-run off".to_string()));
        let log = fake.log.lock().unwrap().clone();
        assert!(log.contains(&format!("up {:?}", b.forward)) && log.contains(&format!("up {:?}", b.sprint)), "{log:?}");
        *fake.back.lock().unwrap() = false;
        h.send(Job::AutoRun(Some(false)));
        wait_for(|| h.state().auto_run == Some(false));
        drop(h);
        wait_for(|| fake.log.lock().unwrap().last() == Some(&format!("up {:?}", b.forward)));
    }

    #[test]
    fn wiggle_taps_left_then_right_and_stops() {
        let fake = Fake::default();
        let h = hands(&fake, Arc::new(Mutex::new(None)), Arc::default());
        let b = Binds::default();
        h.send(Job::Wiggle(true));
        wait_for(|| fake.log.lock().unwrap().len() >= 4);
        assert_eq!(fake.log.lock().unwrap()[..4], [format!("down {:?}", b.left), format!("up {:?}", b.left), format!("down {:?}", b.right), format!("up {:?}", b.right)]);
        h.send(Job::Wiggle(false));
        wait_for(|| !h.state().wiggle);
    }

    #[test]
    fn set_speed_turns_the_limiter_until_the_ship_gets_there() {
        let fake = Fake::default();
        let speed = Arc::new(Mutex::new(Some(100.0)));
        let said = Arc::new(Mutex::new(Vec::new()));
        // A pretend ship: each notch up adds 10 m/s.
        let (log, sp) = (fake.log.clone(), speed.clone());
        std::thread::spawn(move || for _ in 0..1000 {
            std::thread::sleep(Duration::from_millis(5));
            let n = log.lock().unwrap().iter().filter(|e| e.as_str() == "down Wheel(true)").count();
            *sp.lock().unwrap() = Some(100.0 + 10.0 * n as f64);
        });
        let h = hands(&fake, speed.clone(), said.clone());
        h.send(Job::Speed(150.0));
        wait_for(|| said.lock().unwrap().len() >= 2);
        assert_eq!(*said.lock().unwrap(), ["Increasing velocity", "Speed one hundred fifty"]);
    }

    #[test]
    fn set_speed_gives_up_when_nothing_changes() {
        let fake = Fake::default();
        let said = Arc::new(Mutex::new(Vec::new()));
        let h = hands(&fake, Arc::new(Mutex::new(Some(200.0))), said.clone());
        h.send(Job::Speed(100.0));
        wait_for(|| said.lock().unwrap().len() >= 2);
        assert_eq!(said.lock().unwrap()[0], "Decreasing velocity");
        assert!(said.lock().unwrap()[1].contains("isn't changing"));
    }

    #[test]
    fn limiter_quarter_goes_to_the_bottom_then_a_quarter_up() {
        let fake = Fake::default();
        let said = Arc::new(Mutex::new(Vec::new()));
        let h = hands(&fake, Arc::new(Mutex::new(None)), said.clone());
        h.send(Job::Limiter(0.25));
        wait_for(|| !said.lock().unwrap().is_empty());
        let log = fake.log.lock().unwrap().clone();
        assert_eq!(log.iter().filter(|e| e.as_str() == "down Wheel(false)").count(), 6, "4 notches and 2 more to be sure");
        assert_eq!(log.iter().filter(|e| e.as_str() == "down Wheel(true)").count(), 1);
        assert_eq!(said.lock().unwrap()[0], "Limiter twenty five percent");
    }

    /// A pretend HUD: the target box shows the ship for the number of cycle presses so far.
    struct FakeScreen { log: Arc<Mutex<Vec<String>>>, ships: Vec<(&'static str, Kind)> }

    impl Screen for FakeScreen {
        fn read(&mut self) -> Result<Vec<screen::Line>, String> {
            let b = Binds::default();
            let log = self.log.lock().unwrap();
            let count = |k: Key| log.iter().filter(|e| **e == format!("down {k:?}")).count();
            let (h, f) = (count(b.cycle_hostile), count(b.cycle_friendly));
            let mut lines = vec![screen::Line { text: "Drake Cutlass Black".into(), x: 900.0, y: 400.0, w: 140.0, h: 14.0 }];
            let shown = if f > 0 { self.ships.iter().filter(|s| s.1 == Kind::Friendly).nth(f - 1) } else if h > 0 { self.ships.iter().filter(|s| s.1 == Kind::Hostile).nth(h - 1) } else { None };
            if let Some((name, _)) = shown {
                lines.push(screen::Line { text: name.to_string(), x: 1700.0, y: 1480.0, w: 140.0, h: 14.0 });
            }
            Ok(lines)
        }
        fn read_closer(&mut self, _x: f32, _y: f32, _w: f32, _h: f32) -> Result<Vec<screen::Line>, String> {
            Ok(vec![screen::Line { text: "(0.14KM)".into(), x: 1710.0, y: 1500.0, w: 60.0, h: 10.0 }])
        }
    }

    #[test]
    fn target_cycles_hostiles_then_friendlies_until_the_name_shows() {
        let fake = Fake::default();
        let said = Arc::new(Mutex::new(Vec::new()));
        let s = said.clone();
        let screen = FakeScreen { log: fake.log.clone(), ships: vec![("ARGO MOLE", Kind::Hostile), ("AEGS GLADIUS", Kind::Hostile), ("ANVL C8 PISCES", Kind::Friendly), ("DRAKE CUTLASS BLACK", Kind::Friendly)] };
        let h = Hands::start_with(fake.clone(), screen, || None, Box::new(move |t| s.lock().unwrap().push(t.to_string())), || {}, Limiter::default());
        h.send(Job::Target("cutlass".into()));
        wait_for(|| !said.lock().unwrap().is_empty());
        assert_eq!(said.lock().unwrap()[0], "Target cutlass, one hundred forty meters", "the cutlass already on screen didn't stop it; the small distance was read up close");
        let b = Binds::default();
        let log = fake.log.lock().unwrap().clone();
        assert_eq!(log.iter().filter(|e| **e == format!("down {:?}", b.cycle_hostile)).count(), target::MAX_PRESSES as usize);
        assert_eq!(log.iter().filter(|e| **e == format!("down {:?}", b.cycle_friendly)).count(), 2);
    }

    #[test]
    fn target_says_when_the_name_never_shows() {
        let fake = Fake::default();
        let said = Arc::new(Mutex::new(Vec::new()));
        let s = said.clone();
        let screen = FakeScreen { log: fake.log.clone(), ships: vec![] };
        let h = Hands::start_with(fake.clone(), screen, || None, Box::new(move |t| s.lock().unwrap().push(t.to_string())), || {}, Limiter::default());
        h.send(Job::Target("aurora".into()));
        // A name that never shows takes every press on both cycle keys: at least 2 x MAX_PRESSES x (TAP_MS + SETTLE_MS),
        // about 7.5 s, which a slow CI runner's sleeps can stretch past a flat 10 s. Wait for that, plus room.
        let cycle = Duration::from_millis(2 * target::MAX_PRESSES as u64 * (TAP_MS + SETTLE_MS));
        wait_within(cycle * 2 + Duration::from_secs(10), || !said.lock().unwrap().is_empty());
        assert_eq!(said.lock().unwrap()[0], "No aurora on the scope");
    }
}
