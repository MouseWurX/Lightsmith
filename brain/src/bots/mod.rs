// The chat bots: Telegram (telegram.rs) and Discord (discord.rs, with Keep order in discord_mod.rs and the requests room
// in room_gate.rs). Both are off until the person switches them on, since messages then pass through those companies'
// servers. Lightsmith asks for messages itself, so no port is opened on this computer.
//
// Each bot reaches the rest of the app only through `Host` (settings, the locked token store, the chat desk, the web),
// so the tests run a whole bot against a made-up host with no network and no computer. The network loops start only
// from `Brain::start_groups` ("rooms-live"); answering a settings page never starts one.

pub mod awake;
pub mod discord;
pub mod discord_mod;
pub mod room_gate;
pub mod routes;
mod slur_hashes;
pub mod socket;
pub mod telegram;
#[cfg(test)]
pub(crate) mod testing;

use crate::outside::Cut;
use crate::{js, Brain};
use serde_json::{json, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub type Work = Box<dyn FnOnce() + Send>;

/// What became of a message handed to the chat desk.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sent {
    /// The job's id; None when the app answered at once (a stop word, a note for the running job).
    pub job: Option<String>,
    pub ahead: usize,
    /// Why it was refused, when it was.
    pub error: Option<String>,
}

/// The app as a bot sees it.
pub trait Host: Send + Sync {
    fn cfg(&self) -> Value;
    /// A bot's token, "" when none is saved.
    fn token(&self, name: &str) -> String;
    /// Keeps a token in the locked store ("" takes it away).
    fn save_token(&self, name: &str, value: &str) -> Result<(), String>;
    /// Lays `patch` over config.json's own `key` object; a null takes a field away.
    fn save(&self, key: &str, patch: &Value) -> Result<(), String>;
    /// The paired owner's message, as if typed in the app.
    fn chat(&self, session: &str, text: &str) -> Sent;
    /// A public room's request (agent/guest.rs).
    fn guest(&self, session: &str, text: &str, guest: &Value) -> Sent;
    /// Stops this chat's waiting and running jobs; how many.
    fn stop_jobs(&self, session: &str) -> usize;
    fn job_open(&self, id: &str) -> bool;
    /// Answers an OK card. False when it was already answered.
    fn approve(&self, id: &str, allow: bool) -> bool;
    fn emit(&self, ev: Value);
    fn log(&self, kind: &str, text: &str);
    fn now(&self) -> i64;
    /// Whether the bots' connections may run (started by the app, not by a test or a one-off call).
    fn live(&self) -> bool;
    /// One HTTPS request with a deadline: status and body. `cut` ends it early. The address, headers and body never
    /// reach a command line or an error's text.
    fn web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], deadline: Duration, cut: &Arc<Cut>) -> Result<(u16, Vec<u8>), String>;
    fn connect(&self, url: &str) -> Result<Box<dyn socket::Socket>, String>;
    /// Waits here. False when the app is closing.
    fn pause(&self, d: Duration) -> bool;
    /// Runs work in order on a named lane of its own, after a wait.
    fn queue(&self, lane: &'static str, after: Duration, f: Work);
    /// Starts a bot's connection on its own thread.
    fn spawn(&self, name: &str, f: Work);
    /// Takes the owner's names, folders, keys and addresses out of a text (help_bundle.rs Scrub).
    fn scrub(&self, text: &str) -> String;
    /// Where the app saves what it makes.
    fn made_dirs(&self) -> Vec<String>;
    /// Keeps the computer awake, or lets it sleep again.
    fn awake(&self, on: bool);
    /// Bytes no one can guess (pairing codes, short ids).
    fn random(&self, n: usize) -> Vec<u8>;
}

/// Six digits, each code as likely as the next.
pub fn six_digits(h: &dyn Host) -> String {
    loop {
        let b = h.random(4);
        let n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        // The top of the range that would make small codes likelier is drawn again.
        if n < u32::MAX - u32::MAX % 1_000_000 {
            return format!("{:06}", n % 1_000_000);
        }
    }
}

/// Two short texts compared in the same time wherever they differ.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// A long reply in pieces of at most `max` characters, cut at a line or a space where it can be (telegram.js and
/// discord.js chunks). Counted in UTF-16 units, as both services do; a character is never cut in half.
pub fn chunks(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut s = text.trim().to_string();
    while js::len16(&s) > max {
        // The byte where `max` units end.
        let (mut units, mut end) = (0, 0);
        for (i, c) in s.char_indices() {
            if units + c.len_utf16() > max {
                break;
            }
            units += c.len_utf16();
            end = i + c.len_utf8();
        }
        let head = &s[..end];
        let half = |i: &usize| js::len16(&head[..*i]) >= max / 2;
        let cut = head.rfind('\n').filter(half).or_else(|| head.rfind(' ').filter(half)).unwrap_or(end);
        out.push(s[..cut].trim().to_string());
        s = s[cut..].trim().to_string();
    }
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// A form with files (multipart/form-data): the Content-Type and the body. `parts` are (name, file name, bytes).
pub fn form(h: &dyn Host, parts: &[(&str, Option<&str>, &[u8])]) -> (String, Vec<u8>) {
    let mark: String = h.random(16).iter().map(|b| format!("{b:02x}")).collect();
    let mut body = Vec::new();
    for (name, file, bytes) in parts {
        let file = file.map(|f| format!("; filename=\"{}\"", f.replace(['"', '\r', '\n'], "_"))).unwrap_or_default();
        let kind = if file.is_empty() { "" } else { "Content-Type: application/octet-stream\r\n" };
        body.extend_from_slice(format!("--{mark}\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n{kind}\r\n").as_bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{mark}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={mark}"), body)
}

/// The reply of one turn as its events come: the words as they are written, then the answer the app shows once it is
/// picked (a corrected answer replaces the first try), and lines of the bot's own under it.
#[derive(Default, Debug, Clone)]
pub struct Reply {
    text: String,
    under: Vec<String>,
}

impl Reply {
    pub fn token(&mut self, ev: &Value) {
        self.text.push_str(ev["text"].as_str().unwrap_or(""));
    }
    /// The turn's `final` event.
    pub fn picked(&mut self, ev: &Value) {
        let t = ev["text"].as_str().unwrap_or("");
        if !t.trim().is_empty() {
            self.text = t.to_string();
        }
    }
    pub fn add(&mut self, line: &str) {
        if !self.under.iter().any(|l| l == line) {
            self.under.push(line.to_string());
        }
    }
    /// edit-own.js: words changed before they were sent. False when they aren't in this reply.
    pub fn edit(&mut self, before: &str, after: &str) -> bool {
        if before.is_empty() || !self.text.contains(before) {
            return false;
        }
        self.text = self.text.replacen(before, after, 1);
        true
    }
    pub fn whole(&self) -> String {
        let t = self.text.trim();
        let mut all: Vec<&str> = Vec::new();
        if !t.is_empty() {
            all.push(t);
        }
        all.extend(self.under.iter().map(String::as_str));
        all.join("\n")
    }
}

/// The text of an OK card for a bot's owner: what it asks, the command on it, and whether it holds several steps.
pub fn card_text(ev: &Value) -> (String, bool) {
    let text = js::slice(ev["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("This step needs your OK."), 1500);
    let command = ev["command"].as_str().filter(|c| !c.is_empty()).map(|c| format!("\n\nCommand: {}", js::slice(c, 500))).unwrap_or_default();
    let many = ["together", "planCard", "plan"].iter().any(|k| js::truthy(ev.get(*k)));
    (format!("{text}{command}"), many)
}

/// "1 job is ahead of yours" as both bots say it.
pub fn ahead_line(n: usize) -> String {
    format!("Got it. {} ahead of yours.", if n == 1 { "One job is".to_string() } else { format!("{n} jobs are") })
}

// ---------------------------------------------------------------- the app itself

/// The bots of one brain, shared by its twins.
#[derive(Default)]
pub struct Bots {
    set: OnceLock<Set>,
    live: AtomicBool,
}

pub struct Set {
    pub host: Arc<dyn Host>,
    pub telegram: Arc<telegram::Telegram>,
    pub discord: Arc<discord::Discord>,
}

impl Bots {
    pub fn of(&self, b: &Brain) -> &Set {
        self.set.get_or_init(|| {
            let host: Arc<dyn Host> = Arc::new(BrainHost::new(b.twin()));
            let dir = b.home.data_dir.clone();
            Set { telegram: telegram::Telegram::new(host.clone()), discord: discord::Discord::new(host.clone(), Some(dir)), host }
        })
    }
}

/// server.js startTelegram and startDiscord: the bots that are switched on connect, and follow the chat's events.
pub fn start(b: &Brain) {
    if b.bots.live.swap(true, Ordering::SeqCst) {
        return;
    }
    let set = b.bots.of(b);
    b.desk().set_keep_order(Arc::new(discord_mod::Tool(set.discord.clone())));
    let rx = b.desk().subscribe();
    let (t, d, loops) = (set.telegram.clone(), set.discord.clone(), b.loops.clone());
    let _ = std::thread::Builder::new().name("bots-events".into()).spawn(move || loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(ev) => {
                t.watch(&ev);
                d.watch(&ev);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !loops.quitting() => {}
            Err(_) => return,
        }
    });
    set.telegram.sync();
    set.discord.sync();
}

/// The app is closing: both connections end, and the computer may sleep again.
pub fn stop(b: &Brain) {
    if let Some(s) = b.bots.set.get() {
        s.telegram.stop("off");
        s.discord.stop("off");
    }
    b.bots.live.store(false, Ordering::SeqCst);
}

/// Saves of config.json's bot settings, one at a time.
static SAVING: Mutex<()> = Mutex::new(());

type Lanes = Mutex<Vec<(&'static str, std::sync::mpsc::Sender<(Instant, Work)>)>>;

struct BrainHost {
    b: Brain,
    lanes: Lanes,
    awake: awake::Awake,
}

impl BrainHost {
    fn new(b: Brain) -> Self {
        BrainHost { b, lanes: Default::default(), awake: Default::default() }
    }
}

impl Host for BrainHost {
    fn cfg(&self) -> Value {
        self.b.cfg()
    }

    /// The token pasted in Settings comes first (an old copy in the environment would otherwise hide a new one), then
    /// the places Bob read it from.
    fn token(&self, name: &str) -> String {
        let (cfg, bx) = (self.b.cfg(), self.b.locked_box());
        let m = &self.b.machine;
        if m.env("BOB_RENT_KEYS").is_none_or(str::is_empty) && m.env("BOB_KEYS") != Some("env") {
            let s = crate::secret_box::saved_key(&self.b.home.data_dir, &bx, name);
            if !s.is_empty() {
                return s;
            }
        }
        crate::rooms::rent_key(&cfg, m, &bx, name)
    }

    fn save_token(&self, name: &str, value: &str) -> Result<(), String> {
        self.b.save_key(name, value)
    }

    /// telegram.js saveTelegram, discord.js saveDiscord: config.json only, never settings.json, so nothing that can
    /// write the settings file can open this door. An unreadable config.json stops the save.
    fn save(&self, key: &str, patch: &Value) -> Result<(), String> {
        let _one = SAVING.lock().unwrap();
        let file = &self.b.home.config_file;
        let mut raw = match std::fs::read_to_string(file) {
            Ok(t) => serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok().filter(Value::is_object).ok_or("config.json couldn't be read, so nothing was changed.")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(format!("config.json couldn't be read ({}), so nothing was changed.", e.kind())),
        };
        let mut own = raw.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
        for (k, v) in patch.as_object().into_iter().flatten() {
            if v.is_null() {
                own.shift_remove(k);
            } else {
                own.insert(k.clone(), v.clone());
            }
        }
        own.shift_remove("token"); // never kept here
        raw[key] = Value::Object(own);
        crate::mesh::write_config(file, &raw).map_err(|e| format!("config.json couldn't be saved ({}).", e.kind()))
    }

    fn chat(&self, session: &str, text: &str) -> Sent {
        // Someone else's profile is open on this computer: the owner's words don't go into that person's chats.
        if js::truthy(self.b.cfg().get("profileNow")) {
            return Sent { error: Some("Someone else's profile is open on the computer right now. Send it again once yours is.".into()), ..Sent::default() };
        }
        let r = self.b.desk().chat(&json!({ "text": text, "sessionId": session }));
        if r.status != 200 {
            return Sent { error: Some(r.body["error"].as_str().unwrap_or("It couldn't be started.").to_string()), ..Sent::default() };
        }
        Sent { job: r.body["jobId"].as_str().map(str::to_string), ahead: r.body["ahead"].as_u64().unwrap_or(0) as usize, error: None }
    }

    fn guest(&self, session: &str, text: &str, guest: &Value) -> Sent {
        let (id, ahead) = self.b.desk().guest(session, text, guest);
        Sent { job: Some(id), ahead, error: None }
    }

    fn stop_jobs(&self, session: &str) -> usize {
        let d = self.b.desk();
        d.jobs_of(session).iter().filter(|id| d.queue_button("cancel", &json!({ "id": id })).status == 200).count()
    }

    fn job_open(&self, id: &str) -> bool {
        self.b.desk().job_open(id)
    }

    fn approve(&self, id: &str, allow: bool) -> bool {
        self.b.desk().approve(&json!({ "id": id, "allow": allow })).status == 200
    }

    fn emit(&self, ev: Value) {
        if let Some(d) = self.b.agent.get() {
            d.broadcast(ev);
        }
    }

    fn log(&self, kind: &str, text: &str) {
        crate::logbook::log(&self.b.cfg(), kind, text);
    }

    fn now(&self) -> i64 {
        js::now_ms() as i64
    }

    fn live(&self) -> bool {
        self.b.bots.live.load(Ordering::SeqCst)
    }

    fn web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], deadline: Duration, cut: &Arc<Cut>) -> Result<(u16, Vec<u8>), String> {
        if !self.live() {
            return Err("the bots aren't running here".into());
        }
        // hang-guard.js deadline: a request that takes too long, or that the app's closing overtakes, is ended.
        let done = Arc::new(AtomicBool::new(false));
        let (d, c, loops, end) = (done.clone(), cut.clone(), self.b.loops.clone(), Instant::now() + deadline);
        let _ = std::thread::Builder::new().name("bots-deadline".into()).spawn(move || {
            while !d.load(Ordering::SeqCst) {
                if Instant::now() > end || loops.quitting() {
                    c.cut();
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let r = (|| {
            let mut o = self.b.fetch.send_web(method, url, headers, body, cut).map_err(|_| "no answer".to_string())?;
            let mut out = Vec::new();
            (&mut o.body).take(16 * 1024 * 1024).read_to_end(&mut out).map_err(|_| "the answer was cut off".to_string())?;
            Ok((o.status, out))
        })();
        done.store(true, Ordering::SeqCst);
        r
    }

    fn connect(&self, url: &str) -> Result<Box<dyn socket::Socket>, String> {
        if !self.live() {
            return Err("the bots aren't running here".into());
        }
        socket::open(url)
    }

    fn pause(&self, d: Duration) -> bool {
        self.b.loops.sleep(d)
    }

    fn queue(&self, lane: &'static str, after: Duration, f: Work) {
        let at = Instant::now() + after;
        let mut lanes = self.lanes.lock().unwrap();
        let mut item = (at, f);
        if let Some((_, tx)) = lanes.iter().find(|l| l.0 == lane) {
            match tx.send(item) {
                Ok(()) => return,
                Err(e) => item = e.0, // its thread ended: a new one takes over below
            }
        }
        lanes.retain(|l| l.0 != lane);
        let (tx, rx) = std::sync::mpsc::channel::<(Instant, Work)>();
        let _ = tx.send(item);
        lanes.push((lane, tx));
        let loops = self.b.loops.clone();
        let _ = std::thread::Builder::new().name(format!("bots-{lane}")).spawn(move || {
            // Work whose time hasn't come waits beside the rest, so it never holds the lane up.
            let mut later: Vec<(Instant, Work)> = Vec::new();
            loop {
                let next = later.iter().map(|w| w.0).min();
                let wait = next.map_or(Duration::from_secs(1), |t| t.saturating_duration_since(Instant::now())).min(Duration::from_secs(1));
                match rx.recv_timeout(wait) {
                    Ok(w) => later.push(w),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => return,
                }
                if loops.quitting() {
                    return;
                }
                while let Some(i) = later.iter().enumerate().filter(|(_, w)| w.0 <= Instant::now()).min_by_key(|(_, w)| w.0).map(|(i, _)| i) {
                    let (_, f) = later.remove(i);
                    // One piece of work that breaks never ends the lane.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
                }
            }
        });
    }

    fn spawn(&self, name: &str, f: Work) {
        let _ = std::thread::Builder::new().name(name.into()).spawn(f);
    }

    fn scrub(&self, text: &str) -> String {
        crate::shell::help_bundle::Scrub::new(&self.b.cfg(), &self.b.machine).text(text)
    }

    fn made_dirs(&self) -> Vec<String> {
        crate::files::output_dirs(&self.b.cfg(), &self.b.machine)
    }

    fn awake(&self, on: bool) {
        if let Some(said) = self.awake.set(on && self.live(), &self.b.machine.platform) {
            self.log("discord", &said);
        }
    }

    fn random(&self, n: usize) -> Vec<u8> {
        crate::agent::live::random_bytes(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_replies_are_cut_at_a_line_or_a_space_and_never_inside_a_character() {
        assert_eq!(chunks("  short  ", 10), ["short"]);
        assert!(chunks("   ", 10).is_empty());
        assert_eq!(chunks("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(chunks("aaaaaa\nbbb ccc", 11), ["aaaaaa", "bbb ccc"]);
        let long = "\u{1F600}".repeat(9); // two units each
        let c = chunks(&long, 5);
        assert!(c.iter().all(|p| js::len16(p) <= 5));
        assert_eq!(c.concat(), long);
    }

    #[test]
    fn the_picked_answer_replaces_the_first_try_and_the_bots_lines_stay() {
        let mut r = Reply::default();
        r.token(&json!({ "text": "Let me look. It is 4" }));
        r.add("(Made it.)");
        r.add("(Made it.)");
        r.picked(&json!({ "text": "It is 5." }));
        r.token(&json!({ "text": " *(stopped)*" }));
        assert_eq!(r.whole(), "It is 5. *(stopped)*\n(Made it.)");
        assert!(r.edit("5", "6") && !r.edit("nope", "x"));
        assert!(r.whole().starts_with("It is 6."));
    }

    #[test]
    fn codes_match_only_whole() {
        assert!(same("123456", "123456"));
        assert!(!same("123456", "123457") && !same("123456", "12345"));
    }

    #[test]
    fn a_bots_settings_go_in_config_json_and_a_broken_file_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("ls-bots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        std::fs::write(&file, r#"{"port":7777,"telegram":{"enabled":false,"ownerName":"x"}}"#).unwrap();
        let home = crate::Home::new(file.clone(), Some(dir.clone()), &Value::Null);
        let h = BrainHost::new(Brain::with_machine(home, crate::Machine::test()));
        h.save("telegram", &json!({ "enabled": true, "ownerName": null, "token": "never" })).unwrap();
        let v = js::read_json(&file).unwrap();
        assert_eq!(v, json!({ "port": 7777, "telegram": { "enabled": true } }));
        std::fs::write(&file, "{ not json").unwrap();
        assert!(h.save("telegram", &json!({ "enabled": false })).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
        // Not started by the app: nothing reaches the network.
        assert!(h.web("GET", "https://example.com/", &[], b"", Duration::from_secs(1), &Cut::new()).is_err());
        assert!(h.connect("wss://gateway.discord.gg/").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
