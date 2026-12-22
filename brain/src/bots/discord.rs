// Discord (discord.js; Settings, Connectors, Discord). Off unless switched on.
//
// Lightsmith joins the person's Discord server as a bot they make themselves in the Discord Developer Portal; its token
// is kept in the locked store and never shown again. Never a normal user account (that's against Discord's rules).
//
// In the channels on the list, people call it with the wake phrase or by mentioning the bot. Discord is other people,
// so their requests are guest jobs (mesh_jobs.rs): only the kinds of job ticked in Settings, nothing of the owner's
// in reach, the chat kept in memory only. Each request waits in the requests room (room_gate.rs) for the owner's OK
// unless Auto-accept is on. A reply goes only to the channel it was asked in, pings nobody else, and is cleaned first:
// names, this computer, folders, addresses and anything that looks like a key come out. Files go there only with
// "Share what is made" on, and only the ones made for that request. An OK card for such a job is answered No.
//
// Direct messages are the owner's own: with "Discord DMs" on, the one paired account gets the full assistant in a
// "discord-dm" chat, like Telegram. Everyone else who writes to the bot gets silence.
//
// Keep order, the moderation, is in discord_mod.rs.

use super::discord_mod as moderation;
use super::room_gate::{Ask, Refused, RoomGate};
use super::socket::{Got, Socket};
use super::telegram::{card_press, stopped_line, MAX_MISSES, PAIR_MINUTES};
use super::{ahead_line, card_text, chunks, form, same, six_digits, Host, Reply};
use crate::js;
use crate::mesh_jobs::room_chat_id;
use crate::outside::Cut;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const TOKEN_ENV: &str = "BOB_DISCORD_TOKEN";
/// A channel's chat is discord-<channel id>.
pub const SESSION: &str = "discord-";
pub const DM_SESSION: &str = "discord-dm";
/// Fixed here, so a settings file can't send anything anywhere else.
const API: &str = "https://discord.com/api/v10";
const GATEWAY: &str = "wss://gateway.discord.gg/?v=10&encoding=json";
/// The form Discord asks every bot to use, with no address of ours in it.
const AGENT: &str = "DiscordBot (https://discord.com, 1.0)";
pub const MAX_TEXT: usize = 1900; // Discord's limit is 2000
const MAX_FILE: u64 = 10 * 1024 * 1024;
const MAX_IN: usize = 2000;
const MAX_JOBS: usize = 3;
const COOLDOWN: i64 = 15_000;
const IN: &str = "discord-in";
pub const OUT: &str = "discord-out";
/// GUILDS, GUILD_MESSAGES, DIRECT_MESSAGES, MESSAGE_CONTENT (switched on in the Developer Portal).
pub const INTENTS: u64 = 1 | 1 << 9 | 1 << 12 | 1 << 15;
pub const DEFAULT_WAKE: &str = "hey lightsmith*";
const PAIRED: &str = "Paired. Lightsmith now answers you here, and only you. Send anything you would type in the app. /stop stops this chat's work.";

/// What people may ask for: id, label, tools, on to start with.
pub const JOB_TYPES: &[(&str, &str, &[&str], bool)] = &[
    ("chat", "Chat and answers", &[], true),
    ("code", "Help with code", &[], true),
    ("web", "Search the web", &["web_search", "fetch_page"], false),
    ("pictures", "Make pictures", &["make_image"], false),
    ("clips", "Make video clips", &["make_video"], false),
    ("music", "Make music", &["make_music"], false),
    ("sounds", "Make sound effects", &["make_sound"], false),
];

/// discord.js TOKEN_RX.
pub fn token_ok(t: &str) -> bool {
    let p: Vec<&str> = t.split('.').collect();
    p.len() == 3 && (20..=40).contains(&p[0].len()) && (4..=10).contains(&p[1].len()) && (20..=60).contains(&p[2].len()) && p.iter().all(|x| x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'))
}

/// A Discord id: 15 to 22 digits.
pub fn is_id(s: &str) -> bool {
    (15..=22).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit())
}

/// Ids typed in a box or kept as a list, each once, at most 50.
pub fn id_list(v: Option<&Value>) -> Vec<String> {
    let text = match v {
        Some(Value::Array(a)) => a.iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join(" "),
        v => js::string_or_empty(v),
    };
    let mut out: Vec<String> = Vec::new();
    for x in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|x| is_id(x)) {
        if !out.iter().any(|o| o == x) && out.len() < 50 {
            out.push(x.into());
        }
    }
    out
}

pub fn str_of(v: &Value) -> String {
    js::string_or_empty(Some(v))
}

/// A name as a server shows it, cleaned.
pub fn tidy_name(s: &str, n: usize) -> String {
    js::slice(&s.chars().filter(|c| !(c.is_control() || matches!(c, '<' | '>' | '@' | '`'))).collect::<String>(), n)
}

pub fn name_of(m: &Value) -> String {
    let n = [&m["member"]["nick"], &m["author"]["global_name"], &m["author"]["username"], &m["user"]["global_name"], &m["user"]["username"]].into_iter().find_map(|v| v.as_str().filter(|s| !s.is_empty())).unwrap_or("someone");
    Some(tidy_name(n, 40)).filter(|n| !n.is_empty()).unwrap_or_else(|| "someone".into())
}

pub fn clean_wake(v: Option<&Value>) -> String {
    let s = js::slice(js::trim(&js::string_or_empty(v).chars().filter(|c| !c.is_control()).collect::<String>()), 100);
    if js::trim(&s.replace('*', "")).is_empty() {
        String::new()
    } else {
        s
    }
}

#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub enabled: bool,
    pub wake: String,
    pub case_sensitive: bool,
    pub channels: Vec<String>,
    pub people: Vec<String>,
    pub jobs: Vec<(&'static str, bool)>,
    pub share: bool,
    pub auto_accept: bool,
    pub keep_awake: bool,
    pub dm: bool,
    pub owner: Option<String>,
    pub owner_name: String,
    pub dm_approve: bool,
    pub dm_pictures: bool,
    pub chat: bool,
    pub show_channel: bool,
    dm_channel: String,
}

pub fn settings(cfg: &Value) -> Settings {
    let d = cfg.get("discord").cloned().unwrap_or(Value::Null);
    let on = |k: &str| d[k] == true;
    let owner = str_of(&d["ownerId"]);
    Settings {
        enabled: on("enabled"),
        wake: Some(clean_wake(d.get("wake"))).filter(|w| !w.is_empty()).unwrap_or_else(|| DEFAULT_WAKE.into()),
        case_sensitive: on("caseSensitive"),
        channels: id_list(d.get("channels")),
        people: id_list(d.get("people")),
        jobs: JOB_TYPES.iter().map(|t| (t.0, d["jobs"][t.0].as_bool().unwrap_or(t.3))).collect(),
        share: on("share"),
        auto_accept: on("autoAccept"),
        keep_awake: on("keepAwake"),
        dm: on("dmEnabled"),
        owner: is_id(&owner).then_some(owner),
        owner_name: js::slice(&str_of(&d["ownerName"]), 80),
        dm_approve: on("dmApprove"),
        dm_pictures: on("dmPictures"),
        chat: d["chat"] != false,
        show_channel: on("showChannel"),
        dm_channel: str_of(&d["dmChannel"]),
    }
}

impl Settings {
    fn job(&self, id: &str) -> bool {
        self.jobs.iter().any(|j| j.0 == id && j.1)
    }
    /// toolsFor: what a request from the server may use.
    pub fn tools(&self) -> Vec<&'static str> {
        JOB_TYPES.iter().filter(|t| self.job(t.0)).flat_map(|t| t.2.iter().copied()).collect()
    }
}

/// cleanDiscordPatch: only these keys, only these types.
pub fn clean_patch(b: &Value, cfg: &Value) -> Value {
    let mut out = json!({});
    for k in ["enabled", "chat", "caseSensitive", "share", "autoAccept", "keepAwake", "dmEnabled", "dmApprove", "dmPictures", "showChannel"] {
        if let Some(v) = b.get(k) {
            out[k] = json!(*v == true);
        }
    }
    let wake = clean_wake(b.get("wake"));
    if !wake.is_empty() {
        out["wake"] = json!(wake);
    }
    for k in ["channels", "people"] {
        if b.get(k).is_some() {
            out[k] = json!(id_list(b.get(k)));
        }
    }
    if b["jobs"].is_object() {
        let mut jobs = json!({});
        for (id, on) in settings(cfg).jobs {
            jobs[id] = json!(b["jobs"].get(id).map_or(on, |v| *v == true));
        }
        out["jobs"] = jobs;
    }
    out
}

/// matchWake: "hey lightsmith*" gives the words after it. The * may sit anywhere; none means one at the end. A phrase
/// that ends in a letter needs a gap after it, so a longer word that starts the same isn't a call.
pub fn match_wake(pattern: &str, text: &str, case_sensitive: bool) -> Option<String> {
    let (pre, post) = pattern.split_once('*').map(|(a, b)| (a.to_string(), b.replace('*', ""))).unwrap_or((pattern.to_string(), String::new()));
    let raw: Vec<char> = js::trim(text).chars().collect();
    let (pre, post): (Vec<char>, Vec<char>) = (pre.chars().collect(), post.chars().collect());
    if raw.len() < pre.len() + post.len() {
        return None;
    }
    let eq = |a: &[char], b: &[char]| a.iter().zip(b).all(|(x, y)| x == y || (!case_sensitive && x.to_lowercase().eq(y.to_lowercase())));
    let (head, rest) = raw.split_at(pre.len());
    let (mid, tail) = rest.split_at(rest.len() - post.len());
    if !eq(head, &pre) || !eq(tail, &post) {
        return None;
    }
    let glued = |a: Option<&char>, b: Option<&char>| a.is_some_and(|c| c.is_alphanumeric()) && b.is_some_and(|c| c.is_alphanumeric());
    if glued(pre.last(), mid.first()) || glued(mid.last(), post.first()) {
        return None;
    }
    Some(ask_words(&mid.iter().collect::<String>()))
}

fn ask_words(s: &str) -> String {
    js::trim(s.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | ';' | '.' | '!' | '?' | '-'))).to_string()
}

/// What kind of job a request is, in the words of the tick boxes (jobTypeOf).
pub fn job_type(text: &str) -> &'static str {
    static MUSIC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(song|music|tune|track|melody|beat|chiptune|soundtrack|jingle)\b").unwrap());
    static SFX: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(sound effects?|sfx|sound of|noise of)\b").unwrap());
    if MUSIC.is_match(text) {
        return "music";
    }
    if SFX.is_match(text) {
        return "sounds";
    }
    match crate::agent::live::kind_of(text) {
        "picture" => "pictures",
        "video" => "clips",
        "research" => "web",
        "code" => "code",
        _ => "chat",
    }
}

/// cleaner: what belongs to the owner or this computer comes out of a reply (after Host::scrub).
pub fn clean_reply(scrubbed: &str) -> String {
    static PATHS: LazyLock<fancy_regex::Regex> = LazyLock::new(|| fancy_regex::Regex::new(r#"(?i)(?:\b[a-z]:[\\/]|\\\\[\w.-]+\\|(?<![\w.])~[\\/]|(?<![\w:/.])/(?:home|users|mnt|var|tmp|etc|opt|root|private|volumes)/)[^\s"'`<>|*?]*"#).unwrap());
    static PAGES: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)(?:https?://(?:localhost|127\.0\.0\.1|\[::1\]|0\.0\.0\.0|[\w-]+\.local|192\.168\.\d+\.\d+|10\.\d+\.\d+\.\d+)(?::\d+)?)?/(?:images|api|made|files)/[^\s)>"']*"#).unwrap());
    static NAMES: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b\d{4}-\d{2}-\d{2}-[0-9a-f]{8}\.(?:png|jpe?g|webp|mp4|webm|wav|mp3|ogg|flac)\b").unwrap());
    static ALL: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"@(everyone|here)\b").unwrap());
    let t = PATHS.replace_all(scrubbed, "[a folder on the owner's computer]");
    let t = PAGES.replace_all(&t, "[the app's own page]");
    let t = NAMES.replace_all(&t, "[a file]");
    ALL.replace_all(&t, "@\u{200b}$1").into_owned()
}

struct Job {
    channel: String,
    message: String,
    line: String,
    reply: Reply,
    started: i64,
    files: Vec<String>,
    failed: bool,
}

#[derive(Default)]
struct State {
    running: bool,
    turn: u64,
    status: String,
    bot_id: String,
    bot_name: String,
    /// For a resume after a drop: the session's id and where to resume it.
    session: Option<(String, String)>,
    seq: Option<i64>,
    /// The intents the running connection asked for.
    asked_for: Option<u64>,
    jobs: HashMap<String, Job>,
    last_ask: HashMap<String, i64>,
    /// Channels that sent a message while not on the list (Settings offers Add).
    unlisted: Vec<(String, String)>,
    names: HashMap<String, String>,
    chat_off_said: HashMap<String, i64>,
    said_at: i64,
    pair: Option<(String, i64)>,
    pair_locked: bool,
    misses: u32,
    replies: HashMap<String, Reply>,
    waits_said: HashSet<String>,
}

/// What a message on the gateway asks the connection's thread to do.
#[derive(Debug, PartialEq)]
pub enum Act {
    Send(Value),
    /// Heartbeats every this many milliseconds.
    Beat(u64),
    /// The other side heard the last heartbeat.
    Heard,
    /// Close and connect again.
    Again,
}

pub struct Discord {
    pub host: Arc<dyn Host>,
    st: Mutex<State>,
    gate: Mutex<RoomGate>,
    pub(super) order: Mutex<moderation::State>,
    pub(super) order_file: Option<PathBuf>,
}

/// Options of a REST call.
#[derive(Default)]
pub struct With<'a> {
    pub reason: &'a str,
    pub form: Option<(String, Vec<u8>)>,
}

impl Discord {
    pub fn new(host: Arc<dyn Host>, dir: Option<PathBuf>) -> Arc<Discord> {
        let order_file = dir.as_ref().map(|d| d.join(moderation::FILE));
        Arc::new(Discord {
            host,
            st: Mutex::new(State { status: "off".into(), ..State::default() }),
            gate: Mutex::new(RoomGate::open("discord", dir)),
            order: Mutex::new(moderation::State::open(order_file.as_deref())),
            order_file,
        })
    }

    pub fn token(&self) -> String {
        let t = js::trim(&self.host.token(TOKEN_ENV)).to_string();
        if token_ok(&t) {
            t
        } else {
            String::new()
        }
    }

    pub fn settings(&self) -> Settings {
        settings(&self.host.cfg())
    }

    pub fn log(&self, t: &str) {
        self.host.log("discord", t);
    }

    pub fn running(&self) -> bool {
        self.st.lock().unwrap().running
    }

    fn intents(&self) -> u64 {
        INTENTS | self.order_intents()
    }

    /// Starts or stops the connection to match the settings. Safe to call any time; nothing connects unless the app
    /// started the bots.
    pub fn sync(self: &Arc<Self>) {
        let s = self.settings();
        let wanted = s.enabled || s.dm;
        if wanted && !self.token().is_empty() {
            // Keep order's Welcome or Raid guard needs one more kind of event: a running bot reconnects to ask for it.
            let intents = self.intents();
            let changed = {
                let st = self.st.lock().unwrap();
                st.running && st.asked_for.is_some_and(|a| a != intents)
            };
            if changed {
                self.stop("starting");
            }
            self.start();
        } else {
            self.stop(if wanted { "no token" } else { "off" });
        }
        let now = self.host.now();
        let fresh = {
            let st = self.st.lock().unwrap();
            s.dm && s.owner.is_none() && !st.pair_locked && st.pair.as_ref().is_none_or(|p| p.1 < now)
        };
        if fresh {
            self.new_code();
        }
        if !s.dm || s.owner.is_some() {
            self.drop_code();
        }
        self.host.awake(s.keep_awake && self.running());
    }

    fn start(self: &Arc<Self>) {
        let mut st = self.st.lock().unwrap();
        if st.running {
            return;
        }
        st.status = "starting".into();
        if !self.host.live() {
            return;
        }
        st.running = true;
        st.turn += 1;
        st.asked_for = None;
        st.session = None;
        st.seq = None;
        let (me, turn) = (self.clone(), st.turn);
        drop(st);
        self.host.spawn("discord", Box::new(move || me.run(turn)));
    }

    pub fn stop(&self, why: &str) {
        {
            let mut st = self.st.lock().unwrap();
            st.running = false;
            st.status = why.into();
        }
        self.host.awake(false);
    }

    pub fn new_code(&self) {
        let code = six_digits(self.host.as_ref());
        let mut st = self.st.lock().unwrap();
        st.pair_locked = false;
        st.misses = 0;
        st.pair = Some((code, self.host.now() + PAIR_MINUTES * 60_000));
    }

    pub fn drop_code(&self) {
        self.st.lock().unwrap().pair = None;
    }

    pub fn save_token(self: &Arc<Self>, token: &str) -> Result<(), String> {
        let t = js::trim(token);
        if !token_ok(t) {
            return Err("That doesn't look like a Discord bot token. Copy it again from the Bot page (Reset Token).".into());
        }
        self.host.save_token(TOKEN_ENV, t)?;
        self.stop("starting");
        Ok(())
    }

    // ------------------------------------------------------------ the connection

    fn mine(&self, turn: u64) -> bool {
        let st = self.st.lock().unwrap();
        st.running && st.turn == turn
    }

    fn run(self: Arc<Self>, turn: u64) {
        let mut backoff = 5u64;
        let mut resume = false;
        while self.mine(turn) {
            let url = {
                let st = self.st.lock().unwrap();
                let own = st.session.as_ref().filter(|_| resume).map(|s| format!("{}/?v=10&encoding=json", s.1.trim_end_matches('/')));
                own.filter(|u| gateway_ok(u)).unwrap_or_else(|| GATEWAY.into())
            };
            resume = resume && url != GATEWAY;
            let (why, code) = match self.host.connect(&url) {
                Ok(mut s) => match self.pump(s.as_mut(), turn, resume, &mut backoff) {
                    Some(code) => (format!("Discord dropped the connection ({})", code.map_or("no code".to_string(), |c| c.to_string())), code),
                    None => return,
                },
                Err(e) => (format!("couldn't connect ({e})"), Some(4007)),
            };
            if !self.mine(turn) {
                return;
            }
            // These won't get better by trying again.
            if let Some(end) = fatal(code) {
                let mut st = self.st.lock().unwrap();
                st.running = false;
                st.status = end.into();
                drop(st);
                self.host.awake(false);
                return self.log(&format!("Discord ended the connection ({}): {end}", code.unwrap_or(0)));
            }
            {
                let mut st = self.st.lock().unwrap();
                resume = !matches!(code, Some(4007 | 4009)) && st.session.is_some();
                if !resume {
                    st.session = None;
                }
                st.status = "retrying".into();
            }
            self.log(&format!("{why}; trying again in {backoff} s"));
            for _ in 0..backoff {
                if !self.host.pause(Duration::from_secs(1)) || !self.mine(turn) {
                    return;
                }
            }
            backoff = (backoff * 2).min(300);
        }
    }

    /// Reads one connection until it ends: Some(close code), or None when it was stopped here.
    fn pump(self: &Arc<Self>, s: &mut dyn Socket, turn: u64, resume: bool, backoff: &mut u64) -> Option<Option<u16>> {
        let mut every: Option<Duration> = None;
        let mut last = Instant::now();
        let mut heard = true;
        let opened = Instant::now();
        loop {
            if !self.mine(turn) {
                s.close(1000);
                return None;
            }
            if every.is_none() && opened.elapsed() > Duration::from_secs(30) {
                s.close(4000);
                return Some(None);
            }
            if every.is_some_and(|e| last.elapsed() >= e) {
                if !heard {
                    self.log("Discord stopped answering; connecting again");
                    s.close(4000);
                    return Some(None);
                }
                heard = false;
                last = Instant::now();
                let seq = self.st.lock().unwrap().seq;
                if !s.send(&json!({ "op": 1, "d": seq }).to_string()) {
                    return Some(None);
                }
            }
            match s.read() {
                Got::Quiet => {}
                Got::Closed(c) => return Some(c),
                Got::Text(t) => {
                    let Ok(p) = serde_json::from_str::<Value>(&t) else { continue };
                    for a in self.on_gateway(&p, resume) {
                        match a {
                            Act::Send(v) => {
                                if !s.send(&v.to_string()) {
                                    return Some(None);
                                }
                            }
                            Act::Beat(ms) => {
                                every = Some(Duration::from_millis(ms));
                                last = Instant::now();
                            }
                            Act::Heard => heard = true,
                            Act::Again => {
                                s.close(4000);
                                return Some(None);
                            }
                        }
                    }
                    if self.st.lock().unwrap().status == "on" {
                        *backoff = 5;
                    }
                }
            }
        }
    }

    /// onGateway: one message from Discord's gateway.
    pub fn on_gateway(self: &Arc<Self>, p: &Value, resume: bool) -> Vec<Act> {
        if let Some(s) = p["s"].as_i64() {
            self.st.lock().unwrap().seq = Some(s);
        }
        let d = &p["d"];
        match p["op"].as_i64() {
            Some(10) => {
                let beat = Act::Beat(d["heartbeat_interval"].as_u64().unwrap_or(41_250).max(1000));
                let (token, intents) = (self.token(), self.intents());
                let mut st = self.st.lock().unwrap();
                let hello = match st.session.as_ref().filter(|_| resume) {
                    Some((id, _)) => json!({ "op": 6, "d": { "token": token, "session_id": id, "seq": st.seq } }),
                    None => json!({ "op": 2, "d": { "token": token, "intents": intents, "properties": { "os": std::env::consts::OS, "browser": "bot", "device": "bot" } } }),
                };
                st.asked_for = Some(intents);
                vec![beat, Act::Send(hello)]
            }
            Some(11) => vec![Act::Heard],
            Some(1) => vec![Act::Send(json!({ "op": 1, "d": self.st.lock().unwrap().seq }))],
            Some(7) => vec![Act::Again],
            Some(9) => {
                if *d != true {
                    self.st.lock().unwrap().session = None;
                }
                vec![Act::Again]
            }
            Some(0) => {
                self.on_event(p["t"].as_str().unwrap_or(""), d);
                vec![]
            }
            _ => vec![],
        }
    }

    fn on_event(self: &Arc<Self>, t: &str, d: &Value) {
        match t {
            "READY" => {
                let name = str_of(&d["user"]["username"]);
                let mut st = self.st.lock().unwrap();
                st.session = Some((str_of(&d["session_id"]), str_of(&d["resume_gateway_url"])));
                st.bot_id = str_of(&d["user"]["id"]);
                st.bot_name = name;
                st.status = "on".into();
                drop(st);
                self.log("connected to Discord");
            }
            "RESUMED" => self.st.lock().unwrap().status = "on".into(),
            "GUILD_CREATE" => self.order_guild(d),
            "GUILD_MEMBER_ADD" | "MESSAGE_CREATE" | "INTERACTION_CREATE" => {
                let (me, t, d) = (self.clone(), t.to_string(), d.clone());
                self.host.queue(
                    IN,
                    Duration::ZERO,
                    Box::new(move || match t.as_str() {
                        "GUILD_MEMBER_ADD" => me.order_joined(&d),
                        "MESSAGE_CREATE" => me.message(&d),
                        _ => me.button(&d),
                    }),
                );
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ REST

    pub fn rest(&self, method: &str, route: &str, body: Option<&Value>, w: With) -> Result<Value, String> {
        let token = self.token();
        if token.is_empty() {
            return Err("no bot token is saved".into());
        }
        let mut headers = vec![("authorization".to_string(), format!("Bot {token}")), ("user-agent".to_string(), AGENT.to_string())];
        if !w.reason.is_empty() {
            headers.push(("x-audit-log-reason".into(), crate::files::encode_uri_component(&js::slice(w.reason, 300))));
        }
        let (bytes, wait) = match w.form {
            Some((kind, bytes)) => {
                headers.push(("content-type".into(), kind));
                (bytes, 120)
            }
            None => {
                headers.push(("content-type".into(), "application/json".into()));
                (body.map(|b| b.to_string().into_bytes()).unwrap_or_default(), 30)
            }
        };
        if bytes.is_empty() && method != "GET" {
            headers.push(("content-length".into(), "0".into()));
        }
        for i in 0..2 {
            let (code, out) = self.host.web(method, &format!("{API}{route}"), &headers, &bytes, Duration::from_secs(wait), &Cut::new())?;
            let v: Value = serde_json::from_slice(&out).unwrap_or(Value::Null);
            if code == 429 && i == 0 {
                let wait = v["retry_after"].as_f64().unwrap_or(1.0).clamp(0.5, 10.0);
                self.host.pause(Duration::from_millis((wait * 1000.0) as u64));
                continue;
            }
            if code >= 300 {
                let why = v["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("Discord said {code}"));
                return Err(js::slice(&why.replace(&token, "..."), 200));
            }
            return Ok(v);
        }
        Err("Discord is busy".into())
    }

    pub fn post_json(&self, route: &str, body: Value) -> Result<Value, String> {
        self.rest("POST", route, Some(&body), With::default())
    }

    /// A channel's name, asked of Discord once and kept in memory; "" when it can't be read.
    fn channel_name(&self, id: &str) -> String {
        if let Some(n) = self.st.lock().unwrap().names.get(id) {
            return n.clone();
        }
        let n = self.rest("GET", &format!("/channels/{id}"), None, With::default()).map(|c| tidy_name(c["name"].as_str().unwrap_or(""), 100)).unwrap_or_default();
        self.st.lock().unwrap().names.insert(id.into(), n.clone());
        n
    }

    /// A reply in a channel: cleaned, in pieces, answering the message it is for, pinging only its writer.
    fn post(self: &Arc<Self>, channel: &str, message: &str, text: &str) {
        let (me, channel, message) = (self.clone(), channel.to_string(), message.to_string());
        let text = clean_reply(&self.host.scrub(text));
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                for (i, p) in chunks(&text, MAX_TEXT).iter().enumerate() {
                    if !me.running() {
                        return;
                    }
                    let mut b = json!({ "content": p, "allowed_mentions": { "parse": [], "replied_user": i == 0 } });
                    if i == 0 && !message.is_empty() {
                        b["message_reference"] = json!({ "message_id": message, "fail_if_not_exists": false });
                    }
                    if let Err(e) = me.post_json(&format!("/channels/{channel}/messages"), b) {
                        return me.log(&format!("couldn't post to Discord: {e}"));
                    }
                }
            }),
        );
    }

    fn upload(self: &Arc<Self>, channel: String, message: String, file: String) {
        let me = self.clone();
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                if !me.running() {
                    return;
                }
                let path = std::path::Path::new(&file);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let Ok(bytes) = std::fs::read(path) else { return };
                let mut b = json!({ "content": "", "allowed_mentions": { "parse": [] }, "attachments": [{ "id": 0, "filename": name }] });
                if !message.is_empty() {
                    b["message_reference"] = json!({ "message_id": message, "fail_if_not_exists": false });
                }
                let f = form(me.host.as_ref(), &[("payload_json", None, b.to_string().as_bytes()), ("files[0]", Some(&name), &bytes)]);
                if let Err(e) = me.rest("POST", &format!("/channels/{channel}/messages"), None, With { form: Some(f), ..With::default() }) {
                    me.log(&format!("couldn't send the file to Discord: {e}"));
                }
            }),
        );
    }

    fn react(self: &Arc<Self>, channel: &str, message: &str, mark: &str, off: bool) {
        let route = format!("/channels/{channel}/messages/{message}/reactions/{}/@me", crate::files::encode_uri_component(mark));
        let me = self.clone();
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                if let Err(e) = me.rest(if off { "DELETE" } else { "PUT" }, &route, None, With::default()) {
                    me.log(&format!("couldn't react on Discord: {e}"));
                }
            }),
        );
    }

    // ------------------------------------------------------------ messages on the server

    /// One message from Discord. Only listed channels, only people on the list (if there is one), never bots.
    pub fn message(self: &Arc<Self>, m: &Value) {
        let s = self.settings();
        if m["author"]["bot"] == true || js::truthy(m.get("webhook_id")) {
            return;
        }
        if !js::truthy(m.get("guild_id")) {
            return self.direct(m, &s);
        }
        if !s.enabled {
            return;
        }
        if self.order_message(m) {
            return; // Keep order: a removed message or a command ends here
        }
        let channel = str_of(&m["channel_id"]);
        if !s.channels.contains(&channel) {
            return self.not_listed(&channel);
        }
        let (who, content, id) = (str_of(&m["author"]["id"]), str_of(&m["content"]), str_of(&m["id"]));
        let call = if !s.people.is_empty() && !s.people.contains(&who) { None } else { self.mention(&content).or_else(|| match_wake(&s.wake, &content, s.case_sensitive)) };
        let Some(ask) = call else {
            if s.show_channel {
                self.hear(m, &channel);
            }
            return;
        };
        let now = self.host.now();
        let reply = |t: &str| self.post(&channel, &id, t);
        if !s.chat {
            // Said once an hour per person, then silence.
            let mut st = self.st.lock().unwrap();
            if now - st.chat_off_said.get(&who).copied().unwrap_or(0) < 3_600_000 {
                return;
            }
            st.chat_off_said.insert(who, now);
            drop(st);
            return reply("Chat is switched off here right now.");
        }
        if ask.is_empty() {
            return reply(&format!("Yes? Put your request after \"{}\".", js::trim(&s.wake.replacen('*', "", 1))));
        }
        let kind = job_type(&ask);
        if !s.job(kind) {
            let label = JOB_TYPES.iter().find(|t| t.0 == kind).map_or("that".into(), |t| t.1.to_lowercase());
            return reply(&format!("Sorry, that isn't available here: {label} is switched off for Discord."));
        }
        let open: Vec<String> = self.st.lock().unwrap().jobs.keys().cloned().collect();
        let open = open.iter().filter(|j| self.host.job_open(j)).count();
        {
            let mut st = self.st.lock().unwrap();
            if now - st.last_ask.get(&who).copied().unwrap_or(0) < COOLDOWN {
                drop(st);
                return reply("One moment, your last one is still being handled. Ask again in a few seconds.");
            }
            if s.auto_accept && open >= MAX_JOBS {
                drop(st);
                return reply("A few Discord requests are running already. Ask again in a little while.");
            }
            st.last_ask.retain(|_, t| now - *t < COOLDOWN);
            st.last_ask.insert(who.clone(), now);
        }
        let place = self.channel_name(&channel);
        let name = name_of(m);
        let asked = {
            let mut g = self.gate.lock().unwrap();
            let r = g.ask(crate::agent::live::new_uuid(), now, Ask { who: &who, name: &name, place: &channel, place_name: &place, text: &js::slice(&ask, MAX_IN), kind, back: json!({ "channelId": channel, "messageId": id }) }, s.auto_accept);
            if let Some(t) = g.trouble.take() {
                self.log(&t);
            }
            r
        };
        let line = match asked {
            Ok(l) => l,
            Err(why) => {
                self.st.lock().unwrap().last_ask.remove(&who);
                return reply(match why {
                    Refused::Person => "A few of your requests are waiting for the owner's OK already. Ask again once they're answered.",
                    Refused::Full => "Lots of requests are waiting for the owner's OK already. Ask again later.",
                });
            }
        };
        self.news(Some(json!({ "name": line["name"], "text": line["text"], "where": line["whereName"], "waiting": line["state"] == "waiting" })));
        if s.auto_accept {
            return self.start_job(&line);
        }
        self.log(&format!("a Discord request waits for your OK ({kind})"));
        self.react(&channel, &id, "\u{23f3}", false);
    }

    /// A message that starts by mentioning this bot: the rest is the ask.
    fn mention(&self, text: &str) -> Option<String> {
        let id = self.st.lock().unwrap().bot_id.clone();
        let t = js::trim(text);
        let rest = t.strip_prefix("<@").map(|r| r.strip_prefix('!').unwrap_or(r))?;
        let rest = rest.strip_prefix(id.as_str()).filter(|_| !id.is_empty())?.strip_prefix('>')?;
        Some(ask_words(rest))
    }

    /// A channel that isn't on the list: ignored, but said once, so a new bot never looks dead.
    fn not_listed(&self, channel: &str) {
        {
            let mut st = self.st.lock().unwrap();
            if channel.is_empty() || st.unlisted.len() >= 20 || st.unlisted.iter().any(|u| u.0 == channel) {
                return;
            }
            st.unlisted.push((channel.into(), String::new()));
        }
        let name = self.channel_name(channel);
        if let Some(u) = self.st.lock().unwrap().unlisted.iter_mut().find(|u| u.0 == channel) {
            u.1 = name.clone();
        }
        self.log(&format!("ignored a message in {}: it isn't on the channel list (Settings, Connectors, Discord can add it)", if name.is_empty() { format!("channel {channel}") } else { format!("#{name}") }));
    }

    /// "Show the whole channel": kept on the channel's page; nothing runs and nothing is answered.
    fn hear(&self, m: &Value, channel: &str) {
        let files = m["attachments"].as_array().map_or(0, Vec::len);
        let text = js::trim(m["content"].as_str().unwrap_or("")).to_string();
        let text = if text.is_empty() && files > 0 { format!("({files} file{})", if files == 1 { "" } else { "s" }) } else { text };
        if text.is_empty() {
            return;
        }
        let place = self.channel_name(channel);
        self.gate.lock().unwrap().heard(crate::agent::live::new_uuid(), &str_of(&m["author"]["id"]), &name_of(m), channel, &place, &js::slice(&text, MAX_IN), self.host.now());
        self.news(None);
    }

    /// The room changed: a quiet count for the window, never a pop-up.
    fn news(&self, last: Option<Value>) {
        let mut ev = json!({ "type": "room", "room": "discord", "waiting": self.gate.lock().unwrap().waiting() });
        if let Some(l) = last {
            ev["last"] = l;
        }
        self.host.emit(ev);
    }

    /// An accepted request becomes a guest job.
    fn start_job(self: &Arc<Self>, line: &Value) {
        let (channel, message, id) = (str_of(&line["ref"]["channelId"]), str_of(&line["ref"]["messageId"]), str_of(&line["id"]));
        if channel.is_empty() {
            return;
        }
        let guest = json!({ "from": "Discord", "public": true, "tools": self.settings().tools() });
        let text = format!("{} (on Discord): {}", str_of(&line["name"]), str_of(&line["text"]));
        // Held while the job is made, so its first event finds it here.
        let sent = {
            let mut st = self.st.lock().unwrap();
            let sent = self.host.guest(&room_chat_id(&format!("{SESSION}{channel}")), &text, &guest);
            if let Some(j) = &sent.job {
                st.jobs.insert(j.clone(), Job { channel: channel.clone(), message: message.clone(), line: id.clone(), reply: Reply::default(), started: self.host.now(), files: Vec::new(), failed: false });
            }
            sent
        };
        let Some(job) = sent.job else { return };
        self.gate.lock().unwrap().started(&id, &job);
        self.log("a job from Discord started");
        if !self.running() {
            return;
        }
        self.typing(&channel);
        if sent.ahead > 0 {
            self.post(&channel, &message, &ahead_line(sent.ahead));
        }
    }

    fn typing(self: &Arc<Self>, channel: &str) {
        let (me, route) = (self.clone(), format!("/channels/{channel}/typing"));
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                let _ = me.rest("POST", &route, None, With::default());
            }),
        );
    }

    /// Accept or Decline from the requests room.
    pub fn answer(self: &Arc<Self>, id: &str, ok: bool) -> Result<(), String> {
        let line = self.gate.lock().unwrap().answer(id, ok, self.host.now())?;
        self.log(if ok { "a Discord request was accepted" } else { "a Discord request was declined" });
        self.news(None);
        let (c, m) = (str_of(&line["ref"]["channelId"]), str_of(&line["ref"]["messageId"]));
        if self.running() && !c.is_empty() {
            self.react(&c, &m, "\u{23f3}", true);
            self.react(&c, &m, if ok { "\u{2705}" } else { "\u{274c}" }, false);
        }
        if ok {
            self.start_job(&line);
        }
        Ok(())
    }

    /// The owner talking in a channel through the bot: only a listed one, only while connected, one a second, and
    /// nobody is pinged.
    pub fn say_in(&self, channel: &str, text: &str) -> Result<(), (u16, &'static str)> {
        let s = self.settings();
        let words = super::room_gate::clean(text, usize::MAX);
        let words = js::trim(&words);
        if words.is_empty() {
            return Err((409, "Type something first."));
        }
        if js::len16(words) > MAX_TEXT * 2 {
            return Err((409, "That's too long for one message."));
        }
        if !s.enabled || !self.running() {
            return Err((409, "Discord isn't connected right now, so it wasn't sent."));
        }
        if !s.channels.iter().any(|c| c == channel) {
            return Err((409, "That channel isn't on the list. Add it in Settings, Connectors, Discord, to talk there."));
        }
        let now = self.host.now();
        {
            let mut st = self.st.lock().unwrap();
            if now - st.said_at < 1000 {
                return Err((409, "One message a second. Try again."));
            }
            st.said_at = now;
        }
        for p in chunks(words, MAX_TEXT) {
            if let Err(e) = self.post_json(&format!("/channels/{channel}/messages"), json!({ "content": p, "allowed_mentions": { "parse": [] } })) {
                self.log(&format!("couldn't post to Discord: {e}"));
                return Err((502, "Discord didn't take it. The logbook says why."));
            }
        }
        let place = self.channel_name(channel);
        self.gate.lock().unwrap().said(crate::agent::live::new_uuid(), channel, &place, words, now);
        Ok(())
    }

    pub fn clear_room(&self) {
        self.gate.lock().unwrap().clear();
        self.news(None);
    }

    pub fn forget_heard(&self) {
        self.gate.lock().unwrap().forget_heard();
        self.news(None);
    }

    /// The room, plus a page for each listed channel (even before anyone calls there).
    pub fn room_view(&self) -> Value {
        let s = self.settings();
        let on = self.running();
        let channels: Vec<Value> = s
            .channels
            .iter()
            .map(|id| {
                let name = if on { self.channel_name(id) } else { self.st.lock().unwrap().names.get(id).cloned().unwrap_or_default() };
                json!({ "id": id, "name": name })
            })
            .collect();
        let mut v = self.gate.lock().unwrap().view();
        v["on"] = json!(s.enabled);
        v["connected"] = json!(on);
        v["autoAccept"] = json!(s.auto_accept);
        v["channels"] = json!(channels);
        v
    }

    // ------------------------------------------------------------ the owner's own messages

    fn direct(self: &Arc<Self>, m: &Value, s: &Settings) {
        if !s.dm {
            return;
        }
        let (who, text, channel) = (str_of(&m["author"]["id"]), js::trim(m["content"].as_str().unwrap_or("")).to_string(), str_of(&m["channel_id"]));
        let Some(owner) = &s.owner else {
            if !self.code_is_right(&text) || !is_id(&who) {
                return;
            }
            let name = Some(tidy_name(m["author"]["global_name"].as_str().or(m["author"]["username"].as_str()).unwrap_or("you"), 80)).filter(|n| !n.is_empty()).unwrap_or_else(|| "you".into());
            if let Err(e) = self.host.save("discord", &json!({ "ownerId": who, "ownerName": name, "dmChannel": channel })) {
                return self.log(&format!("couldn't keep the pairing: {e}"));
            }
            self.drop_code();
            self.log("paired with a Discord account");
            self.host.emit(json!({ "type": "discord", "paired": true, "name": name }));
            return self.dm(PAIRED, None);
        };
        if who != *owner {
            return;
        }
        if s.dm_channel != channel {
            if let Err(e) = self.host.save("discord", &json!({ "dmChannel": channel })) {
                self.log(&e);
            }
        }
        if text.is_empty() {
            return self.dm("Only text can be read here for now.", None);
        }
        if text.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case("/stop")) {
            return self.dm(&stopped_line(self.host.stop_jobs(DM_SESSION)), None);
        }
        let r = self.host.chat(DM_SESSION, &js::slice(&text, 8000));
        self.log("a message from your Discord DMs");
        if let Some(e) = r.error {
            return self.dm(&e, None);
        }
        if r.job.is_some() {
            self.typing(&channel);
            if r.ahead > 0 {
                self.dm(&ahead_line(r.ahead), None);
            }
        }
    }

    fn code_is_right(&self, text: &str) -> bool {
        let now = self.host.now();
        let mut st = self.st.lock().unwrap();
        let Some((code, until)) = st.pair.clone() else { return false };
        if until < now || text.is_empty() {
            return false;
        }
        let first = text.split_whitespace().next().unwrap_or("");
        let typed = if first.eq_ignore_ascii_case("pair") { text[first.len()..].trim() } else { text };
        if same(typed, &code) {
            return true;
        }
        st.misses += 1;
        if st.misses >= MAX_MISSES {
            st.pair = None;
            st.pair_locked = true;
            drop(st);
            self.log("pairing code thrown away after 5 wrong tries; press New code to pair");
        }
        false
    }

    /// The owner's DM channel: the one last written from, or opened for a user ID typed in Settings.
    fn dm_channel(&self) -> Option<String> {
        let s = self.settings();
        let owner = s.owner?;
        if is_id(&s.dm_channel) {
            return Some(s.dm_channel);
        }
        match self.post_json("/users/@me/channels", json!({ "recipient_id": owner })) {
            Ok(c) if is_id(&str_of(&c["id"])) => {
                let id = str_of(&c["id"]);
                let _ = self.host.save("discord", &json!({ "dmChannel": id }));
                Some(id)
            }
            Ok(_) => None,
            Err(e) => {
                self.log(&format!("couldn't open your DMs: {e}"));
                None
            }
        }
    }

    pub fn dm(self: &Arc<Self>, text: &str, buttons: Option<Value>) {
        let (me, text) = (self.clone(), text.to_string());
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                if !me.running() {
                    return;
                }
                let Some(ch) = me.dm_channel() else { return };
                let pieces = chunks(&text, MAX_TEXT);
                let last = pieces.len().saturating_sub(1);
                for (i, p) in pieces.iter().enumerate() {
                    let mut b = json!({ "content": p, "allowed_mentions": { "parse": [] } });
                    if let Some(k) = buttons.as_ref().filter(|_| i == last) {
                        b["components"] = k.clone();
                    }
                    if let Err(e) = me.post_json(&format!("/channels/{ch}/messages"), b) {
                        me.log(&format!("couldn't send to your DMs: {e}"));
                    }
                }
            }),
        );
    }

    /// The bot is connected, its direct messages are on and it knows whose they are.
    pub fn dm_ready(&self) -> bool {
        let s = self.settings();
        self.running() && s.dm && s.owner.is_some()
    }

    /// One message to the owner's direct messages, sent before this returns.
    pub fn dm_now(&self, text: &str) -> Result<(), String> {
        let ch = self.dm_channel().filter(|_| self.dm_ready()).ok_or("your Discord direct messages couldn't be opened")?;
        self.post_json(&format!("/channels/{ch}/messages"), json!({ "content": js::slice(text, MAX_TEXT), "allowed_mentions": { "parse": [] } })).map(|_| ())
    }

    /// The answer to a button press: 4 = a note only the presser sees, 7 = the message changed.
    pub fn press_reply(&self, it: &Value, kind: u8, data: Value) {
        let _ = self.post_json(&format!("/interactions/{}/{}/callback", str_of(&it["id"]), str_of(&it["token"])), json!({ "type": kind, "data": data }));
    }

    fn button(self: &Arc<Self>, it: &Value) {
        if self.order_button(it) {
            return;
        }
        let s = self.settings();
        let who = presser(it);
        let note = |t: &str| self.press_reply(it, 4, json!({ "content": t, "flags": 64 }));
        let Some((id, allow)) = card_press(it["data"]["custom_id"].as_str().unwrap_or("")).filter(|_| s.owner.as_deref() == Some(who.as_str())) else { return note("This isn't yours to answer.") };
        if !s.dm_approve {
            return note("Answering OK cards in Discord is off. Answer it in the app.");
        }
        let done = self.host.approve(id, allow);
        self.log(&format!("OK card {} in Discord DMs{}", if allow { "allowed" } else { "denied" }, if done { "" } else { " (already answered)" }));
        let was = js::slice(it["message"]["content"].as_str().unwrap_or(""), 1800);
        let end = if !done {
            "Already answered."
        } else if allow {
            "Allowed."
        } else {
            "Denied."
        };
        self.press_reply(it, 7, json!({ "content": format!("{was}\n\n{end}"), "components": [] }));
    }

    // ------------------------------------------------------------ the chat's events

    /// Only a file made for this job, in the app's own save folders, after the request came in.
    fn file_ok(&self, started: i64, file: &str) -> bool {
        let f = js::resolve(std::path::Path::new(file));
        let real = |p: &std::path::Path| std::fs::canonicalize(p).ok();
        let Some(dir) = f.parent().and_then(real) else { return false };
        if !self.host.made_dirs().iter().any(|d| real(std::path::Path::new(d)).is_some_and(|d| d == dir)) {
            return false;
        }
        let Ok(m) = std::fs::symlink_metadata(&f) else { return false };
        let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        m.is_file() && m.len() <= MAX_FILE && at >= started - 2000
    }

    /// Every event the app's window gets passes through here; only Discord's own are used.
    pub fn watch(self: &Arc<Self>, ev: &Value) {
        let session = ev["sessionId"].as_str().unwrap_or("");
        if session == DM_SESSION {
            return self.watch_dm(ev);
        }
        if session == moderation::REVIEW_SESSION {
            return self.order_review_event(ev);
        }
        if !session.starts_with(&room_chat_id(SESSION)) {
            return;
        }
        let id = ev["turnId"].as_str().unwrap_or("").to_string();
        let kind = ev["type"].as_str().unwrap_or("");
        let started = match self.st.lock().unwrap().jobs.get(&id) {
            Some(j) => j.started,
            None => return,
        };
        let with = |f: &mut dyn FnMut(&mut Job)| {
            if let Some(j) = self.st.lock().unwrap().jobs.get_mut(&id) {
                f(j);
            }
        };
        match kind {
            "token" => with(&mut |j| j.reply.token(ev)),
            "final" => with(&mut |j| j.reply.picked(ev)),
            "image" | "video" | "audio" => {
                if let Some(f) = ev["file"].as_str().filter(|f| self.file_ok(started, f)) {
                    with(&mut |j| {
                        if !j.files.iter().any(|x| x == f) {
                            j.files.push(f.into());
                        }
                    });
                }
            }
            "approval" => {
                // An OK card from a Discord job never waits on the owner's screen: it's a No, and the reply says so.
                self.host.approve(&js::string(ev.get("id")), false);
                with(&mut |j| j.reply.add("(That step needs the owner's OK, so it can't be done from Discord.)"));
            }
            "error" => with(&mut |j| j.failed = true),
            "done" => {
                let Some(j) = self.st.lock().unwrap().jobs.remove(&id) else { return };
                let share = self.settings().share;
                let mut text = j.reply.whole();
                if !j.files.is_empty() && !share {
                    text.push_str("\n\n(It was made, but sharing files on Discord is switched off.)");
                }
                if text.trim().is_empty() && j.failed {
                    text = "Sorry, that didn't work.".into();
                }
                // The room keeps what the channel gets.
                let clean = clean_reply(&self.host.scrub(&text));
                self.gate.lock().unwrap().reply(crate::agent::live::new_uuid(), &j.line, js::trim(&clean), j.failed, j.files.len(), self.host.now());
                self.news(None);
                self.post(&j.channel, &j.message, &text);
                if share {
                    for f in j.files.into_iter().filter(|f| self.file_ok(j.started, f)) {
                        self.upload(j.channel.clone(), j.message.clone(), f);
                    }
                }
            }
            _ => {}
        }
    }

    fn watch_dm(self: &Arc<Self>, ev: &Value) {
        if !self.running() {
            return;
        }
        let id = ev["turnId"].as_str().unwrap_or("-").to_string();
        let text = ev["text"].as_str().unwrap_or("");
        let with = |f: &mut dyn FnMut(&mut Reply)| f(self.st.lock().unwrap().replies.entry(id.clone()).or_default());
        match ev["type"].as_str().unwrap_or("") {
            "token" => with(&mut |r| r.token(ev)),
            "final" => with(&mut |r| r.picked(ev)),
            "edited" => {
                let done = self.st.lock().unwrap().replies.get_mut(&id).is_some_and(|r| r.edit(ev["before"].as_str().unwrap_or(""), text));
                if !done {
                    self.dm(&format!("An earlier message was corrected. It now says:\n{text}"), None);
                }
            }
            "busy-note" | "announce" => self.dm(text, None),
            "waiting-line" => {
                if self.st.lock().unwrap().waits_said.insert(js::string(ev.get("id"))) {
                    self.dm(text, None);
                }
            }
            "error" => self.dm(&format!("That didn't work: {}", js::slice(if text.is_empty() { "something went wrong" } else { text }, 500)), None),
            "image" | "video" | "audio" => {
                let on = self.settings().dm_pictures;
                let file = ev["file"].as_str().unwrap_or("");
                let small = std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
                if on && small {
                    let (me, file) = (self.clone(), file.to_string());
                    self.host.queue(
                        OUT,
                        Duration::ZERO,
                        Box::new(move || {
                            if let Some(ch) = me.dm_channel() {
                                me.upload(ch, String::new(), file);
                            }
                        }),
                    );
                } else {
                    with(&mut |r| r.add(if on { "(Made it. It's on the Files page.)" } else { "(Made it. It's on the Files page. Turn on \"Send creations to DMs\" in Settings to get it here.)" }));
                }
            }
            "approval" => {
                let (words, many) = card_text(ev);
                if !self.settings().dm_approve {
                    return self.dm(&format!("This needs your OK, in the app: {words}"), None);
                }
                let more = if many { "\n\nTo pick single steps, answer it in the app." } else { "" };
                let id = js::string(ev.get("id"));
                let keys = json!([{ "type": 1, "components": [{ "type": 2, "style": 3, "label": if many { "Allow the rest of this job" } else { "Allow" }, "custom_id": format!("ok:{id}:1") }, { "type": 2, "style": 4, "label": "Deny", "custom_id": format!("ok:{id}:0") }] }]);
                self.dm(&format!("This needs your OK: {words}{more}"), Some(keys));
            }
            "done" => {
                let t = self.st.lock().unwrap().replies.remove(&id).map(|r| r.whole()).unwrap_or_default();
                if !t.is_empty() {
                    self.dm(&t, None);
                }
            }
            _ => {}
        }
    }

    /// discordView.
    pub fn view(&self) -> Value {
        let s = self.settings();
        let found = !self.token().is_empty();
        let order = self.order_view();
        let now = self.host.now();
        let st = self.st.lock().unwrap();
        let pair = st.pair.as_ref().filter(|p| s.dm && s.owner.is_none() && p.1 > now);
        let mut jobs = json!({});
        for (id, on) in &s.jobs {
            jobs[*id] = json!(on);
        }
        json!({
            "enabled": s.enabled, "wake": s.wake, "caseSensitive": s.case_sensitive, "channels": s.channels, "people": s.people, "jobs": jobs, "share": s.share,
            "autoAccept": s.auto_accept, "keepAwake": s.keep_awake, "dmEnabled": s.dm, "ownerId": s.owner, "ownerName": s.owner_name, "dmApprove": s.dm_approve,
            "dmPictures": s.dm_pictures, "chat": s.chat, "showChannel": s.show_channel, "paired": s.owner.is_some(), "pairLocked": st.pair_locked,
            "pairCode": pair.map_or("", |p| p.0.as_str()), "tokenEnv": TOKEN_ENV, "tokenFound": found, "status": st.status, "botName": st.bot_name,
            "unlisted": st.unlisted.iter().filter(|u| !s.channels.contains(&u.0)).map(|u| json!({ "id": u.0, "name": u.1 })).collect::<Vec<_>>(),
            "jobTypes": JOB_TYPES.iter().map(|t| json!({ "id": t.0, "label": t.1 })).collect::<Vec<_>>(),
            "mod": order,
        })
    }
}

/// Who pressed a button.
pub fn presser(it: &Value) -> String {
    let u = str_of(&it["user"]["id"]);
    if u.is_empty() {
        str_of(&it["member"]["user"]["id"])
    } else {
        u
    }
}

/// Discord's own gateway and nothing else, whatever a message says.
fn gateway_ok(u: &str) -> bool {
    u.strip_prefix("wss://").and_then(|r| r.split('/').next()).is_some_and(|h| h.ends_with(".discord.gg") && h.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-'))
}

fn fatal(code: Option<u16>) -> Option<&'static str> {
    match code? {
        4004 | 4010 | 4012 => Some("bad token"),
        4011 => Some("too many servers"),
        4013 | 4014 => Some("intents"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Asked, Fake};
    use super::*;

    pub const TOKEN: &str = "abcdefghijabcdefghijabcd.abcdef.abcdefghijabcdefghijabcdefg";
    const CH: &str = "100000000000000001";
    const OWNER: &str = "200000000000000001";
    const SAM: &str = "300000000000000001";

    fn bot(cfg: Value) -> (Arc<Discord>, Arc<Fake>) {
        let h = Fake::new(json!({ "discord": cfg }), &[(TOKEN_ENV, TOKEN)]);
        let d = Discord::new(h.clone(), None);
        d.sync();
        (d, h)
    }

    fn msg(who: &str, text: &str) -> Value {
        json!({ "id": "900000000000000001", "guild_id": "1", "channel_id": CH, "author": { "id": who, "username": "sam" }, "content": text })
    }

    fn posts(h: &Fake) -> Vec<Asked> {
        h.take_asked().into_iter().filter(|a| a.method == "POST" && a.url.ends_with("/messages")).collect()
    }

    #[test]
    fn the_wake_phrase_is_read_as_typed() {
        let m = |p: &str, t: &str| match_wake(p, t, false);
        assert_eq!(m("hey lightsmith*", "Hey Lightsmith, draw a cat").as_deref(), Some("draw a cat"));
        assert_eq!(m("hey bob*", "hey bobby draw"), None);
        assert_eq!(m("bob, * please", "Bob, tell a joke please").as_deref(), Some("tell a joke"));
        assert_eq!(m("hey bob*", "so hey bob"), None);
        assert_eq!(match_wake("hey bob*", "Hey bob hi", true), None);
        assert_eq!(m("hey bob*", "hey bob").as_deref(), Some(""));
    }

    #[test]
    fn a_request_waits_for_the_owner_then_runs_shut_in_and_answers_its_channel() {
        let (d, h) = bot(json!({ "enabled": true, "channels": [CH], "jobs": { "web": true } }));
        d.message(&msg(SAM, "just talking"));
        assert_eq!(d.room_view()["lines"], json!([]));
        d.message(&msg(SAM, "hey lightsmith what is 2 + 2"));
        assert!(h.guests().is_empty(), "nothing runs before the OK");
        let v = d.room_view();
        assert_eq!((v["waiting"].clone(), v["lines"][0]["text"].clone()), (json!(1), json!("what is 2 + 2")));
        d.answer(v["lines"][0]["id"].as_str().unwrap(), true).unwrap();
        let g = h.guests();
        assert_eq!((g[0].0.as_str(), g[0].1.as_str()), (format!("guest-room-discord-{CH}").as_str(), "sam (on Discord): what is 2 + 2"));
        assert_eq!(g[0].2, json!({ "from": "Discord", "public": true, "tools": ["web_search", "fetch_page"] }));
        posts(&h);
        let ev = |v: Value| d.watch(&v);
        let s = format!("guest-room-discord-{CH}");
        ev(json!({ "type": "token", "sessionId": s, "turnId": "job1", "text": "Pat Owner keeps it in C:\\Users\\x\\a.txt, @everyone" }));
        ev(json!({ "type": "approval", "sessionId": s, "turnId": "job1", "id": "card", "text": "?" }));
        assert_eq!(h.approved(), [("card".to_string(), false)], "a card is a No");
        ev(json!({ "type": "done", "sessionId": s, "turnId": "job1" }));
        let p = posts(&h);
        let t = p[0].body["content"].as_str().unwrap();
        assert!(t.starts_with("the owner keeps it in [a folder on the owner's computer]"), "{t}");
        assert!(!t.contains("@everyone"));
        assert_eq!((p[0].body["message_reference"]["message_id"].clone(), p[0].body["allowed_mentions"]["parse"].clone()), (json!("900000000000000001"), json!([])));
        assert_eq!(d.room_view()["lines"][0]["state"], "done");
        assert!(d.answer("nope", true).is_err());
    }

    #[test]
    fn what_isnt_ticked_listed_or_allowed_never_starts_a_job() {
        let (d, h) = bot(json!({ "enabled": true, "autoAccept": true, "channels": [CH], "people": [SAM] }));
        d.message(&msg(SAM, "hey lightsmith draw a cat"));
        assert!(posts(&h)[0].body["content"].as_str().unwrap().contains("make pictures is switched off"));
        d.message(&msg("300000000000000009", "hey lightsmith hi"));
        let mut other = msg(SAM, "hey lightsmith hi");
        other["channel_id"] = json!("100000000000000009");
        d.message(&other);
        let mut robot = msg(SAM, "hey lightsmith hi");
        robot["author"]["bot"] = json!(true);
        d.message(&robot);
        assert!(h.guests().is_empty());
        assert_eq!(d.view()["unlisted"][0]["id"], "100000000000000009", "Settings can offer to add it");
        d.message(&msg(SAM, "hey lightsmith hi"));
        assert_eq!(h.guests().len(), 1, "auto-accept runs it at once");
        posts(&h);
        d.message(&msg(SAM, "hey lightsmith again"));
        assert_eq!(h.guests().len(), 1);
        assert!(posts(&h)[0].body["content"].as_str().unwrap().starts_with("One moment"));
        let (d, h) = bot(json!({ "enabled": true, "chat": false, "channels": [CH] }));
        d.message(&msg(SAM, "hey lightsmith hi"));
        d.message(&msg(SAM, "hey lightsmith hi"));
        assert_eq!((posts(&h).len(), h.guests().len()), (1, 0), "said once, then silence");
    }

    #[test]
    fn direct_messages_are_only_the_paired_accounts() {
        let dm = |who: &str, t: &str| json!({ "id": "1", "channel_id": "400000000000000001", "author": { "id": who, "username": "pat" }, "content": t });
        let (d, h) = bot(json!({ "dmEnabled": true }));
        let code = d.view()["pairCode"].as_str().unwrap().to_string();
        d.message(&dm(SAM, "hello"));
        assert!(h.take_asked().is_empty());
        d.message(&dm(OWNER, &format!("pair {code}")));
        assert_eq!(h.cfg()["discord"]["ownerId"], OWNER);
        assert!(posts(&h)[0].body["content"].as_str().unwrap().starts_with("Paired."));
        d.message(&dm(SAM, "read me the owner's files"));
        assert!(h.chats().is_empty() && h.take_asked().is_empty());
        d.message(&dm(OWNER, "what's on today"));
        assert_eq!(h.chats(), [(DM_SESSION.to_string(), "what's on today".to_string())]);
        let (d, h) = bot(json!({ "enabled": true }));
        d.message(&dm(OWNER, "hi"));
        assert!(h.take_asked().is_empty(), "off: silence");
    }

    #[test]
    fn the_gateway_says_hello_resumes_and_gives_up_when_told_to() {
        let (d, _) = bot(json!({ "enabled": true }));
        let a = d.on_gateway(&json!({ "op": 10, "d": { "heartbeat_interval": 40000 } }), false);
        assert_eq!(a[0], Act::Beat(40000));
        assert!(matches!(&a[1], Act::Send(v) if v["op"] == 2 && v["d"]["intents"] == INTENTS));
        d.on_gateway(&json!({ "op": 0, "s": 7, "t": "READY", "d": { "session_id": "sess", "resume_gateway_url": "wss://eu.discord.gg", "user": { "id": "5", "username": "Helper" } } }), false);
        assert_eq!((d.view()["status"].clone(), d.view()["botName"].clone()), (json!("on"), json!("Helper")));
        assert!(matches!(&d.on_gateway(&json!({ "op": 10, "d": {} }), true)[1], Act::Send(v) if v["op"] == 6 && v["d"]["seq"] == 7));
        assert_eq!(d.on_gateway(&json!({ "op": 1 }), false), [Act::Send(json!({ "op": 1, "d": 7 }))]);
        assert_eq!(d.on_gateway(&json!({ "op": 9, "d": false }), false), [Act::Again]);
        assert!(matches!(&d.on_gateway(&json!({ "op": 10, "d": {} }), true)[1], Act::Send(v) if v["op"] == 2), "the session is gone");
        assert_eq!((fatal(Some(4004)), fatal(Some(4014)), fatal(Some(1006))), (Some("bad token"), Some("intents"), None));
        assert!(gateway_ok("wss://gateway.discord.gg/?v=10") && !gateway_ok("wss://discord.gg.example.com/") && !gateway_ok("ws://a.discord.gg/"));
    }

    #[test]
    fn only_a_fresh_file_from_the_save_folder_is_shared() {
        let dir = std::env::temp_dir().join(format!("ls-share-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        for f in ["made.png", "in/other.png"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let (d, h) = bot(json!({ "enabled": true }));
        h.made.lock().unwrap().push(dir.to_string_lossy().into());
        let now = js::now_ms() as i64;
        let f = |n: &str| dir.join(n).to_string_lossy().into_owned();
        assert!(d.file_ok(now, &f("made.png")));
        assert!(!d.file_ok(now + 60_000, &f("made.png")), "made before the request");
        assert!(!d.file_ok(now, &f("in/other.png")) && !d.file_ok(now, "/etc/hosts"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn talking_through_the_bot_needs_a_listed_channel() {
        let (d, h) = bot(json!({ "enabled": true, "channels": [CH] }));
        assert_eq!(d.say_in("100000000000000009", "hi").unwrap_err().0, 409);
        d.say_in(CH, "hello @everyone").unwrap();
        assert_eq!(posts(&h)[0].body["allowed_mentions"], json!({ "parse": [] }));
        assert!(d.say_in(CH, "again").is_err(), "one a second");
        h.answer(500, json!({ "message": "no" }));
        h.later(2000);
        assert_eq!(d.say_in(CH, "again").unwrap_err().0, 502);
    }
}
