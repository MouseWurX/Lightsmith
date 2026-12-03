// lightsmith-brain: Bob's brain program (MouseWurX/Bob, app/src, Node) moved to Rust one route group at a time.
//
// bob-core (core/) stays the front door. A group listed in its --rust option (BOB_CORE_RUST) is answered from here;
// every other request still goes to Node, untouched. A group is ported only with a parity test (tests/parity.rs)
// showing its answers equal Node's on the same home folder. Nothing here is on by default.
//
// Handlers are plain functions of (Brain, Call) -> Reply, with no sockets, so they test without a server and the front
// door stays the only place that speaks HTTP.

pub mod agent;
pub mod brains;
pub mod catalog;
pub mod chats;
pub mod core_config;
pub mod history;
pub mod config;
pub mod hands;
pub mod hash;
pub mod helpers;
pub mod refs;
pub mod safety;
pub mod home;
pub mod host;
pub mod js;
pub mod lab;
pub mod lab_gguf;
pub mod lab_pages;
pub mod lab_view;
pub mod memory;
pub mod models;
pub mod painter;
pub mod outside;
pub mod place;
pub mod releases;
pub mod settings;
pub mod setup;
pub mod speed;
pub mod voice;
pub mod engine;
pub mod status;

use serde_json::Value;

pub use config::Machine;
pub use home::Home;

/// One request, already read: what a handler may look at.
#[derive(Debug, Clone, Default)]
pub struct Call {
    pub method: String,
    /// The path only, no query (for example "/api/history").
    pub path: String,
    /// The query's pairs, decoded, in order.
    pub query: Vec<(String, String)>,
    /// The JSON body of a POST, if it had one that parsed.
    pub body: Option<Value>,
    /// Whether the request came from this computer's own address (Node's isLocal).
    pub local: bool,
}

impl Call {
    pub fn get(path: &str) -> Self {
        let (p, q) = path.split_once('?').unwrap_or((path, ""));
        Call { method: "GET".into(), path: p.into(), query: parse_query(q), body: None, local: true }
    }
    pub fn post(path: &str, body: Value) -> Self {
        Call { method: "POST".into(), path: path.into(), query: vec![], body: Some(body), local: true }
    }
    /// The first value for `key`, like URLSearchParams.get.
    pub fn q(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// A JSON answer: Node's send(res, status, body).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

impl Reply {
    pub fn ok(body: Value) -> Self {
        Reply { status: 200, body }
    }
    pub fn err(status: u16, msg: &str) -> Self {
        Reply { status, body: serde_json::json!({ "error": msg }) }
    }
}

/// The brain's state shared by every handler. Today: where the home folder is. It grows as groups move over.
pub struct Brain {
    pub home: Home,
    /// The computer Bob runs on (system, user, environment keys). Tests pass a made-up one.
    pub machine: Machine,
    /// Bob's own engine (Lamplight): what runs, and how it is started (engine/). Holds nothing until the cut-over.
    pub engine: engine::Engines,
    /// Programs and web pages some routes ask (nvidia-smi, GitHub's releases). Tests pass a fake.
    pub outside: std::sync::Arc<dyn outside::Outside>,
    /// The chat desk (group "agent": the queue, the loop, the cards), made on first use.
    pub agent: std::sync::Arc<std::sync::OnceLock<agent::live::Desk>>,
    /// An engine already listening on this port that the agent talks to instead of starting Lamplight itself
    /// (bob-core --agent-engine; off by default).
    pub agent_engine: Option<u16>,
}

impl Brain {
    pub fn new(home: Home) -> Self {
        Brain { home, machine: Machine::this_computer(), engine: engine::Engines::default(), outside: std::sync::Arc::new(outside::Real), agent: Default::default(), agent_engine: None }
    }

    /// A brain on a given computer, for tests.
    pub fn with_machine(home: Home, machine: Machine) -> Self {
        Brain { home, machine, engine: engine::Engines::default(), outside: std::sync::Arc::new(outside::Real), agent: Default::default(), agent_engine: None }
    }

    /// The chat desk for this home (group "agent"), made on first use. Its jobs run on the brain's own threads.
    pub fn desk(&self) -> &agent::live::Desk {
        self.agent.get_or_init(|| agent::live::Desk::for_brain(self))
    }

    /// Bob's settings as Node holds them in memory (cfg): src/config.js loadConfig ported in config.rs, with
    /// inn/bob/settings.json checked, given its new defaults and merged over config.json. Read fresh on every call,
    /// since Node may save a change at any moment. Nothing is written; secrets are left out.
    pub fn cfg(&self) -> Value {
        config::load(&self.home, &self.machine)
    }

    /// Whether Rust may answer now. While a passcode lock or people's profiles are set up, Node's door (its lock
    /// page, 401s, and each person's own chats) decides, so every request goes to Node. Read fresh each time, since
    /// Node may change either. settings.json wins over config.json, as mergeSettings does.
    pub fn may_answer(&self) -> bool {
        let cfg = self.cfg();
        let pick = |k: &str| cfg.get(k).cloned().unwrap_or_default();
        let lock = pick("lock");
        let locked = lock.get("enabled") == Some(&Value::Bool(true)) && lock.get("wrapped").is_some_and(|w| !w.is_null() && w != &Value::Bool(false) && w != "");
        let people = pick("profiles").get("list").and_then(Value::as_array).is_some_and(|l| !l.is_empty());
        !locked && !people
    }
}

pub type Handler = fn(&Brain, &Call) -> Reply;

/// One row of the brain's route table.
pub struct Route {
    /// The group a person switches on as a whole (--rust history,chats).
    pub group: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub handle: Handler,
}

/// Every route ported so far. Groups are added by the slices (see PORT.md).
pub const ROUTES: &[Route] = &[
    Route { group: "config", method: "GET", path: "/api/core/config", handle: core_config::get },
    Route { group: "config", method: "POST", path: "/api/core/config", handle: core_config::post },
    Route { group: "history", method: "GET", path: "/api/history", handle: history::get_history },
    Route { group: "chats", method: "GET", path: "/api/chats", handle: chats::get_chats },
    Route { group: "chats", method: "GET", path: "/api/topics", handle: chats::get_topics },
    Route { group: "chats", method: "GET", path: "/api/topics/messages", handle: chats::get_topic_messages },
    Route { group: "chats", method: "GET", path: "/api/search", handle: chats::get_search },
    Route { group: "chats", method: "GET", path: "/api/pins", handle: chats::get_pins },
    Route { group: "settings", method: "GET", path: "/api/settings", handle: settings::handle },
    Route { group: "status", method: "GET", path: "/api/status", handle: status::status },
    Route { group: "status", method: "GET", path: "/api/brain", handle: status::brain },
    Route { group: "models", method: "GET", path: "/api/models", handle: models::get_models },
    Route { group: "models", method: "GET", path: "/api/roles", handle: models::get_roles },
    Route { group: "models", method: "GET", path: "/api/hardware", handle: models::get_hardware },
    Route { group: "models", method: "GET", path: "/api/models/caps", handle: models::get_caps },
    Route { group: "models", method: "GET", path: "/api/idle", handle: models::get_idle },
    Route { group: "models", method: "GET", path: "/api/presets", handle: brains::presets },
    Route { group: "models", method: "GET", path: "/api/cloud", handle: brains::cloud },
    Route { group: "catalog", method: "GET", path: "/api/catalog/latest", handle: catalog::latest },
    Route { group: "setup", method: "GET", path: "/api/engines/check", handle: setup::engines_check },
    Route { group: "setup", method: "GET", path: "/api/capabilities", handle: setup::get_capabilities },
    Route { group: "place", method: "GET", path: "/api/brain-place", handle: place::brain_place },
    Route { group: "place", method: "GET", path: "/api/guppi-cal", handle: place::guppi_cal },
    Route { group: "ctx", method: "GET", path: "/api/brain-ctx", handle: place::brain_ctx },
    Route { group: "speed", method: "GET", path: "/api/speed-test", handle: speed::speed_test },
    Route { group: "speed", method: "GET", path: "/api/pc-check", handle: speed::pc_check },
    Route { group: "speed-log", method: "GET", path: "/api/speed-log", handle: speed::speed_log },
    Route { group: "releases", method: "GET", path: "/api/engines/latest", handle: releases::latest },
    // Voice (voice.rs): Talk with Bob's switches and the voice samples list. They read files only (can switch on now).
    Route { group: "voice", method: "GET", path: "/api/talk", handle: voice::get_talk },
    Route { group: "voice", method: "GET", path: "/api/voice/samples", handle: voice::get_samples },
    // The Lab's reads (lab.rs). "lab" reads files only (can switch on now); "lab-live" also says whether Node's engine
    // has a brain loaded (cut-over: Rust gives Node's answer with none loaded).
    Route { group: "lab", method: "GET", path: "/api/lab/recipes", handle: lab::get_recipes },
    Route { group: "lab", method: "GET", path: "/api/lab/measures", handle: lab::get_measures },
    Route { group: "lab", method: "GET", path: "/api/lab/brain-scores", handle: lab::get_brain_scores },
    Route { group: "lab", method: "GET", path: "/api/lab/runs", handle: lab::get_runs },
    Route { group: "lab-live", method: "GET", path: "/api/lab/learn", handle: lab::get_learn },
    Route { group: "lab-live", method: "GET", path: "/api/lab/guard", handle: lab::get_guard },
    Route { group: "lab-live", method: "GET", path: "/api/lab/lessons", handle: lab::get_lessons },
    // The Diffusion page (lab_pages.rs), cut-over: what is writing now is Node's memory, and Node lists the brains it
    // found at start.
    Route { group: "lab-live", method: "GET", path: "/api/lab/diffusion", handle: lab_pages::get_diffusion },
    // The Hands page (hands.rs). Cut-over: what is running, the made-tools sandbox check and the started connected apps
    // are Node's memory (Rust gives a Bob that has started nothing).
    Route { group: "hands", method: "GET", path: "/api/hands", handle: hands::get_hands },
    // The Lab's step pages (lab_pages.rs): files only (can switch on now). The Forge is looked for in config.json's
    // forgeDir, Bob's home, then beside the program (Lightsmith's, not Bob's source).
    Route { group: "lab-pages", method: "GET", path: "/api/lab/steps", handle: lab_pages::get_steps },
    Route { group: "lab-pages", method: "GET", path: "/api/lab/protocol", handle: lab_pages::get_protocol },
    Route { group: "lab-pages", method: "GET", path: "/api/lab/pipelines", handle: lab_pages::get_pipelines },
    // The Lab page and the Playground pages that read brain files (lab_view.rs, with the Lab's GGUF reader). The
    // context, speed and fNRI pages read files only (can switch on now). The Lab page, Give it eyes, Teach it, Best
    // answers and More ways also show Node's run list, job, queue and full-size download (cut-over: Rust gives Node's
    // answer right after a start, with nothing running).
    Route { group: "lab-pages", method: "GET", path: "/api/lab/context", handle: lab_view::get_context },
    Route { group: "lab-pages", method: "GET", path: "/api/lab/turbo", handle: lab_view::get_turbo },
    Route { group: "lab-pages", method: "GET", path: "/api/lab/watch", handle: lab_view::get_watch },
    Route { group: "lab-live", method: "GET", path: "/api/lab", handle: lab_view::get_lab },
    Route { group: "lab-live", method: "GET", path: "/api/lab/senses", handle: lab_view::get_senses },
    Route { group: "lab-live", method: "GET", path: "/api/lab/teach", handle: lab_view::get_teach },
    Route { group: "lab-live", method: "GET", path: "/api/lab/best", handle: lab_view::get_best },
    Route { group: "lab-live", method: "GET", path: "/api/lab/plus", handle: lab_view::get_plus },
    // Bob's own kit and keepsakes (helpers.rs): files only (can switch on now). Node also clears how-tos and made
    // tools past their 30 days on the shelf while answering; Rust leaves them out without touching the files.
    Route { group: "helpers", method: "GET", path: "/api/howtos", handle: helpers::get_howtos },
    Route { group: "helpers", method: "GET", path: "/api/own-kit", handle: helpers::get_own_kit },
    Route { group: "helpers", method: "GET", path: "/api/adventure/journey/trophies", handle: helpers::get_trophies },
    // Saved prompts and honesty scores (helpers.rs), cut-over: canPick is Bob's own window's file picker (Electron, in
    // Node's memory), and Node reads honesty.json once and keeps it.
    Route { group: "prompts", method: "GET", path: "/api/prompts", handle: helpers::get_prompts },
    Route { group: "prompts", method: "GET", path: "/api/honesty", handle: helpers::get_honesty },
    // The reference shelf (refs.rs): files only (can switch on now). Node also writes a size it had to read from a
    // picture into refs.json while answering; Rust reads it again each time, so the answer is the same.
    Route { group: "refs", method: "GET", path: "/api/refs", handle: refs::get_refs },
    // The safety pages (safety.rs): files only (can switch on now). Rust answers only while the passcode lock is off,
    // so the lock reads give Node's answer for a lock that is off. Node's GET /api/quarantine also writes a new
    // reviewer's name to the clan roll; Rust works out the same name and writes nothing.
    Route { group: "safety", method: "GET", path: "/api/lock/state", handle: safety::get_lock_state },
    Route { group: "safety", method: "GET", path: "/api/lock", handle: safety::get_lock },
    Route { group: "safety", method: "GET", path: "/api/quarantine", handle: safety::get_quarantine },
    Route { group: "safety", method: "GET", path: "/api/no-internet", handle: safety::get_no_internet },
    // Cut-over: Private web's desktop and browser are the desktop window's (Electron), the monitoring log's recent
    // turns are Node's memory (Rust gives what Node gives with no window and no turn logged yet).
    Route { group: "safety-live", method: "GET", path: "/api/private-web", handle: safety::get_private_web },
    Route { group: "safety-live", method: "GET", path: "/api/trace-log", handle: safety::get_trace_log },
    // Bob's memory file for Settings (memory.rs). Cut-over: a scrambled memory file opens in Node once the passcode was
    // typed (the key is Node's memory); Rust answers it as Node does while locked.
    Route { group: "memory", method: "GET", path: "/api/memory/text", handle: memory::get_memory_text },
    // The agent (cut-over): the chat loop, its cards and Stop. Its events stream (GET /api/events) is bob-core's own
    // streaming route over Desk::events, switched on with this group.
    Route { group: "agent", method: "POST", path: "/api/chat", handle: agent::live::post_chat },
    Route { group: "agent", method: "POST", path: "/api/approve", handle: agent::live::post_approve },
    Route { group: "agent", method: "POST", path: "/api/stop", handle: agent::live::post_stop },
    Route { group: "agent", method: "GET", path: "/api/turn-changes", handle: agent::live::get_turn_changes },
    Route { group: "agent", method: "POST", path: "/api/turn-undo", handle: agent::live::post_turn_undo },
    Route { group: "agent", method: "GET", path: "/api/queue", handle: agent::live::get_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/cancel", handle: agent::live::post_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/retry", handle: agent::live::post_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/pause", handle: agent::live::post_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/resume", handle: agent::live::post_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/move", handle: agent::live::post_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/remove", handle: agent::live::post_queue },
    Route { group: "agent", method: "POST", path: "/api/queue/clear", handle: agent::live::post_queue },
];

/// Groups bob-core answers whatever --rust says: routes under /api/core/ that Node never had.
pub const ALWAYS: &[&str] = &["config"];

/// The groups that exist, for checking --rust.
pub fn groups() -> Vec<&'static str> {
    let mut g: Vec<&str> = ROUTES.iter().map(|r| r.group).collect();
    g.dedup();
    g.sort();
    g.dedup();
    g
}

/// The row for this request if its group is switched on.
pub fn find(on: &[String], method: &str, path: &str) -> Option<&'static Route> {
    ROUTES.iter().find(|r| r.path == path && r.method == method && (ALWAYS.contains(&r.group) || on.iter().any(|g| g == r.group)))
}

/// Decodes a query string the way URLSearchParams does (+ is a space, %XX bytes, bad escapes kept as they are).
pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => match (b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_decode_like_urlsearchparams() {
        let c = Call::get("/api/history?session=a%20b&all=1&x=y+z&bad=%zz&last=%4");
        assert_eq!(c.path, "/api/history");
        assert_eq!(c.q("session"), Some("a b"));
        assert_eq!(c.q("all"), Some("1"));
        assert_eq!(c.q("x"), Some("y z"));
        assert_eq!(c.q("bad"), Some("%zz"));
        assert_eq!(c.q("last"), Some("%4"));
        assert_eq!(c.q("none"), None);
    }

    #[test]
    fn nothing_is_found_unless_its_group_is_on() {
        for r in ROUTES.iter().filter(|r| !ALWAYS.contains(&r.group)) {
            assert!(find(&[], r.method, r.path).is_none());
            assert!(find(&[r.group.to_string()], r.method, r.path).is_some());
        }
    }
}
