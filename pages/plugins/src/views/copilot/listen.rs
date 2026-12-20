//! Voice commands: hold your push-to-talk key, say a command, let go. The recording goes to the brain's
//! `/api/transcribe` (the same speech-to-text Chat uses), the words become a command (`command.rs`), and the command
//! goes to the game as one of its own actions (`live/action.rs`) or to the hands as keypresses (`macros.rs`). The
//! reply is spoken.
//!
//! The key is read with the game in front, so it works while you fly. It runs on its own thread for as long as Voice
//! commands is on.
use super::command::{self, Command, Scope};
use super::keys::{Input, Key};
use super::live::{action, discover};
use super::macros::{Job, Macro};
use super::mining::Table;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Records and transcribes. The app's is [`SystemEars`]; tests pass a fake.
pub trait Ears: Send + 'static {
    fn start(&mut self) -> Result<(), String>;
    /// The recording since `start`, as a WAV.
    fn stop(&mut self) -> Result<Vec<u8>, String>;
    fn transcribe(&mut self, wav: &[u8]) -> Result<String, String>;
}

/// Sends game actions. The app's is [`SystemGame`]; tests pass a fake.
pub trait Game: Send + 'static {
    fn trigger(&mut self, action: &str) -> Result<(), String>;
}

/// The computer's microphone and the brain's speech-to-text.
pub struct SystemEars {
    base: super::voice::Where,
    rec: Option<lightsmith_page_chat::voice::Recorder>,
}

impl SystemEars {
    pub fn new(base: super::voice::Where) -> Self { SystemEars { base, rec: None } }
}

impl Ears for SystemEars {
    fn start(&mut self) -> Result<(), String> {
        let rec = self.rec.get_or_insert_with(lightsmith_page_chat::voice::Recorder::new);
        rec.start()
    }
    fn stop(&mut self) -> Result<Vec<u8>, String> {
        self.rec.as_mut().ok_or("Nothing was recording.")?.stop()
    }
    fn transcribe(&mut self, wav: &[u8]) -> Result<String, String> {
        // A connect time limit only, never a whole-request one.
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).http_status_as_error(false).build().into();
        let mut r = agent.post(&format!("{}/api/transcribe", self.base.get())).header("x-bob", "1").header("content-type", "audio/wav").send(wav)
            .map_err(|_| format!("Can't reach {} to hear you. Check that Lightsmith is running there.", self.base.name()))?;
        let ok = r.status().is_success();
        let v: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
        if ok {
            Ok(v.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string())
        } else {
            Err(format!("Couldn't hear that: {}", v.get("error").and_then(|e| e.as_str()).unwrap_or("the speech service failed. Set it up in Settings, Voice.")))
        }
    }
}

/// The running game, found through its Game.log like the telemetry.
pub struct SystemGame { pub game_dir: PathBuf, pub passphrase: Option<String> }

impl Game for SystemGame {
    fn trigger(&mut self, name: &str) -> Result<(), String> {
        let (addr, log) = discover::find(&self.game_dir).map_err(|_| "the game isn't running with telemetry on".to_string())?;
        let pass = self.passphrase.clone().filter(|p| !p.trim().is_empty()).or_else(|| super::user_cfg::passphrase_beside(&log));
        action::trigger(&addr, pass.as_deref(), name)
    }
}

/// What can change while it runs.
#[derive(Clone, Debug)]
pub struct Setup {
    pub key: Key,
    pub macros: Vec<Macro>,
    /// RS numbers per ore, for "rs 6340".
    pub mining: Table,
    /// Which plugin is listening, and so which commands it hears.
    pub scope: Scope,
}

/// For a listener that never sends game actions (Game Macros).
pub struct NoGame;

impl Game for NoGame {
    fn trigger(&mut self, _: &str) -> Result<(), String> { Err("game actions are TACCO's".into()) }
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    pub listening: bool,
    /// The words last heard, and what came of them.
    pub words: Option<String>,
    pub result: Option<String>,
    pub problem: Option<String>,
}

/// Shorter presses than this are taken as a slip of the finger.
const SHORTEST: Duration = Duration::from_millis(250);

/// Listens until `stop` is set. `say` speaks a reply.
pub struct Listener {
    pub setup: Arc<Mutex<Setup>>,
    pub heard: Arc<Mutex<Heard>>,
    stop: Arc<AtomicBool>,
}

impl Listener {
    pub fn start(input: impl Input, ears: impl Ears, game: impl Game, hands: Sender<Job>, say: impl Fn(&str) + Send + 'static, wake: impl Fn() + Send + 'static, setup: Setup) -> Listener {
        let (setup, heard, stop) = (Arc::new(Mutex::new(setup)), Arc::new(Mutex::new(Heard::default())), Arc::new(AtomicBool::new(false)));
        let (s, h, st) = (setup.clone(), heard.clone(), stop.clone());
        std::thread::spawn(move || work(input, ears, game, hands, &say, &wake, &s, &h, &st));
        Listener { setup, heard, stop }
    }

    pub fn heard(&self) -> Heard { self.heard.lock().map(|h| h.clone()).unwrap_or_default() }
}

impl Drop for Listener {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

#[allow(clippy::too_many_arguments)]
fn work(input: impl Input, mut ears: impl Ears, mut game: impl Game, hands: Sender<Job>, say: &dyn Fn(&str), wake: &dyn Fn(), setup: &Mutex<Setup>, heard: &Mutex<Heard>, stop: &AtomicBool) {
    let update = |f: &dyn Fn(&mut Heard)| { if let Ok(mut h) = heard.lock() { f(&mut h); } wake(); };
    let mut since: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
        let Ok(s) = setup.lock().map(|s| s.clone()) else { return };
        let down = input.held(s.key);
        match (down, since) {
            (true, None) => match ears.start() {
                Ok(()) => { since = Some(Instant::now()); update(&|h| { h.listening = true; h.problem = None; }); }
                Err(e) => {
                    update(&|h| h.problem = Some(e.clone()));
                    // Wait for the key to come up before trying again.
                    while input.held(s.key) && !stop.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(20)); }
                }
            },
            (false, Some(at)) => {
                since = None;
                update(&|h| h.listening = false);
                let wav = ears.stop();
                if at.elapsed() < SHORTEST { continue; }
                let words = match wav.and_then(|w| ears.transcribe(&w)) {
                    Ok(w) => w,
                    Err(e) => { update(&|h| h.problem = Some(e.clone())); continue; }
                };
                let result = act_in(&words, &s.macros, &s.mining, s.scope, &mut game, &hands, say);
                update(&|h| { h.words = Some(words.clone()); h.result = Some(result.clone()); });
            }
            _ => {}
        }
    }
    if since.is_some() { let _ = ears.stop(); }
}

/// Does what the words ask and says how it went. Returns the line for the page.
pub fn act(words: &str, macros: &[Macro], mining: &Table, game: &mut dyn Game, hands: &Sender<Job>, say: &dyn Fn(&str)) -> String {
    act_in(words, macros, mining, Scope::Tacco, game, hands, say)
}

/// [`act`] for the plugin that is listening.
pub fn act_in(words: &str, macros: &[Macro], mining: &Table, scope: Scope, game: &mut dyn Game, hands: &Sender<Job>, say: &dyn Fn(&str)) -> String {
    match command::parse_in(words, macros, scope) {
        None => {
            if !words.trim().is_empty() { say("Say again"); }
            "Not a command I know.".into()
        }
        Some(Command::Action(name, reply)) => match game.trigger(name) {
            Ok(()) => { say(reply); format!("{reply}.") }
            Err(e) => { say("Couldn't do that"); format!("Couldn't: {e}") }
        },
        Some(Command::Rs(n)) => {
            let line = mining.say(n);
            say(&line);
            line
        }
        Some(Command::Hands(job, reply)) => {
            let line = reply.clone().unwrap_or_else(|| match &job {
                Job::Run(_) => "Running your macro".into(),
                Job::Speed(v) => format!("Setting speed {v:.0}"),
                Job::Limiter(f) => format!("Setting the limiter to {:.0} percent", f * 100.0),
                _ => "Done".into(),
            });
            let _ = hands.send(job);
            if let Some(r) = reply { say(&r); }
            format!("{line}.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::copilot::macros::tests::Fake as FakeKeys;
    use std::sync::mpsc::channel;

    #[derive(Default)]
    struct FakeGame { sent: Vec<String>, fail: bool }
    impl Game for FakeGame {
        fn trigger(&mut self, a: &str) -> Result<(), String> {
            self.sent.push(a.into());
            if self.fail { Err("the game isn't running with telemetry on".into()) } else { Ok(()) }
        }
    }

    #[test]
    fn words_become_game_actions_and_jobs_with_a_spoken_reply() {
        let (tx, rx) = channel();
        let said = Mutex::new(Vec::new());
        let say = |t: &str| said.lock().unwrap().push(t.to_string());
        let mut g = FakeGame::default();
        assert_eq!(act("Mining mode.", &[], &Table::default(), &mut g, &tx, &say), "Mining mode.");
        assert_eq!(g.sent, ["v_set_mining_mode"]);
        assert_eq!(act("set speed one fifty", &[], &Table::default(), &mut g, &tx, &say), "Setting speed 150.");
        assert_eq!(rx.try_recv().unwrap(), Job::Speed(150.0));
        assert_eq!(act("auto run on", &[], &Table::default(), &mut g, &tx, &say), "Not a command I know.", "auto-run is Game Macros'");
        assert_eq!(act_in("auto run on", &[], &Table::default(), Scope::Macros, &mut g, &tx, &say), "Auto-run on.");
        assert_eq!(rx.try_recv().unwrap(), Job::AutoRun(Some(true)));
        let t = Table::from_data(&serde_json::json!({ "mining": { "ores": [{ "name": "Quantainium", "rs": 3170, "tier": "legendary" }] } }));
        assert_eq!(act("RS 6340", &[], &t, &mut g, &tx, &say), "6340: two Quantainium rocks, legendary.");
        assert_eq!(act("tell me a joke", &[], &Table::default(), &mut g, &tx, &say), "Not a command I know.");
        let mut down = FakeGame { fail: true, ..Default::default() };
        assert!(act("gear up", &[], &Table::default(), &mut down, &tx, &say).contains("isn't running"));
        assert_eq!(*said.lock().unwrap(), ["Mining mode", "Say again", "Auto-run on", "6340: two Quantainium rocks, legendary.", "Say again", "Couldn't do that"]);
    }

    struct FakeEars { words: &'static str }
    impl Ears for FakeEars {
        fn start(&mut self) -> Result<(), String> { Ok(()) }
        fn stop(&mut self) -> Result<Vec<u8>, String> { Ok(vec![1, 2, 3]) }
        fn transcribe(&mut self, _wav: &[u8]) -> Result<String, String> { Ok(self.words.into()) }
    }

    #[test]
    fn holding_the_key_listens_and_letting_go_acts() {
        let keys = FakeKeys::default();
        let (tx, _rx) = channel();
        let said = Arc::new(Mutex::new(Vec::new()));
        let s2 = said.clone();
        // The push-to-talk key is "back" in the fake keyboard (the one it can hold).
        let key = crate::views::copilot::macros::Binds::default().back;
        let l = Listener::start(keys.clone(), FakeEars { words: "Lights on" }, FakeGame::default(), tx, move |t| s2.lock().unwrap().push(t.to_string()), || {}, Setup { key, macros: vec![], mining: Table::default(), scope: Scope::Tacco });
        *keys.back.lock().unwrap() = true;
        let until = Instant::now() + Duration::from_secs(5);
        while !l.heard().listening { assert!(Instant::now() < until); std::thread::sleep(Duration::from_millis(10)); }
        std::thread::sleep(SHORTEST + Duration::from_millis(50));
        *keys.back.lock().unwrap() = false;
        while l.heard().result.is_none() { assert!(Instant::now() < until); std::thread::sleep(Duration::from_millis(10)); }
        assert_eq!(l.heard().words.as_deref(), Some("Lights on"));
        assert_eq!(*said.lock().unwrap(), ["Lights on"]);
    }
}
