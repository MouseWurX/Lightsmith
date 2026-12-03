// lightsmith-brain: Bob's brain program (MouseWurX/Bob, app/src, Node) moved to Rust one route group at a time.
//
// bob-core (core/) stays the front door. A group listed in its --rust option (BOB_CORE_RUST) is answered from here;
// every other request still goes to Node, untouched. A group is ported only with a parity test (tests/parity.rs)
// showing its answers equal Node's on the same home folder. Nothing here is on by default.
//
// Handlers are plain functions of (Brain, Call) -> Reply, with no sockets, so they test without a server and the front
// door stays the only place that speaks HTTP.

pub mod agent;
pub mod app;
pub mod bob_net;
pub mod bob_net_reads;
pub mod bob_net_talk;
pub mod bob_net_writes;
pub mod brains;
pub mod catalog;
pub mod chat_export;
pub mod chat_writes;
pub mod chats;
pub mod core_config;
pub mod crypto;
pub mod history;
pub mod config;
pub mod days;
pub mod door;
pub mod everyday;
pub mod files;
pub mod forge;
pub mod forge_run;
pub mod lab_console;
pub mod lenders;
pub mod net_here;
pub mod pairing;
pub mod games;
pub mod hands;
pub mod hash;
pub mod hk_brain;
pub mod housekeeping;
pub mod helpers;
pub mod refs;
pub mod rent;
pub mod rooms;
pub mod safety;
pub mod home;
pub mod host;
pub mod js;
pub mod logbook;
pub mod maestro;
pub mod model_writes;
pub mod lab;
pub mod lab_gguf;
pub mod lab_library;
pub mod lab_pages;
pub mod lab_writes;
pub mod lab_view;
pub mod memory;
pub mod models;
pub mod painter;
pub mod recycle;
pub mod outside;
pub mod place;
pub mod procs;
pub mod releases;
pub mod saving;
pub mod secret_box;
pub mod settings;
pub mod settings_undo;
pub mod settings_write;
pub mod setup;
pub mod shop;
pub mod speed;
pub mod voice;
pub mod voice_run;
pub mod painter_run;
pub mod runner;
pub mod wave;
pub mod wire;
pub mod engine;
pub mod status;
pub mod zone;
pub mod storybook;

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
    /// The x-bob-privacy-ok header: the privacy cards the person confirmed for this change (privacy-services.js).
    pub privacy_ok: String,
    /// The body's own bytes as they came (a recording to hear, a picture), empty for a GET. Routes that take JSON
    /// read `body` instead.
    pub raw: Vec<u8>,
    /// The request's Content-Type as sent ("" when it had none).
    pub content_type: String,
    /// Whether it came through the door from another computer, signed in or asking at the pairing door (Node's
    /// isRemote: the door open, a Host it serves, an address it lets in). bob-core works it out; see core/src/door.rs.
    pub remote: bool,
    /// The caller's address as the socket gave it (req.socket.remoteAddress), "" when unknown.
    pub peer: String,
    /// The x-bob: 1 header (Bob's own pages and other Bobs send it; a web page can't).
    pub x_bob: bool,
    /// The request named another site as its origin (Sec-Fetch-Site cross-site, or an Origin that isn't Bob's).
    pub foreign: bool,
}

impl Call {
    pub fn get(path: &str) -> Self {
        let (p, q) = path.split_once('?').unwrap_or((path, ""));
        Call { method: "GET".into(), path: p.into(), query: parse_query(q), local: true, ..Default::default() }
    }
    pub fn post(path: &str, body: Value) -> Self {
        let raw = body.to_string().into_bytes();
        Call { method: "POST".into(), path: path.into(), body: Some(body), local: true, raw, content_type: "application/json".into(), ..Default::default() }
    }
    /// A POST whose body is bytes of its own kind (audio/webm, application/octet-stream, ...). `body` is what Node's
    /// body() would make of them: JSON when they parse as JSON, else none.
    pub fn post_raw(path: &str, content_type: &str, raw: Vec<u8>) -> Self {
        let (p, q) = path.split_once('?').unwrap_or((path, ""));
        let body = serde_json::from_slice(&raw).ok();
        Call { method: "POST".into(), path: p.into(), query: parse_query(q), body, local: true, raw, content_type: content_type.into(), ..Default::default() }
    }
    /// The first value for `key`, like URLSearchParams.get.
    pub fn q(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// An answer that isn't JSON: a file, a picture, a sound, a page or plain text, with its own headers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Raw {
    pub bytes: Vec<u8>,
    pub content_type: String,
    /// Every header besides Content-Type, in order (Node's writeHead): send() gives cache-control and
    /// x-content-type-options, a download adds Content-Disposition.
    pub headers: Vec<(String, String)>,
}

/// An answer: Node's send(res, status, body) with JSON, or, when `raw` is set, the bytes it holds instead of `body`.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    /// Set for an answer that isn't JSON; `body` is then null and unused.
    pub raw: Option<Box<Raw>>,
}

impl Reply {
    /// A JSON answer with any status.
    pub fn json(status: u16, body: Value) -> Self {
        Reply { status, body, raw: None }
    }
    pub fn ok(body: Value) -> Self {
        Reply::json(200, body)
    }
    pub fn err(status: u16, msg: &str) -> Self {
        Reply::json(status, serde_json::json!({ "error": msg }))
    }
    /// Node's send(res, status, bytes, type): the bytes as they are, with send()'s own two headers.
    pub fn bytes(status: u16, content_type: &str, bytes: Vec<u8>) -> Self {
        let headers = vec![("cache-control".into(), "no-store".into()), ("x-content-type-options".into(), "nosniff".into())];
        Reply { status, body: Value::Null, raw: Some(Box::new(Raw { bytes, content_type: content_type.into(), headers })) }
    }
    /// An answer written with its own writeHead: exactly these headers besides Content-Type.
    pub fn bytes_with_head(status: u16, content_type: &str, bytes: Vec<u8>, headers: &[(&str, &str)]) -> Self {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Reply { status, body: Value::Null, raw: Some(Box::new(Raw { bytes, content_type: content_type.into(), headers })) }
    }
    /// The same answer with one more header, or one of send()'s own replaced (Node's `extra`, laid over them).
    pub fn header(mut self, name: &str, value: &str) -> Self {
        if let Some(r) = self.raw.as_mut() {
            let name = name.to_ascii_lowercase();
            match r.headers.iter_mut().find(|(k, _)| *k == name) {
                Some(h) => h.1 = value.into(),
                None => r.headers.push((name, value.into())),
            }
        }
        self
    }
    /// The Content-Type this answer goes out with.
    pub fn content_type(&self) -> &str {
        self.raw.as_ref().map_or("application/json", |r| r.content_type.as_str())
    }
    /// The bytes this answer goes out with (JSON written out, or the raw bytes).
    pub fn body_bytes(&self) -> Vec<u8> {
        match &self.raw {
            Some(r) => r.bytes.clone(),
            None => self.body.to_string().into_bytes(),
        }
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
    /// How the model shop's downloads reach the web (curl; tests pass a fake server).
    pub fetch: std::sync::Arc<dyn outside::Fetch>,
    /// The model shop's download list and running downloads (group "model-writes"), made on first use.
    pub shop: std::sync::Arc<std::sync::OnceLock<shop::Shop>>,
    /// The housekeeper's memory: the items the last scan found and whether a round runs (housekeeping.rs).
    pub keeper: std::sync::Arc<housekeeping::Keeper>,
    /// Bob's locked box (secret_box.rs), opened on first use and again when secret-box.json changes.
    pub box_cache: std::sync::Arc<secret_box::BoxCache>,
    /// The kept voice workers (Kokoro, Chatterbox), stopped after ten quiet minutes.
    pub voices: std::sync::Arc<voice_run::Workers>,
    /// The Lab's Forge console (group "forge-console"): its record, relay, command and Chat, made on first use.
    pub console: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<lab_console::Console>>>,
    /// Chats to another Bob with "He answers" off (Node's netQuiet), held while this brain runs.
    pub net_quiet: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// What Node's Lenders, Pairing, Introductions and NetCards hold while Bob runs (lenders.rs): the other Bobs'
    /// hellos, the pairings under way, the introductions and the cards shown from other Bobs.
    pub net: std::sync::Arc<lenders::Net>,
    /// How Bob talks to his other Bobs (wire.rs). Tests pass `wire::Loop`, which reaches fake Bobs on 127.0.0.1 only.
    pub wire: std::sync::Arc<dyn wire::Wire>,
}

impl Brain {
    pub fn new(home: Home) -> Self {
        zone::use_system_zones();
        Brain { home, machine: Machine::this_computer(), engine: engine::Engines::default(), outside: std::sync::Arc::new(outside::Real), agent: Default::default(), agent_engine: None, fetch: std::sync::Arc::new(outside::Curl), shop: Default::default(), keeper: Default::default(), box_cache: Default::default(), voices: Default::default(), console: Default::default(), net_quiet: Default::default(), net: Default::default(), wire: std::sync::Arc::new(wire::Real) }
    }

    /// A brain on a given computer, for tests.
    pub fn with_machine(home: Home, machine: Machine) -> Self {
        let engine = engine::Engines::on(machine.platform.clone());
        // Another Bob is reached only through a `wire::Loop` a test routes; on its own it reaches nothing.
        Brain { home, machine, engine, outside: std::sync::Arc::new(outside::Real), agent: Default::default(), agent_engine: None, fetch: std::sync::Arc::new(outside::Curl), shop: Default::default(), keeper: Default::default(), box_cache: Default::default(), voices: Default::default(), console: Default::default(), net_quiet: Default::default(), net: Default::default(), wire: wire::Loop::new() }
    }

    /// Bob's locked box as Node holds it: its key when the computer's key keeper hands it back.
    pub fn locked_box(&self) -> std::sync::Arc<secret_box::LockedBox> {
        self.box_cache.get(&self.home.data_dir, &self.machine, self.outside.as_ref())
    }

    /// The chat desk for this home (group "agent"), made on first use. Its jobs run on the brain's own threads.
    /// The model shop's downloads: the list read once as Node reads it at start, then held while this brain runs.
    pub fn shop(&self) -> &shop::Shop {
        self.shop.get_or_init(|| {
            let shop = shop::Shop::new(self.home.clone(), self.machine.clone(), self.fetch.clone(), self.agent.clone());
            // server.js: anything finished while Bob was closed goes into its slots.
            shop.apply_equip();
            shop
        })
    }

    pub fn desk(&self) -> &agent::live::Desk {
        self.agent.get_or_init(|| {
            let desk = agent::live::Desk::for_brain(self);
            desk.set_beside(hk_brain::rounds(self));
            desk.set_downloads(std::sync::Arc::new(self.shop().clone()));
            // The housekeeper's five-minute timer: the idle round (housekeeping.js tick).
            hk_brain::start_timer(self);
            // server.js's minute timer: Fade old messages in delete mode (fade-chat.js sweepAll). Only while Rust
            // runs the chats (the desk exists only with the agent group, a cut-over group).
            let twin = self.twin();
            let _ = std::thread::Builder::new().name("fade-sweep".into()).spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
                chat_writes::sweep_all(&twin, js::now_ms());
            });
            desk
        })
    }

    /// The same brain for another thread: the same home, computer and desk.
    /// server.js: anything the user does in the window (any POST but quitting) counts as activity, for the idle
    /// round. Only the desk keeps it (it exists once the agent group runs).
    pub fn activity(&self, method: &str, path: &str) {
        if method == "POST" && path != "/api/quit" {
            if let Some(d) = self.agent.get() {
                d.touch();
            }
        }
    }

    /// The Forge console for this brain (lab.labConsole()), made on first use and kept while a brain holds it.
    pub fn console(&self) -> std::sync::Arc<lab_console::Console> {
        self.console.get_or_init(|| lab_console::Console::new(self)).clone()
    }

    pub fn twin(&self) -> Brain {
        Brain { home: self.home.clone(), machine: self.machine.clone(), engine: engine::Engines::on(self.machine.platform.clone()), outside: self.outside.clone(), agent: self.agent.clone(), agent_engine: self.agent_engine, fetch: self.fetch.clone(), shop: self.shop.clone(), keeper: self.keeper.clone(), box_cache: self.box_cache.clone(), voices: self.voices.clone(), console: self.console.clone(), net_quiet: self.net_quiet.clone(), net: self.net.clone(), wire: self.wire.clone() }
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
    /// The path, or a path ending in "/*" for every path under it (GET /images/<name>).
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
    Route { group: "chats", method: "GET", path: "/api/topics/forget-preview", handle: housekeeping::get_forget_preview },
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
    // Bob's voice at work (voice_run.rs), cut-over: the voice worker is kept in memory by whichever side starts it.
    Route { group: "voice-run", method: "POST", path: "/api/transcribe", handle: voice_run::post_transcribe },
    Route { group: "voice-run", method: "POST", path: "/api/talk/hear", handle: voice_run::post_talk_hear },
    Route { group: "voice-run", method: "POST", path: "/api/speak", handle: voice_run::post_speak },
    Route { group: "voice-run", method: "POST", path: "/api/talk/say", handle: voice_run::post_talk_say },
    Route { group: "voice-run", method: "POST", path: "/api/voice/sample", handle: voice_run::post_voice_sample },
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
    // The Lab's file-only POST jobs (lab_writes.rs): the Simple/Pro and recheck switches, saving and skipping pipeline
    // steps. The rest of lab-routes.js's POSTs stay with Node (their jobs run engines, rent cards or read keys).
    Route { group: "lab-writes", method: "POST", path: "/api/lab/mode", handle: lab_writes::mode },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/recheck", handle: lab_writes::recheck },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/pipeline/save", handle: lab_writes::pipeline_save },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/pipeline/skip", handle: lab_writes::pipeline_skip },
    // The Forge tab (forge.rs): the ways to make a brain, the Forge's past runs and brains, the lesson library's parts,
    // and the purchase card, from files (can switch on now; a run started from the Lab whose process is on record
    // answers 501). Writing a plan, saving it and the "Let the Lab start Forge runs" switch are cut-over, and so are
    // starting and stopping a run and looking up Hugging Face (forge-run, below).
    Route { group: "forge", method: "GET", path: "/api/lab/forge", handle: forge::get_forge },
    Route { group: "forge", method: "POST", path: "/api/lab/forge/card", handle: forge::post_card },
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/plan", handle: forge::post_plan },
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/save", handle: forge::post_save },
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/allow", handle: forge::post_allow },
    // Starting and stopping a Forge run, and looking a brain or lesson set up on Hugging Face (forge_run.rs), cut-over:
    // the run the Lab started is one Node or Rust starts, and only the owner's press starts one.
    Route { group: "forge-run", method: "POST", path: "/api/lab/forge/start", handle: forge_run::post_start },
    Route { group: "forge-run", method: "POST", path: "/api/lab/forge/stop", handle: forge_run::post_stop },
    Route { group: "forge-run", method: "POST", path: "/api/lab/forge/hf", handle: forge_run::post_hf },
    Route { group: "forge-console", method: "GET", path: "/api/lab/console", handle: lab_console::get_console },
    Route { group: "forge-console", method: "GET", path: "/api/lab/console/choices", handle: lab_console::get_choices },
    Route { group: "forge-console", method: "GET", path: "/api/lab/console/*", handle: lab_console::get_other },
    Route { group: "forge-console", method: "POST", path: "/api/lab/console/*", handle: lab_console::post_console },
    // Bob-Net's reads (bob_net.rs). "bob-net" answers from files (can switch on now); "bob-net-live" is cut-over: a lent
    // card and the phone's glance are Node's memory (501 where the answer needs the engine or the card).
    Route { group: "bob-net", method: "GET", path: "/api/share-brains/link-log", handle: bob_net::get_link_log },
    Route { group: "bob-net", method: "GET", path: "/api/bob-net/carry-out", handle: bob_net_reads::get_carry_out },
    Route { group: "bob-net-live", method: "GET", path: "/api/lend/powers", handle: bob_net::get_lend_powers },
    Route { group: "bob-net-live", method: "GET", path: "/api/bob-net/glance", handle: bob_net::get_glance },
    // Bob-Net's writes that need no other Bob (bob_net_writes.rs), cut-over: Calibrate Wi-Fi and "He answers".
    Route { group: "bob-net-writes", method: "POST", path: "/api/share-brains/wifi", handle: bob_net_writes::post_wifi },
    Route { group: "bob-net-writes", method: "POST", path: "/api/net-chat/answer", handle: bob_net_writes::post_net_chat_answer },
    // Talking to your other Bobs (bob_net_talk.rs, lenders.rs, pairing.rs), cut-over: the other Bobs' hellos and the
    // cookies their doors gave, the pairings under way, the introductions and the cards shown from other Bobs are held
    // by whichever side answers these. "bob-net-talk", "bob-net-door" and "bob-net-net" share that memory, so they go
    // on together. Saving Settings' Bob-Net page writes config.json back with its secrets locked.
    Route { group: "bob-net-talk", method: "GET", path: "/api/share-brains", handle: bob_net_talk::get_share_brains },
    Route { group: "bob-net-talk", method: "POST", path: "/api/share-brains", handle: bob_net_talk::post_share_brains },
    Route { group: "bob-net-talk", method: "POST", path: "/api/bob-net/carry-out", handle: bob_net_talk::post_carry_out },
    Route { group: "bob-net-talk", method: "GET", path: "/api/bob-net/pair", handle: bob_net_reads::get_pair },
    Route { group: "bob-net-talk", method: "POST", path: "/api/bob-net/pair", handle: bob_net_talk::post_pair },
    Route { group: "bob-net-talk", method: "POST", path: "/api/bob-net/answer", handle: bob_net_talk::post_pair_answer },
    // What another of your Bobs sends here through the door, signed in (Call.remote): a carried chat, his OK cards,
    // an introduction.
    Route { group: "bob-net-talk", method: "POST", path: "/api/bob-net/carry", handle: bob_net_talk::post_carry },
    Route { group: "bob-net-talk", method: "GET", path: "/api/bob-net/cards", handle: bob_net_talk::get_cards },
    Route { group: "bob-net-talk", method: "POST", path: "/api/bob-net/cards", handle: bob_net_talk::post_cards },
    Route { group: "bob-net-talk", method: "POST", path: "/api/bob-net/introduce", handle: bob_net_talk::post_introduce },
    // The doors another Bob uses (bob-net-door): pairing (before signing in), a lent card, a reply or a whole job for
    // him, and files between Bobs. Node's refusals; 501 where the engine, the card server or a copy is needed.
    Route { group: "bob-net-door", method: "GET", path: "/api/pair/*", handle: pairing::door },
    Route { group: "bob-net-door", method: "POST", path: "/api/pair/*", handle: pairing::door },
    Route { group: "bob-net-door", method: "POST", path: "/api/lend/card", handle: bob_net_talk::post_lend_card },
    Route { group: "bob-net-door", method: "POST", path: "/api/lend/chat", handle: bob_net_talk::post_lend_chat },
    Route { group: "bob-net-door", method: "POST", path: "/api/guest/jobs", handle: bob_net_talk::guest_jobs },
    Route { group: "bob-net-door", method: "GET", path: "/api/guest/jobs/*", handle: bob_net_talk::guest_jobs },
    Route { group: "bob-net-door", method: "POST", path: "/api/guest/jobs/*", handle: bob_net_talk::guest_jobs },
    Route { group: "bob-net-door", method: "GET", path: "/api/bob-net/files/*", handle: bob_net_talk::net_files },
    Route { group: "bob-net-door", method: "POST", path: "/api/bob-net/files/*", handle: bob_net_talk::net_files },
    Route { group: "bob-net-door", method: "GET", path: "/api/net-files", handle: bob_net_talk::net_files },
    Route { group: "bob-net-door", method: "POST", path: "/api/net-files/*", handle: bob_net_talk::net_files },
    // Bob-Net's network reads (bob_net_reads.rs): this computer's links and Wi-Fi (through Machine and Outside), the
    // Bobs Find sees, your Tailscale devices for the phone, the hello another Bob asks for, and the cube, party and
    // icons (501 while they need the engine or Node's coding agents).
    Route { group: "bob-net-net", method: "GET", path: "/api/share-brains/links", handle: bob_net_reads::get_links },
    Route { group: "bob-net-net", method: "GET", path: "/api/share-brains/wifi", handle: bob_net_reads::get_wifi },
    Route { group: "bob-net-net", method: "GET", path: "/api/bob-net/find", handle: bob_net_reads::get_find },
    Route { group: "bob-net-net", method: "GET", path: "/api/bob-net/tailnet", handle: bob_net_reads::get_tailnet },
    Route { group: "bob-net-net", method: "GET", path: "/api/lend/hello", handle: bob_net_reads::get_lend_hello },
    Route { group: "bob-net-net", method: "GET", path: "/api/bob-net/cube", handle: bob_net_reads::get_cube },
    Route { group: "bob-net-net", method: "GET", path: "/api/bob-net/party", handle: bob_net_reads::get_party },
    Route { group: "bob-net-net", method: "GET", path: "/api/net-overlay", handle: bob_net_reads::get_overlay },
    // Rented brains (rent.rs): Settings' Online services page and the Rented brain slot. Cut-over: the machines
    // running, the leftovers found at start, the Hire it cards and approval and the ledger are Node's memory (Rust gives
    // a Node that has hired nothing since it started). Nothing here starts or stops a machine; Find it and Check the
    // price ask a service's model list only with that service's key.
    Route { group: "rent", method: "GET", path: "/api/rent", handle: rent::get_rent },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/settings", handle: rent::post_settings },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/add", handle: rent::post_add },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/find", handle: rent::post_find },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/price", handle: rent::post_price },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/edit", handle: rent::post_edit },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/remove", handle: rent::post_remove },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/stop", handle: rent::post_stop },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/stop-leftover", handle: rent::post_stop_leftover },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/check", handle: rent::post_check },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/answer", handle: rent::post_answer },
    Route { group: "rent-writes", method: "POST", path: "/api/rent/forget", handle: rent::post_forget },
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
    // The end of the live log file as plain text: reads the file (can switch on now).
    Route { group: "safety", method: "GET", path: "/api/trace-log/text", handle: safety::get_trace_log_text },
    // Bob's memory file for Settings (memory.rs). Cut-over: a scrambled memory file opens in Node once the passcode was
    // typed (the key is Node's memory); Rust answers it as Node does while locked.
    Route { group: "memory", method: "GET", path: "/api/memory/text", handle: memory::get_memory_text },
    // Games and Adventure (games.rs), cut-over: the game being played is Node's memory. Rust gives the game kept on
    // file (Keep an unfinished game) or none, Adventure with no game at the table, and no Bobs on Bob-Net.
    Route { group: "games", method: "GET", path: "/api/games", handle: games::get_games },
    Route { group: "games", method: "GET", path: "/api/adventure", handle: games::get_adventure },
    Route { group: "games", method: "GET", path: "/api/adventure/players", handle: games::get_players },
    // A saved campaign as files (storybook.rs): the storybook page and the file for a friend's Bob. Cut-over: Node shows
    // the game at the table from its memory; Rust reads the saved campaign.
    Route { group: "games", method: "GET", path: "/api/adventure/storybook/*", handle: storybook::get_storybook },
    Route { group: "games", method: "GET", path: "/api/adventure/export/*", handle: storybook::get_export },
    // Everyday helpers (everyday.rs). "everyday" reads files only (can switch on now): the today card (its weather asks
    // open-meteo.com through `Outside`), the people with none set up, the spending sheet when there is none yet,
    // check-ins and the weekly stats. "everyday-live" is cut-over: a running focus timer is Node's memory.
    Route { group: "everyday", method: "GET", path: "/api/everyday/today", handle: everyday::get_today },
    Route { group: "everyday", method: "GET", path: "/api/everyday/profiles", handle: everyday::get_profiles },
    Route { group: "everyday", method: "GET", path: "/api/everyday/spending", handle: everyday::get_spending },
    Route { group: "everyday", method: "GET", path: "/api/everyday/spending.csv", handle: everyday::get_spending_csv },
    Route { group: "everyday", method: "GET", path: "/api/checkins", handle: everyday::get_checkins },
    Route { group: "everyday", method: "GET", path: "/api/weekly", handle: everyday::get_weekly },
    Route { group: "everyday-live", method: "GET", path: "/api/everyday/focus", handle: everyday::get_focus },
    // Files Bob mentions and makes (files.rs): files only (can switch on now). The routes that send a file's own bytes
    // wait for raw bodies in Call and Reply.
    Route { group: "files", method: "POST", path: "/api/file/info", handle: files::post_file_info },
    Route { group: "files", method: "GET", path: "/api/file/peek", handle: files::get_file_peek },
    Route { group: "files", method: "GET", path: "/api/made", handle: files::get_made },
    Route { group: "files", method: "GET", path: "/api/home", handle: files::get_home },
    // A file's own bytes (files.rs): a file Bob mentioned, a picture he saved, a song's player. Read only (can switch on
    // now). The thumbnail writes its cache as Node does (inn/bob/thumbs), so both make the same files.
    Route { group: "files", method: "GET", path: "/api/file", handle: files::get_file },
    Route { group: "files", method: "GET", path: "/images/*", handle: files::get_image },
    Route { group: "files", method: "GET", path: "/api/song", handle: files::get_song },
    Route { group: "files", method: "GET", path: "/api/thumb", handle: files::get_thumb },
    // Saving a chat as a file (chat_export.rs): reads the chat files (can switch on now).
    Route { group: "chats", method: "GET", path: "/api/chats/save", handle: chat_export::get_save },
    // The app's own reads (app.rs): the update's last state is a file (can switch on now); the window's activity is
    // Node's memory (cut-over: Rust answers and keeps nothing).
    Route { group: "app", method: "GET", path: "/api/update/status", handle: app::get_update_status },
    Route { group: "app", method: "GET", path: "/api/backup", handle: app::get_backup },
    Route { group: "app-live", method: "POST", path: "/api/activity", handle: app::post_activity },
    // The rooms (rooms.rs), cut-over: the Telegram bridge and the coding agents are Node's memory, made at start.
    Route { group: "rooms-live", method: "GET", path: "/api/telegram", handle: rooms::get_telegram },
    Route { group: "rooms-live", method: "GET", path: "/api/coding-agents", handle: rooms::get_coding_agents },
    Route { group: "rooms", method: "GET", path: "/api/email-account", handle: rooms::get_email_account },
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
    Route { group: "agent", method: "POST", path: "/api/chat/compact", handle: hk_brain::post_compact },
    Route { group: "agent", method: "POST", path: "/api/setup/answer", handle: agent::live::post_setup_answer },
    // Changes to saved chats, pins and Topics (cut-over: Node holds the chats it opened in memory).
    Route { group: "chat-writes", method: "POST", path: "/api/chat/msg-edit", handle: chat_writes::msg_edit },
    Route { group: "chat-writes", method: "POST", path: "/api/chat/msg-delete", handle: chat_writes::msg_delete },
    Route { group: "chat-writes", method: "POST", path: "/api/chat/redo", handle: chat_writes::redo },
    Route { group: "chat-writes", method: "POST", path: "/api/chat/clear", handle: chat_writes::clear },
    Route { group: "chat-writes", method: "POST", path: "/api/pins", handle: chat_writes::pins },
    Route { group: "chat-writes", method: "POST", path: "/api/pin", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/rename", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/edit", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/pin", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/fade", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/merge", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/move", handle: chat_writes::topics_post },
    Route { group: "chat-writes", method: "POST", path: "/api/topics/accept", handle: chat_writes::topics_post },
    // Forgetting a topic: the chats as they were go to the Recycle Bin, or Bob's own trash (housekeeping.rs, recycle.rs).
    Route { group: "chat-writes", method: "POST", path: "/api/topics/forget", handle: chat_writes::topics_post },
    // Housekeeping by hand (cut-over: Node holds the items its last scan found, and the chats it opened, in memory).
    Route { group: "tidy", method: "GET", path: "/api/hk", handle: housekeeping::get_hk },
    Route { group: "tidy", method: "POST", path: "/api/hk/scan", handle: housekeeping::post_scan },
    Route { group: "tidy", method: "POST", path: "/api/hk/tidy", handle: housekeeping::post_tidy },
    Route { group: "tidy", method: "POST", path: "/api/hk/run", handle: hk_brain::post_run },
    // Settings changes (cut-over: Node keeps its settings in memory).
    Route { group: "settings-writes", method: "POST", path: "/api/settings", handle: settings_write::post },
    // The model shop's changes and the assistant presets (cut-over: Node holds its download list and settings in memory).
    Route { group: "model-writes", method: "POST", path: "/api/models/download", handle: model_writes::download },
    Route { group: "model-writes", method: "POST", path: "/api/models/role", handle: model_writes::pick },
    Route { group: "model-writes", method: "POST", path: "/api/models/use", handle: model_writes::pick },
    Route { group: "model-writes", method: "POST", path: "/api/models/cancel", handle: model_writes::downloads },
    Route { group: "model-writes", method: "POST", path: "/api/models/pause", handle: model_writes::downloads },
    Route { group: "model-writes", method: "POST", path: "/api/models/resume", handle: model_writes::downloads },
    Route { group: "model-writes", method: "POST", path: "/api/models/move", handle: model_writes::downloads },
    Route { group: "model-writes", method: "POST", path: "/api/models/remove", handle: model_writes::downloads },
    Route { group: "model-writes", method: "POST", path: "/api/models/clear", handle: model_writes::downloads },
    Route { group: "model-writes", method: "POST", path: "/api/presets", handle: model_writes::presets },
    Route { group: "model-writes", method: "POST", path: "/api/presets/pick", handle: model_writes::preset_pick },
    Route { group: "model-writes", method: "POST", path: "/api/catalog/latest", handle: catalog::check_now },
    Route { group: "model-writes", method: "POST", path: "/api/models/scan", handle: model_writes::scan },
    Route { group: "settings-writes", method: "POST", path: "/api/settings-undo", handle: settings_undo::post },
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
    let fits = |r: &Route| match r.path.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => r.path == path,
    };
    ROUTES.iter().find(|r| fits(r) && r.method == method && (ALWAYS.contains(&r.group) || on.iter().any(|g| g == r.group)))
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
