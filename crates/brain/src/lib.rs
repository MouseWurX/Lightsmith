// lightsmith-brain: Bob's brain program (MouseWurX/Bob, app/src, Node) moved to Rust one route group at a time.
//
// bob-core (crates/core/) stays the front door. A group listed in its --rust option (BOB_CORE_RUST) is answered from here;
// every other request still goes to Node, untouched. A group is ported only with a parity test (tests/parity.rs)
// showing its answers equal Node's on the same home folder. Nothing here is on by default.
//
// Handlers are plain functions of (Brain, Call) -> Reply, with no sockets, so they test without a server and the front
// door stays the only place that speaks HTTP.

pub mod agent;
pub mod app;
pub mod mesh;
pub mod bots;
pub mod mesh_pair;
pub mod mesh_jobs;
pub mod mesh_lend;
pub mod mesh_seal;
pub mod card_use;
pub mod mesh_card;
pub mod mesh_check;
pub mod mesh_gate;
pub mod mesh_files;
pub mod mesh_link;
pub mod mesh_log;
pub mod mesh_links;
pub mod brains;
pub mod catalog;
pub mod catalog_pages;
pub mod code_copy;
pub mod coding_jobs;
pub mod chat_export;
pub mod chat_heads;
pub mod chat_memory;
pub mod chat_writes;
pub mod chats;
pub mod cloud_brains;
pub mod core_config;
pub mod crypto;
pub mod history;
pub mod config;
pub mod computer_routes;
pub mod days;
pub mod everyday;
pub mod file_index;
pub mod files;
pub mod forge;
pub mod forge_ways;
pub mod forge_run;
pub mod games;
pub mod hands;
pub mod hands_routes;
pub mod media_tags;
pub mod hash;
pub mod hk_brain;
pub mod housekeeping;
pub mod helpers;
pub mod harness_routes;
pub mod health;
pub mod phone;
pub mod refs;
pub mod refusal;
pub mod routines;
pub mod rent;
pub mod rental_run;
pub mod routine_run;
pub mod rooms;
pub mod safety;
pub mod safety_routes;
pub mod vault;
pub mod home;
pub mod home_find;
pub mod host;
#[cfg(windows)]
mod job_object;
pub mod job_box;
pub mod js;
pub mod knowledge;
pub mod library;
pub mod improve;
pub mod improve_history;
pub mod improve_lessons;
pub mod improve_lora;
pub mod improve_needs;
pub mod improve_rules;
pub mod improve_run;
pub mod skill_versions;
pub mod trial;
pub mod skills;
pub mod library_get;
pub mod mathml;
pub mod page_html;
pub mod page_pieces;
pub mod equation_reader;
pub mod equation_reader_run;
pub mod latex;
pub mod pdf_layout;
pub mod lab_bench_import;
pub mod lab_harbor;
pub mod library_embed;
pub mod facts_fidelity;
pub mod facts_import;
pub mod library_facts;
pub mod fact_keys;
pub mod lightwell;
pub mod lightwell_browse;
pub mod lightwell_tree;
pub mod lightwell_sort;
pub mod passage_quality;
pub mod lock_reset;
pub mod logbook;
pub mod engine_keeper;
pub mod looked_up;
pub mod loops;
pub mod maestro;
pub mod model_find;
pub mod model_writes;
pub mod n8n_import;
pub mod page_watch;
pub mod lab;
pub mod lab_council;
pub mod lab_fit;
pub mod lab_fit_heal;
pub mod lab_rent;
pub mod lab_rent_run;
pub mod lab_cut;
pub mod lab_console;
pub mod lab_console_relay;
pub mod lab_console_rent;
pub mod lab_gguf;
pub mod lab_guard;
pub mod lab_hf;
pub mod lab_learn;
pub mod lab_library;
pub mod lab_library_add;
pub mod lab_play;
pub mod lab_plus;
pub mod lab_watch;
pub mod lab_best;
pub mod lab_context;
pub mod lab_diffusion;
pub mod lab_full;
pub mod lab_senses;
pub mod lab_train;
pub mod lab_turbo;
pub mod lab_home;
pub mod lab_home_run;
pub mod lab_survey;
pub mod lab_queue;
pub mod lab_merge;
pub mod lab_jobs;
pub mod lab_pages;
pub mod lab_plans;
pub mod lab_quality;
pub mod lab_quiz;
pub mod lab_reap;
pub mod lab_squeeze;
pub mod lab_packs;
pub mod lab_peek;
pub mod lab_steps;
pub mod lab_challenge;
pub mod lab_experts;
pub mod lab_export;
pub mod lab_filter;
pub mod lab_ladder;
pub mod lab_lineage;
pub mod lab_provenance;
pub mod lab_dials;
pub mod lab_dials_run;
pub mod lab_heal;
pub mod lab_spec;
pub mod lab_wicktrim;
pub mod lab_table;
pub mod lab_run;
pub mod lab_maps;
pub mod lab_maps_pic;
pub mod lab_unpack;
pub mod lab_usage;
pub mod lab_writes;
pub mod lab_write;
pub mod lab_build;
pub mod lab_teach;
pub mod lab_view;
pub mod memory;
pub mod own_models;
pub mod models;
pub mod more_tools;
pub mod model_safety;
pub mod painter;
pub mod recycle;
pub mod outside;
pub mod shell;
pub mod place;
pub mod releases;
pub mod reminders;
pub mod saving;
pub mod schedules;
pub mod secret_box;
pub mod settings;
pub mod settings_undo;
pub mod settings_write;
pub mod setup;
pub mod shop;
pub mod speed;
pub mod voice;
pub mod voice_run;
pub mod voice_talk;
pub mod backup;
pub mod checkins;
pub mod painter_run;
pub mod people;
pub mod runner;
pub mod no_data_out;
pub mod wave;
pub mod email_send;
pub mod engine;
pub mod engine_install;
pub mod workshop;
pub mod zip;
pub mod wake_task;
pub mod wifi_tune;
pub mod window_routes;
pub mod status;
pub mod zone;
pub mod storybook;
pub mod serverless;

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
    /// The Origin header ("" when it had none): a web page sent it. Programs on this computer send none.
    pub origin: String,
    /// The X-Bob-Hook header: the key Claude Code's own hooks send (shell/coding_agents.rs).
    pub hook_key: String,
    /// The x-file-name header: the name of a file sent as the body (Bring in chats), "" when none.
    pub file_name: String,
    /// The caller's own address, without the port (Node's req.socket.remoteAddress; an IPv4 one never as ::ffff:...).
    /// "" for a call made inside this program.
    pub from: String,
    /// The address of this computer the call came in on, without the port (Node's req.socket.localAddress).
    pub at: String,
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

/// Takes one piece of a streamed answer; false once the caller has gone, and the writer should stop.
pub type Write<'a> = &'a mut dyn FnMut(Vec<u8>) -> bool;
type Writer = Box<dyn FnOnce(Write) + Send>;

/// An answer written piece by piece (Server-Sent Events, lines of JSON) for as long as its writer runs. The front door
/// (bob-core) runs the writer once, on a thread of its own; the answer ends when it returns.
#[derive(Clone)]
pub struct Stream(std::sync::Arc<std::sync::Mutex<Option<Writer>>>);

impl Stream {
    /// Runs the writer here, until it returns. Nothing the second time.
    pub fn run(&self, write: Write) {
        let w = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(w) = w {
            w(write);
        }
    }
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stream")
    }
}

impl PartialEq for Stream {
    fn eq(&self, o: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &o.0)
    }
}

/// An answer: Node's send(res, status, body) with JSON, or, when `raw` is set, the bytes it holds instead of `body`.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    /// Set for an answer that isn't JSON; `body` is then null and unused.
    pub raw: Option<Box<Raw>>,
    /// Set for an answer sent as it is made: `raw` then holds its type and headers, and no bytes.
    pub stream: Option<Stream>,
}

impl Reply {
    /// A JSON answer with any status.
    pub fn json(status: u16, body: Value) -> Self {
        Reply { status, body, raw: None, stream: None }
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
        Reply { status, body: Value::Null, raw: Some(Box::new(Raw { bytes, content_type: content_type.into(), headers })), stream: None }
    }
    /// An answer written with its own writeHead: exactly these headers besides Content-Type.
    pub fn bytes_with_head(status: u16, content_type: &str, bytes: Vec<u8>, headers: &[(&str, &str)]) -> Self {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Reply { status, body: Value::Null, raw: Some(Box::new(Raw { bytes, content_type: content_type.into(), headers })), stream: None }
    }
    /// A 200 sent piece by piece ("text/event-stream" for events, "application/x-ndjson" for lines of JSON), never
    /// stored on the way.
    pub fn stream(content_type: &str, write: impl FnOnce(Write) + Send + 'static) -> Self {
        Reply::stream_with_head(200, content_type, &[("cache-control", "no-store"), ("connection", "keep-alive")], write)
    }
    /// An answer sent piece by piece, with exactly these headers besides Content-Type (give Content-Length when the
    /// size is known). `write` runs on a thread of its own; each piece waits while the caller is slow to take the ones
    /// before it, and gives false once the caller has gone.
    pub fn stream_with_head(status: u16, content_type: &str, headers: &[(&str, &str)], write: impl FnOnce(Write) + Send + 'static) -> Self {
        let mut r = Reply::bytes_with_head(status, content_type, Vec::new(), headers);
        r.stream = Some(Stream(std::sync::Arc::new(std::sync::Mutex::new(Some(Box::new(write))))));
        r
    }
    /// The same answer with one more header, or one of send()'s own replaced (Node's `extra`, laid over them).
    pub fn header(mut self, name: &str, value: &str) -> Self {
        // A JSON answer with a header of its own goes out as its bytes; `body` stays for whoever reads it here.
        if self.raw.is_none() {
            self.raw = Reply::bytes(self.status, "application/json", self.body.to_string().into_bytes()).raw;
        }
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
    /// How a mail server is reached for a routine's email steps and starts (IMAP over TLS; tests pass a fake server).
    pub mail: agent::mail_read::Connect,
    /// The model shop's download list and running downloads (group "model-writes"), made on first use.
    pub shop: std::sync::Arc<std::sync::OnceLock<shop::Shop>>,
    /// The housekeeper's memory: the items the last scan found and whether a round runs (housekeeping.rs).
    pub keeper: std::sync::Arc<housekeeping::Keeper>,
    /// Bob's locked box (secret_box.rs), opened on first use and again when secret-box.json changes.
    pub box_cache: std::sync::Arc<secret_box::BoxCache>,
    /// The kept voice workers (Kokoro, Chatterbox), stopped after ten quiet minutes.
    pub voices: std::sync::Arc<voice_run::Workers>,
    /// brain.lastActivity (milliseconds since 1970): when this brain started, then the last POST but quitting. The chat
    /// desk keeps its own for the end of a turn and the queue; GET /api/idle counts from the later of the two.
    pub last_activity: std::sync::Arc<std::sync::atomic::AtomicI64>,
    /// The brain's background work (loops.rs): started by start_groups for the cut-over groups bob-core runs, ended by
    /// stop.
    pub loops: std::sync::Arc<loops::Loops>,
    /// The routines runner (group "routines-run"), made on first use.
    pub routines: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<routine_run::Runner>>>,
    /// The engine keeper (group "engine-keeper"), made on first use.
    pub engine_keeper: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<engine_keeper::Keeper>>>,
    /// bob-core's door for phones and paired devices (phone.rs Door), once bob-core has set it.
    pub door: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<dyn phone::Door>>>,
    /// Mesh pairing's cards and the pairings this computer started (mesh_pair.rs), shared by every twin.
    pub pairing: std::sync::Arc<mesh_pair::Pairing>,
    /// Lend and borrow a brain over the Mesh (mesh_lend.rs): what each device last said, and lending now.
    pub lenders: std::sync::Arc<mesh_lend::Lenders>,
    /// The link to the person's other Mesh devices (mesh_link.rs), made on first use.
    pub mesh: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<mesh_link::Link>>>,
    /// Wi-Fi, cables and USB4 as last read (mesh_links.rs).
    pub net_links: mesh_links::Cache,
    /// Lending and borrowing a graphics card over the Mesh (mesh_card.rs), made on first use.
    pub cards: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<mesh_card::Cards>>>,
    /// Files, folders and models going between Mesh devices (mesh_files.rs), made on first use.
    pub mesh_files: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<mesh_files::MeshFiles>>>,
    /// The Lab's run list and its one job (lab_run.rs), shared by every twin.
    pub lab: lab_run::Lab,
    /// The Telegram and Discord bots (bots/), shared by every twin.
    pub bots: std::sync::Arc<bots::Bots>,
    /// The route groups bob-core runs here (--rust), as start_groups was given them, shared by every twin. The chat's
    /// Lab tools reach only the Lab routes of these groups (agent/lab_tools.rs).
    pub groups: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

fn now_ms() -> i64 {
    js::now_ms() as i64
}

impl Brain {
    pub fn new(home: Home) -> Self {
        zone::use_system_zones();
        Brain { home, machine: Machine::this_computer(), engine: engine::Engines::default(), outside: std::sync::Arc::new(outside::Real), agent: Default::default(), agent_engine: None, fetch: std::sync::Arc::new(outside::Curl), mail: agent::mail_read::real_connect(), shop: Default::default(), keeper: Default::default(), box_cache: Default::default(), voices: Default::default(), last_activity: std::sync::Arc::new(now_ms().into()), loops: Default::default(), routines: Default::default(), engine_keeper: Default::default(), lab: Default::default(), groups: Default::default(), bots: Default::default(), door: Default::default(), mesh: Default::default(), cards: Default::default(), net_links: Default::default(), pairing: Default::default(), lenders: Default::default(), mesh_files: Default::default() }
    }

    /// A brain on a given computer, for tests.
    pub fn with_machine(home: Home, machine: Machine) -> Self {
        let engine = engine::Engines::on(machine.platform.clone());
        Brain { home, machine, engine, outside: std::sync::Arc::new(outside::Real), agent: Default::default(), agent_engine: None, fetch: std::sync::Arc::new(outside::Curl), mail: agent::mail_read::real_connect(), shop: Default::default(), keeper: Default::default(), box_cache: Default::default(), voices: Default::default(), last_activity: std::sync::Arc::new(now_ms().into()), loops: Default::default(), routines: Default::default(), engine_keeper: Default::default(), lab: Default::default(), groups: Default::default(), bots: Default::default(), door: Default::default(), mesh: Default::default(), cards: Default::default(), net_links: Default::default(), pairing: Default::default(), lenders: Default::default(), mesh_files: Default::default() }
    }

    /// Bob's locked box as Node holds it: its key when the computer's key keeper hands it back.
    pub fn locked_box(&self) -> std::sync::Arc<secret_box::LockedBox> {
        self.box_cache.get(&self.home.data_dir, &self.machine, self.outside.as_ref())
    }

    /// Makes this home's locked box when it has none yet (secret_box.rs make_box): bob-core asks once at start, when no
    /// Node brain runs beside it. Without a box no password, passcode or link key can be saved.
    pub fn make_box(&self) {
        let Ok(key) = <[u8; 32]>::try_from(vault::random_bytes(32)) else { return };
        match secret_box::make_box(&self.home.data_dir, &self.machine, self.outside.as_ref(), key) {
            Ok(None) => {}
            Ok(Some(how)) => logbook::log(&self.cfg(), "settings", &format!("locked secrets: made this home's key, kept by {}", secret_box::keeper_label(how))),
            Err(e) => logbook::log(&self.cfg(), "settings", &format!("locked secrets: couldn't make this home's key ({e}), so passwords can't be saved")),
        }
    }

    /// Saves a key locked in keys.json (secret_box.rs `save_key`): passwords, private links and service keys from any
    /// settings page go through here. An empty value removes it. Read back with `secret_box::saved_key`.
    pub fn save_key(&self, name: &str, value: &str) -> Result<(), String> {
        secret_box::save_key_cfg(&self.cfg(), &self.home.data_dir, &self.locked_box(), name, value)
    }

    /// The chat desk for this home (group "agent"), made on first use. Its jobs run on the brain's own threads.
    /// The model shop's downloads: the list read once as Node reads it at start, then held while this brain runs.
    pub fn shop(&self) -> &shop::Shop {
        self.shop.get_or_init(|| {
            let shop = shop::Shop::new(self.home.clone(), self.machine.clone(), self.fetch.clone(), self.outside.clone(), self.agent.clone());
            // server.js: anything finished while Bob was closed goes into its slots.
            shop.apply_equip();
            shop
        })
    }

    pub fn desk(&self) -> &agent::live::Desk {
        self.agent.get_or_init(|| {
            // cloud.js reloadCloudKeyFiles: keys kept in text files are read again at each start.
            chat_heads::reload_key_files(self);
            let desk = agent::live::Desk::for_brain(self);
            desk.set_beside(hk_brain::rounds(self));
            desk.set_downloads(std::sync::Arc::new(self.shop().clone()));
            desk.set_lab(std::sync::Arc::new(agent::lab_tools::BrainLab(self.twin())));
            desk.set_door(std::sync::Arc::new(agent::brain_door::Own(self.twin())));
            desk.set_routines(std::sync::Arc::new(agent::routines_hand::BrainRoutines(self.twin())));
            desk.set_borrow(std::sync::Arc::new(mesh_lend::BrainBorrow(self.twin())));
            desk.set_senders(std::sync::Arc::new(mesh_jobs::senders(self.twin())), Default::default());
            // The housekeeper's five-minute timer: the idle round (housekeeping.js tick).
            hk_brain::start_timer(self);
            // Auto session's idle check: back to Normal (or into Gaming while the card is busy) once quiet.
            agent::auto_session::start_timer(self);
            // The model leaves memory once it has been unused for the time set.
            agent::idle_unload::start_timer(self);
            // Switch to Gaming when a game starts, and back when it closes.
            agent::game_switch::start_timer(self);
            // brain.js checkReminders: due reminders pop up (a `reminder` event), repeating ones move on.
            reminders::start_timer(self);
            // brain.js watchTimer: watched web pages that are due are read again; a change pops up as a reminder.
            page_watch::start_timer(self);
            // server.js: rented machines left running from before are looked for, five seconds after start.
            rental_run::start_timer(&desk);
            // A rented Lab job that was running when the app closed is watched again.
            lab_rent_run::pick_up(self);
            // server.js's minute timer: Fade old messages in delete mode (fade-chat.js sweepAll). Only while Rust
            // runs the chats (the desk exists only with the agent group, a cut-over group).
            let twin = self.twin();
            let _ = std::thread::Builder::new().name("fade-sweep".into()).spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
                chat_writes::sweep_all(&twin, js::now_ms());
            });
            // server.js startSchedules: the Schedules Hand's clock, a second after start (catch-ups) and once a minute.
            let (twin, d2) = (self.twin(), desk.clone());
            let _ = std::thread::Builder::new().name("schedules".into()).spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(1));
                loop {
                    agent::schedules_hand::tick(&d2, &twin.cfg(), &twin.machine, js::now_ms());
                    std::thread::sleep(std::time::Duration::from_secs(60));
                }
            });
            // checkins.js startCheckins: after 5 seconds, then once a minute.
            checkins::start_timer(self);
            // backup.js BackupKeeper: the automatic backup, two minutes after start, then once an hour.
            backup::start_timer(self);
            desk
        })
    }

    /// The same brain for another thread: the same home, computer and desk.
    /// server.js: anything the user does in the window (any POST but quitting) counts as activity, for the idle
    /// round. Only the desk keeps it (it exists once the agent group runs).
    pub fn activity(&self, method: &str, path: &str) {
        if method == "POST" && path != "/api/quit" {
            self.last_activity.store(now_ms(), std::sync::atomic::Ordering::SeqCst);
            if let Some(d) = self.agent.get() {
                d.touch();
            }
        }
    }

    /// Stops Bob's own engine wherever this brain runs one (the status engine and the chat desk's), as server.js's
    /// brain.engine.stopServer before an engine's folder changes.
    pub fn stop_engines(&self) {
        self.stop_servers();
        if let Some(d) = self.agent.get() {
            d.link().stop();
        }
        if let Some(c) = self.cards.get() {
            c.lender.close(); // the card server is the engine's own program too
        }
    }

    /// The model servers: the chat's, the one beside it and the meaning search's, all at once.
    fn stop_servers(&self) {
        std::thread::scope(|s| {
            for e in [&self.engine.main, &self.engine.beside, &self.engine.embed] {
                s.spawn(|| e.stop());
            }
        });
    }

    /// The app is closing: rented machines, engines and voices stop side by side, so none waits for another, then the
    /// background work. A reply under way may have loaded its model again meanwhile, so the servers are stopped once
    /// more at the end.
    pub fn close(&self) {
        std::thread::scope(|s| {
            s.spawn(|| self.stop_rentals());
            s.spawn(|| self.stop_engines());
            s.spawn(|| self.voices.stop_all());
        });
        self.stop();
        self.stop_servers();
    }

    /// The app is closing: every rented machine it started is stopped, so none goes on billing.
    pub fn stop_rentals(&self) {
        if let Some(d) = self.agent.get() {
            d.rentals().stop_running(d, "Lightsmith was closed");
        }
    }

    /// The routines runner (group "routines-run"), made on first use with the real steps.
    pub fn routines(&self) -> std::sync::Arc<routine_run::Runner> {
        self.routines.get_or_init(|| std::sync::Arc::new(routine_run::Runner::new(self, routine_run::real_deps()))).clone()
    }

    /// The engine keeper (group "engine-keeper"), made on first use with the real outside.
    pub fn engine_keeper(&self) -> std::sync::Arc<engine_keeper::Keeper> {
        self.engine_keeper.get_or_init(|| std::sync::Arc::new(engine_keeper::real(self))).clone()
    }

    /// Starts the background work of the groups bob-core runs (off by default: nothing starts unless its group is
    /// named): the routines' minute look ("routines-run"), the engine keeper ("engine-keeper") and the model
    /// shop's start ("model-writes").
    pub fn start_groups(&self, groups: &[String]) {
        *self.groups.lock().unwrap() = groups.to_vec();
        people::at_start(self);
        let on = |g: &str| groups.iter().any(|x| x == g);
        if on("routines-run") {
            routine_run::start(self);
        }
        if on("engine-keeper") {
            engine_keeper::start(self);
        }
        if on("model-writes") {
            models::start(self);
        }
        if on("harness") {
            harness_routes::start(self);
        }
        if on("rooms-live") {
            bots::start(self);
        }
    }

    /// Stops the brain's background work and waits for it to end, and lets go of the small brain's engine.
    pub fn stop(&self) {
        self.loops.stop();
        bots::stop(self);
        if self.groups.lock().unwrap().iter().any(|g| g == "harness") {
            harness_routes::end(self);
        }
        if let Some(r) = self.routines.get() {
            r.engines.beside.stop();
        }
    }

    pub fn twin(&self) -> Brain {
        Brain { home: self.home.clone(), machine: self.machine.clone(), engine: self.engine.clone(), outside: self.outside.clone(), agent: self.agent.clone(), agent_engine: self.agent_engine, fetch: self.fetch.clone(), mail: self.mail.clone(), shop: self.shop.clone(), keeper: self.keeper.clone(), box_cache: self.box_cache.clone(), voices: self.voices.clone(), last_activity: self.last_activity.clone(), loops: self.loops.clone(), routines: self.routines.clone(), engine_keeper: self.engine_keeper.clone(), lab: self.lab.clone(), groups: self.groups.clone(), bots: self.bots.clone(), door: self.door.clone(), mesh: self.mesh.clone(), cards: self.cards.clone(), net_links: self.net_links.clone(), pairing: self.pairing.clone(), lenders: self.lenders.clone(), mesh_files: self.mesh_files.clone() }
    }

    /// Bob's settings as Node holds them in memory (cfg): src/config.js loadConfig ported in config.rs, with
    /// inn/bob/settings.json checked, given its new defaults and merged over config.json. Read fresh on every call,
    /// since Node may save a change at any moment. Nothing is written; secrets are left out.
    pub fn cfg(&self) -> Value {
        config::load(&self.home, &self.machine)
    }

    /// Whether Rust may answer now. With no Node behind bob-core the lock and the people are this brain's own
    /// (people.rs `door`), so it always may. With one, while a passcode lock or people's profiles are set up, Node's
    /// door (its lock page, 401s, and each person's own chats) decides, so every request goes to Node. Read fresh each
    /// time, since Node may change either. settings.json wins over config.json, as mergeSettings does.
    pub fn may_answer(&self) -> bool {
        if people::owns_the_door(self) {
            return true;
        }
        let cfg = self.cfg();
        let pick = |k: &str| cfg.get(k).cloned().unwrap_or_default();
        let lock = pick("lock");
        let locked = lock.get("enabled") == Some(&Value::Bool(true)) && lock.get("wrapped").is_some_and(|w| !w.is_null() && w != &Value::Bool(false) && w != "");
        let people = pick("profiles").get("list").and_then(Value::as_array).is_some_and(|l| !l.is_empty());
        !locked && !people
    }
}

pub type Handler = fn(&Brain, &Call) -> Reply;

/// Whether a path's handler may wait on another device, a program starting or an answer from this same computer. The
/// front door has one thread for every connection, so it runs these handlers beside it; the rest are quick and run
/// one at a time. The knowledge library's too, since they may index a pack of half a million facts or read every link;
/// all but the tick box, which saves the settings.
pub fn may_wait(path: &str) -> bool {
    let knowledge = (path == "/api/knowledge" || path.starts_with("/api/knowledge/") || path.starts_with("/api/lab/sort")) && path != "/api/knowledge/packs/switch";
    knowledge || ["/api/lend/", "/api/guest/", "/api/approve", "/api/pair/", "/api/bob-net/", "/api/share-brains", "/api/net-files", "/api/spares", "/api/lock/", "/api/email-account"].iter().any(|p| path.starts_with(p))
}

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
    // Instant file search (file_index): Lightsmith's own, so Node has no such route and nothing is shadowed.
    Route { group: "find-files", method: "GET", path: "/api/core/find-files", handle: file_index::get_route },
    Route { group: "history", method: "GET", path: "/api/history", handle: history::get_history },
    Route { group: "chats", method: "GET", path: "/api/chats", handle: chats::get_chats },
    Route { group: "chats", method: "GET", path: "/api/topics", handle: chats::get_topics },
    Route { group: "chats", method: "GET", path: "/api/topics/messages", handle: chats::get_topic_messages },
    Route { group: "chats", method: "GET", path: "/api/search", handle: chats::get_search },
    Route { group: "chats", method: "GET", path: "/api/pins", handle: chats::get_pins },
    Route { group: "chats", method: "GET", path: "/api/topics/forget-preview", handle: housekeeping::get_forget_preview },
    Route { group: "settings", method: "GET", path: "/api/settings", handle: settings::handle },
    Route { group: "status", method: "GET", path: "/api/status", handle: status::status },
    Route { group: "knowledge", method: "GET", path: "/api/knowledge", handle: knowledge::get_knowledge },
    Route { group: "knowledge", method: "GET", path: "/api/knowledge/packs", handle: library::get_packs },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/import", handle: library::post_import },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/switch", handle: library::post_switch },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/remove", handle: library::post_remove },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/folder", handle: library_get::post_folder },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/meaning", handle: library_embed::post_meaning },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/facts", handle: library_facts::post_facts },
    Route { group: "knowledge", method: "GET", path: "/api/knowledge/looked-up", handle: looked_up::get_list },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/looked-up/delete", handle: looked_up::post_delete },
    Route { group: "knowledge", method: "GET", path: "/api/knowledge/lightwell", handle: lightwell::get_status },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/packs/facts/stop", handle: library_facts::post_stop },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/digest", handle: library_facts::post_digest },
    Route { group: "lab-writes", method: "GET", path: "/api/improve", handle: improve::get_improve },
    Route { group: "lab-writes", method: "POST", path: "/api/improve/schedule", handle: improve::post_schedule },
    Route { group: "lab-writes", method: "POST", path: "/api/improve/lora", handle: improve_lora::post_lora },
    Route { group: "lab-writes", method: "POST", path: "/api/improve/skill", handle: improve::post_skill },
    Route { group: "knowledge", method: "GET", path: "/api/lab/sort", handle: lightwell_sort::get_sort },
    Route { group: "knowledge", method: "POST", path: "/api/lab/sort", handle: lightwell_sort::post_sort },
    Route { group: "knowledge", method: "POST", path: "/api/lab/sort/control", handle: lightwell_sort::post_control },
    Route { group: "knowledge", method: "GET", path: "/api/knowledge/sources", handle: library_get::get_sources },
    Route { group: "knowledge", method: "POST", path: "/api/knowledge/sources/get", handle: library_get::post_get },
    Route { group: "status", method: "GET", path: "/api/brain", handle: status::brain },
    Route { group: "models", method: "GET", path: "/api/models", handle: models::get_models },
    Route { group: "models", method: "GET", path: "/api/roles", handle: models::get_roles },
    Route { group: "models", method: "GET", path: "/api/hardware", handle: models::get_hardware },
    Route { group: "models", method: "GET", path: "/api/models/caps", handle: models::get_caps },
    Route { group: "models", method: "GET", path: "/api/idle", handle: models::get_idle },
    Route { group: "models", method: "GET", path: "/api/presets", handle: brains::presets },
    Route { group: "models", method: "GET", path: "/api/cloud", handle: brains::cloud },
    Route { group: "models", method: "GET", path: "/api/cloud-brains", handle: cloud_brains::get_list },
    Route { group: "models", method: "GET", path: "/api/chat-heads", handle: chat_heads::get_heads },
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
    // Go back and Remove on Settings, Engines (engine_install.rs), cut-over: Node's engine holds the files of the build
    // it runs, and it is stopped first.
    Route { group: "engine-writes", method: "POST", path: "/api/engines/back", handle: engine_install::post_back_or_remove },
    Route { group: "engine-writes", method: "POST", path: "/api/engines/remove", handle: engine_install::post_back_or_remove },
    // Voice (voice.rs): Talk with Bob's switches and the voice samples list. They read files only (can switch on now).
    Route { group: "voice", method: "GET", path: "/api/talk", handle: voice::get_talk },
    Route { group: "voice", method: "GET", path: "/api/voice/samples", handle: voice::get_samples },
    // Bob's voice at work (voice_run.rs), cut-over: the voice worker is kept in memory by whichever side starts it.
    Route { group: "voice-run", method: "POST", path: "/api/transcribe", handle: voice_run::post_transcribe },
    Route { group: "voice-run", method: "POST", path: "/api/talk/hear", handle: voice_run::post_talk_hear },
    Route { group: "voice-run", method: "POST", path: "/api/speak", handle: voice_run::post_speak },
    Route { group: "voice-run", method: "POST", path: "/api/talk/say", handle: voice_run::post_talk_say },
    Route { group: "voice-run", method: "POST", path: "/api/voice/sample", handle: voice_run::post_voice_sample },
    // Voice writes (voice_talk.rs): Talk with Bob's switches and xAI key, and forgetting the samples made here.
    Route { group: "voice-writes", method: "POST", path: "/api/talk", handle: voice_talk::post_talk },
    Route { group: "voice-writes", method: "POST", path: "/api/voice/samples/clear", handle: voice_talk::post_samples_clear },
    // The Lab's reads (lab.rs). "lab" reads files only (can switch on now); "lab-live" also says whether Node's engine
    // has a brain loaded (cut-over: Rust gives Node's answer with none loaded).
    Route { group: "lab", method: "GET", path: "/api/lab/recipes", handle: lab::get_recipes },
    Route { group: "lab", method: "GET", path: "/api/lab/measures", handle: lab::get_measures },
    Route { group: "lab", method: "GET", path: "/api/lab/brain-scores", handle: lab::get_brain_scores },
    Route { group: "lab", method: "GET", path: "/api/lab/runs", handle: lab::get_runs },
    // Run lineage and the lesson ledger (lab_lineage.rs): Lightsmith only, no Node route; reads files only.
    Route { group: "lab", method: "GET", path: "/api/lab/lineage", handle: lab_lineage::get_lineage },
    // Model provenance: one Hugging Face look-up of public model cards when the person asks (lab_provenance.rs).
    Route { group: "lab", method: "POST", path: "/api/lab/provenance/lookup", handle: lab_provenance::post_lookup },
    Route { group: "lab", method: "GET", path: "/api/lab/specs", handle: lab_spec::get_specs },
    Route { group: "lab-live", method: "GET", path: "/api/lab/learn", handle: lab::get_learn },
    Route { group: "lab-live", method: "GET", path: "/api/lab/guard", handle: lab::get_guard },
    Route { group: "lab-live", method: "GET", path: "/api/lab/lessons", handle: lab::get_lessons },
    // The Diffusion page (lab_pages.rs), cut-over: what is writing now is Node's memory, and Node lists the brains it
    // found at start.
    Route { group: "lab-live", method: "GET", path: "/api/lab/diffusion", handle: lab_pages::get_diffusion },
    // The Hands page (hands.rs). Cut-over: what is running, the made-tools sandbox check and the started connected apps
    // are Node's memory (Rust gives a Bob that has started nothing).
    Route { group: "hands", method: "GET", path: "/api/hands", handle: hands::get_hands },
    Route { group: "hands", method: "POST", path: "/api/hands/hold", handle: agent::live::post_hands_hold },
    // The Tools page's clicks on tool packs and on the tools the Maker made (hands-routes.js).
    Route { group: "hands", method: "POST", path: "/api/hands/packs", handle: hands::post_packs },
    Route { group: "hands", method: "POST", path: "/api/hands/pwned", handle: hands_routes::post_pwned },
    Route { group: "hands", method: "POST", path: "/api/hands/mytools", handle: hands::post_mytools },
    Route { group: "hands", method: "POST", path: "/api/hands/sandbox", handle: hands::post_sandbox },
    // The Hands page's other clicks (hands_routes.rs, from hands-routes.js): settings (the folders ticked for chat),
    // Stop on a running command, Undo of a file job, recipes and connected apps.
    Route { group: "hands", method: "POST", path: "/api/hands/settings", handle: hands_routes::post_settings },
    Route { group: "hands", method: "POST", path: "/api/hands/stop", handle: hands_routes::post_stop },
    Route { group: "hands", method: "POST", path: "/api/hands/undo", handle: hands_routes::post_undo },
    Route { group: "hands", method: "POST", path: "/api/hands/recipes", handle: hands_routes::post_recipes },
    Route { group: "hands", method: "POST", path: "/api/hands/run-recipe", handle: hands_routes::post_run_recipe },
    Route { group: "hands", method: "POST", path: "/api/hands/mcp", handle: hands_routes::post_mcp },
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
    // The Lab's POST jobs that read and write only the Lab's files (lab_jobs.rs): saving a recipe, Save, Compare, the
    // Lab's engine pick, the Forge's start switch, your own packs and a Challenges run's log.
    Route { group: "lab-writes", method: "POST", path: "/api/lab/recipe", handle: lab_jobs::recipe },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/save", handle: lab_jobs::save },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/compare", handle: lab_jobs::compare },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/engine", handle: lab_jobs::engine },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/forge/allow", handle: lab_jobs::forge_allow },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/mypack/import", handle: lab_jobs::mypack_import },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/benchmarks/import", handle: lab_bench_import::post_import },
    Route { group: "lab-writes", method: "GET", path: "/api/lab/benchmarks/sets", handle: lab_bench_import::get_sets },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/mypack/delete", handle: lab_jobs::mypack_delete },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/challenge/log", handle: lab_jobs::challenge_log },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/set", handle: lab_jobs::set_view },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/set/remove", handle: lab_jobs::set_remove },
    // The lesson filter, hand review and never-train mark (lab_filter.rs): Lightsmith only, no Node counterpart.
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials", handle: lab_dials::view },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/estimate", handle: lab_dials::estimate },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/clear", handle: lab_dials::clear },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/name", handle: lab_dials::name },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/fill", handle: lab_dials_run::fill },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/drift", handle: lab_dials_run::drift },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/jobs", handle: lab_dials_run::jobs },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/save", handle: lab_dials_run::save },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/sweep/plan", handle: lab_dials_run::sweep_plan },
    Route { group: "lab-dials", method: "POST", path: "/api/lab/dials/sweep", handle: lab_dials_run::sweep },
    Route { group: "lab-filter", method: "POST", path: "/api/lab/filter", handle: lab_filter::filter },
    Route { group: "lab-filter", method: "POST", path: "/api/lab/filter/mark", handle: lab_filter::mark },
    Route { group: "lab-filter", method: "POST", path: "/api/lab/filter/never-train", handle: lab_filter::never_train_route },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/ladder/delete", handle: lab_jobs::ladder_delete },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/use", handle: lab_jobs::use_run },
    // Stopping the Lab's jobs (lab_jobs.rs), cut-over: the Lab's job and Peek inside's engine are Node's memory, and a
    // running step is a program Node started (stopping one answers 501 by name).
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/start", handle: lab_run::start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/stop", handle: lab_run::stop },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/challenge", handle: lab_challenge::start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/ladder", handle: lab_ladder::start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/ladder/ask", handle: lab_ladder::ask },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/heal", handle: lab_heal::start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/wicktrim", handle: lab_wicktrim::start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/wordtable", handle: lab_table::start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/wordtable/compare", handle: lab_table::compare_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/set/export", handle: lab_export::set_export },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/home/start", handle: lab_home_run::home_start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/refusals/try", handle: lab_home_run::refusals_try },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/build/survey", handle: lab_survey::build_survey },
    // The lesson writer and Teach it from my mistakes (lab_write.rs): a teacher brain on the Lab's own server.
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/write", handle: lab_write::write_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/mistakes", handle: lab_write::mistakes_route },
    // The lesson builder (lab_build.rs): lessons from the person's own files, the whole set or the twelve samples.
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/build", handle: lab_build::build_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/build/sample", handle: lab_build::sample_route },
    // Teach it (lab_teach.rs): the plan, teaching here with the Trainer pack, the rented Forge plan, Use in Bob, and
    // getting or removing the Trainer pack.
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/teach/plan", handle: lab_teach::teach_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/teach/start", handle: lab_teach::teach_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/teach/rented", handle: lab_teach::teach_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/teach/use", handle: lab_teach::teach_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/teach/trainer", handle: lab_teach::teach_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/teach/trainer/remove", handle: lab_teach::teach_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/queue", handle: lab_queue::queue_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/peek/stop", handle: lab_peek::peek_stop },
    // Peek inside's questions on a held Brain Engine, the expert switch in the brain file, and the usage map's job
    // (lab_peek.rs).
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/peek/ask", handle: lab_peek::peek_ask },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/peek/switch", handle: lab_peek::peek_switch },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/usage/start", handle: lab_peek::usage_start },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/step/stop", handle: lab_steps::step_stop },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/protocol/stop", handle: lab_steps::protocol_stop },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/step/run", handle: lab_steps::step_run_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/protocol/run", handle: lab_steps::protocol_run },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/pipeline/go", handle: lab_steps::pipeline_go_route },
    // The Forge console (lab_console.rs, its relay lab_console_relay.rs, its rentals lab_console_rent.rs), cut-over with
    // the Lab's jobs: the record, the model loaded here, the relay, the running command and the Chat are held by the
    // Lab in memory, as Node holds them. Reading is open to any device (paths hidden); everything else is this
    // computer only. Nothing here rents: Open rental writes a plan and hands back the purchase card.
    Route { group: "lab-jobs", method: "GET", path: "/api/lab/console", handle: lab_console::get_view },
    Route { group: "lab-jobs", method: "GET", path: "/api/lab/console/choices", handle: lab_console::get_choices },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/allow", handle: lab_console::post_allow },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/send", handle: lab_console::post_send },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/stop", handle: lab_console::post_stop },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/setup", handle: lab_console::post_setup },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/newchat", handle: lab_console::post_newchat },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/answer", handle: lab_console::post_answer },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/tojob", handle: lab_console::post_tojob },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/load", handle: lab_console::post_load },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/rental/plan", handle: lab_console::post_rental_plan },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/rental/end", handle: lab_console::post_rental_end },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/rentals", handle: lab_console::post_rentals },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/rental/takeover", handle: lab_console::post_takeover },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/rental/endpod", handle: lab_console::post_endpod },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/usebob", handle: lab_console::post_usebob },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/decide", handle: lab_console::post_decide },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/hold", handle: lab_console::post_hold },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/clear", handle: lab_console::post_clear },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/console/button", handle: lab_console::post_button },
    // The Forge tab (forge.rs): the ways to make a brain, the Forge's past runs and brains, the lesson library's parts,
    // and the purchase card, from files (can switch on now; a run started from the Lab whose process is on record
    // answers 501). Writing a plan and saving it are cut-over (its start switch is lab_jobs.rs).
    Route { group: "forge", method: "GET", path: "/api/lab/forge", handle: forge::get_forge },
    Route { group: "forge", method: "POST", path: "/api/lab/forge/card", handle: forge::post_card },
    // The rental watchdog's own files (forge_ways.rs): download floor, quiet stop, why a run stopped. New in Lightsmith.
    Route { group: "forge", method: "GET", path: "/api/lab/forge/watchdog", handle: forge_ways::get_watchdog },
    // The Forge tab's Hugging Face look-up (lab_hf.rs): a repo's public card, read only.
    Route { group: "forge", method: "POST", path: "/api/lab/forge/hf", handle: lab_hf::forge_hf },
    // Lightsmith-only: every model family and which ways the Forge can train it (lab_train.rs).
    Route { group: "forge", method: "GET", path: "/api/lab/train-families", handle: lab_train::get_families },
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/plan", handle: forge::post_plan },
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/save", handle: forge::post_save },
    // Starting and stopping a run from Lightsmith's own Lab (forge_run.rs): the purchase card's press, and Stop.
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/start", handle: forge_run::post_start },
    Route { group: "forge-writes", method: "POST", path: "/api/lab/forge/stop", handle: forge_run::post_stop },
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
    // Big open models on RunPod serverless with Lamplight (Lightsmith's own; off by default).
    Route { group: "serverless", method: "GET", path: "/api/serverless", handle: serverless::get_view },
    Route { group: "serverless", method: "POST", path: "/api/serverless/wake", handle: serverless::post_wake },
    Route { group: "serverless", method: "POST", path: "/api/serverless/status", handle: serverless::post_status },
    Route { group: "serverless", method: "POST", path: "/api/serverless/create", handle: serverless::post_create },
    Route { group: "serverless", method: "POST", path: "/api/serverless/use", handle: serverless::post_use },
    // The Learn tab's experiments and Guard rails practice's sandbox turn on the brain Rust's own engine holds
    // (lab_learn.rs), and the lesson library's Add a set (lab_library_add.rs).
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/learn/*", handle: lab_learn::learn },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/guard/chat", handle: lab_learn::guard_chat },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/lessons/*", handle: lab_learn::lessons_post },
    // Teach with parents (lab_council.rs): Bob's newer Lab tool, after the recordings.
    Route { group: "lab-live", method: "GET", path: "/api/lab/council", handle: lab_council::get_council },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/council/*", handle: lab_council::post_council },
    // Fit a big model (lab_fit.rs), the same.
    Route { group: "lab-live", method: "GET", path: "/api/lab/fit", handle: lab_fit::get_fit },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/fit/*", handle: lab_fit::post_fit },
    // Before and after maps (lab_maps.rs), the same.
    Route { group: "lab-live", method: "GET", path: "/api/lab/maps", handle: lab_maps::get_maps },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/maps/*", handle: lab_maps::post_maps },
    // Rented jobs (lab_rent.rs), the same.
    Route { group: "lab-live", method: "GET", path: "/api/lab/rent", handle: lab_rent::get_rent },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/rent/*", handle: lab_rent::post_rent },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/plus/*", handle: lab_play::pages_post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/watch/*", handle: lab_play::pages_post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/best/plan", handle: lab_best::best_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/best/start", handle: lab_best::best_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/best/use", handle: lab_best::best_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/best/parts", handle: lab_best::best_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/library/add", handle: lab_library_add::library_add },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/match", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/check", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/attach", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/try", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/measure", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/noeyes", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/plan", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/save", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/lessons", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/senses/forget", handle: lab_senses::senses_route },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/turbo/*", handle: lab_play::pages_post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/context/*", handle: lab_play::pages_post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/diffusion/try", handle: lab_diffusion::post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/diffusion/stop", handle: lab_diffusion::post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/full/look", handle: lab_full::post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/full/get", handle: lab_full::post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/full/stop", handle: lab_full::post },
    Route { group: "lab-jobs", method: "POST", path: "/api/lab/full/add", handle: lab_full::post },
    // The Lab's plans (lab_plans.rs): what a job would do and what stands in its way, from the brain files, the lesson
    // sets and the Forge. Cut-over (group "lab-plans"): the estimate reads the run list Node holds in memory, and the
    // plans go with the jobs they plan.
    Route { group: "lab-plans", method: "POST", path: "/api/lab/plan", handle: lab_plans::plan },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/estimate", handle: lab_plans::estimate },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/write/plan", handle: lab_plans::write_plan },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/build/plan", handle: lab_plans::build_plan },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/ladder/plan", handle: lab_plans::ladder_plan },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/heal/plan", handle: lab_heal::plan_route },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/wicktrim/plan", handle: lab_wicktrim::plan_route },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/wordtable/plan", handle: lab_table::plan_route },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/step/check", handle: lab_plans::step_check },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/protocol/check", handle: lab_plans::protocol_check },
    // The usage map's counts read back (lab_usage.rs): the lists, Peek inside's map and the cut recipes. Cut-over: Peek
    // inside's live switch reads what Node learned from its last question. A recipe built from the usage map writes its
    // keep file and Keep only these writes one, so those two go with the Lab's other writes.
    Route { group: "lab-plans", method: "POST", path: "/api/lab/usage", handle: lab_usage::usage },
    Route { group: "lab-plans", method: "POST", path: "/api/lab/peek", handle: lab_usage::peek },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/recipes/apply", handle: lab_usage::recipes_apply },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/peek/keep", handle: lab_usage::peek_keep },
    // The Forge's home ways planned here (lab_home.rs: mix, stack, take out the refusal habit; the making stays with
    // Node) and Guard rails practice's Save as lesson (lab_guard.rs), which appends to the person's own lesson set.
    Route { group: "lab-plans", method: "POST", path: "/api/lab/home/plan", handle: lab_home::home_plan },
    Route { group: "lab-writes", method: "POST", path: "/api/lab/guard/save", handle: lab_guard::guard_save },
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
    Route { group: "helpers", method: "POST", path: "/api/howtos/answer", handle: helpers::post_howtos_answer },
    Route { group: "helpers", method: "POST", path: "/api/howtos/edit", handle: helpers::post_howtos_edit },
    Route { group: "helpers", method: "POST", path: "/api/howtos/delete", handle: helpers::post_howtos_delete },
    Route { group: "helpers", method: "GET", path: "/api/own-kit", handle: helpers::get_own_kit },
    Route { group: "helpers", method: "GET", path: "/api/adventure/journey/trophies", handle: helpers::get_trophies },
    // Saved prompts and honesty scores (helpers.rs), cut-over: canPick is Bob's own window's file picker (Electron, in
    // Node's memory), and Node reads honesty.json once and keeps it.
    Route { group: "prompts", method: "GET", path: "/api/prompts", handle: helpers::get_prompts },
    Route { group: "prompts", method: "GET", path: "/api/honesty", handle: helpers::get_honesty },
    // The reference shelf (refs.rs): files only (can switch on now). Node also writes a size it had to read from a
    // picture into refs.json while answering; Rust reads it again each time, so the answer is the same.
    Route { group: "refs", method: "GET", path: "/api/refs", handle: refs::get_refs },
    // A picture onto the shelf (a chat attachment, kind "chat"), and the shelf's pictures themselves (refs-routes.js).
    Route { group: "refs", method: "POST", path: "/api/refs", handle: refs::post_refs },
    Route { group: "refs", method: "GET", path: "/refs/*", handle: refs::get_ref_file },
    // The safety pages (safety.rs): files only (can switch on now). Rust answers only while the passcode lock is off,
    // so the lock reads give Node's answer for a lock that is off. Node's GET /api/quarantine also writes a new
    // reviewer's name to the clan roll; Rust works out the same name and writes nothing.
    Route { group: "safety", method: "GET", path: "/api/phone-access", handle: phone::get_phone },
    Route { group: "safety", method: "POST", path: "/api/phone-access", handle: phone::post_phone },
    Route { group: "safety", method: "POST", path: "/api/phone-access/firewall", handle: phone::post_firewall },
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
    // The safety pages' writes (safety_routes.rs), cut-over: Node holds the lock's key and windows, the locked box and
    // the settings in memory. Quarantine on and off, release; the passcode lock and Lock my chats and memory; Locked
    // secrets' keys; Private web.
    Route { group: "safety-writes", method: "POST", path: "/api/quarantine/settings", handle: safety_routes::post_quarantine_settings },
    Route { group: "safety-writes", method: "POST", path: "/api/quarantine/release", handle: safety_routes::post_quarantine_release },
    Route { group: "safety-writes", method: "POST", path: "/api/quarantine/*", handle: safety_routes::quarantine_other },
    Route { group: "safety-writes", method: "POST", path: "/api/lock", handle: safety_routes::post_lock },
    Route { group: "safety-writes", method: "POST", path: "/api/lock/now", handle: safety_routes::post_lock_now },
    // Ways back in after a forgotten passcode (lock_reset.rs). The spare/ ones are for the owner's other devices.
    Route { group: "safety", method: "GET", path: "/api/lock/reset", handle: lock_reset::get_reset },
    Route { group: "safety", method: "GET", path: "/api/spares", handle: lock_reset::get_spares },
    Route { group: "safety", method: "GET", path: "/api/lock/spare/asking", handle: lock_reset::get_spare_asking },
    Route { group: "safety-writes", method: "POST", path: "/api/lock/reset", handle: lock_reset::post_reset },
    Route { group: "safety-writes", method: "POST", path: "/api/spares", handle: lock_reset::post_spares },
    Route { group: "safety-writes", method: "POST", path: "/api/lock/spare/pickup", handle: lock_reset::post_spare_pickup },
    Route { group: "safety-writes", method: "POST", path: "/api/lock/spare/give", handle: lock_reset::post_spare_give },
    Route { group: "safety-writes", method: "GET", path: "/api/secrets", handle: safety_routes::get_secrets },
    Route { group: "safety-writes", method: "POST", path: "/api/secrets", handle: safety_routes::post_secrets },
    Route { group: "safety-writes", method: "POST", path: "/api/private-web", handle: safety_routes::post_private_web },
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
    // The Routines Hand's editor and Settings row (routines.rs). Cut-over: GET reads the routine files but also deletes
    // run records past the newest 50, as Node does, and Node keeps the runs going in memory; the writes are Node's
    // until it leaves. Running a routine is not ported (501).
    // Running routines (routine_run.rs), cut-over: Run now, Test, Stop, the runs going and the once-a-minute look at
    // what starts each routine are held in memory by whichever side runs them. Listed first, so with this group on it
    // answers /api/routines in place of the "routines" group (whose store and checks it uses).
    Route { group: "routines-run", method: "GET", path: "/api/routines", handle: routine_run::get_routines },
    Route { group: "routines-run", method: "POST", path: "/api/routines", handle: routine_run::post_routines },
    Route { group: "routines", method: "GET", path: "/api/routines", handle: routines::get_routines },
    Route { group: "routines", method: "POST", path: "/api/routines", handle: routines::post_routines },
    Route { group: "everyday", method: "GET", path: "/api/everyday/today", handle: everyday::get_today },
    Route { group: "everyday", method: "GET", path: "/api/everyday/profiles", handle: everyday::get_profiles },
    Route { group: "everyday", method: "GET", path: "/api/everyday/spending", handle: everyday::get_spending },
    Route { group: "everyday", method: "GET", path: "/api/everyday/spending.csv", handle: everyday::get_spending_csv },
    Route { group: "everyday", method: "GET", path: "/api/checkins", handle: everyday::get_checkins },
    Route { group: "everyday", method: "GET", path: "/api/weekly", handle: everyday::get_weekly },
    Route { group: "everyday-live", method: "GET", path: "/api/everyday/focus", handle: everyday::get_focus },
    // Slice 10: harness and this-computer writes (harness_routes.rs, computer_routes.rs). Cut-over groups.
    Route { group: "harness", method: "GET", path: "/api/harness", handle: harness_routes::get_harness },
    Route { group: "harness", method: "POST", path: "/api/harness", handle: harness_routes::post_harness },
    Route { group: "harness", method: "POST", path: "/api/harness/show", handle: harness_routes::post_show },
    Route { group: "harness", method: "POST", path: "/api/harness/clear", handle: harness_routes::post_clear },
    Route { group: "harness", method: "GET", path: "/api/crash", handle: harness_routes::get_crash },
    Route { group: "harness", method: "GET", path: "/api/crash/report", handle: harness_routes::get_report },
    Route { group: "harness", method: "POST", path: "/api/crash", handle: harness_routes::post_crash },
    Route { group: "harness", method: "GET", path: "/api/quiet", handle: harness_routes::get_quiet },
    Route { group: "harness", method: "GET", path: "/api/health", handle: health::get_health },
    Route { group: "harness", method: "POST", path: "/api/health", handle: health::post_health },
    Route { group: "harness", method: "POST", path: "/api/guest", handle: harness_routes::post_guest },
    Route { group: "everyday-writes", method: "POST", path: "/api/everyday/spending", handle: computer_routes::post_spending },
    Route { group: "everyday-writes", method: "POST", path: "/api/everyday/seen", handle: computer_routes::post_seen },
    Route { group: "everyday-writes", method: "POST", path: "/api/everyday/focus", handle: computer_routes::post_focus },
    Route { group: "everyday-writes", method: "POST", path: "/api/everyday/profiles", handle: computer_routes::post_profiles },
    Route { group: "everyday-writes", method: "POST", path: "/api/users/switch", handle: computer_routes::post_switch },
    Route { group: "everyday-writes", method: "POST", path: "/api/checkins", handle: computer_routes::post_checkins },
    Route { group: "backup-writes", method: "POST", path: "/api/backup", handle: backup::post_backup },
    Route { group: "backup-writes", method: "POST", path: "/api/backup/restart", handle: backup::post_other },
    Route { group: "backup-writes", method: "POST", path: "/api/backup/browse", handle: backup::post_other },
    Route { group: "backup-writes", method: "POST", path: "/api/backup/save", handle: backup::post_other },
    Route { group: "backup-writes", method: "POST", path: "/api/backup/pick", handle: backup::post_other },
    Route { group: "backup-writes", method: "POST", path: "/api/backup/now", handle: backup::post_other },
    Route { group: "backup-writes", method: "POST", path: "/api/backup/restore", handle: backup::post_other },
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
    Route { group: "app", method: "GET", path: "/api/backup", handle: backup::get_backup },
    Route { group: "app-live", method: "POST", path: "/api/activity", handle: app::post_activity },
    // The app shell (crates/shell/): the window, opening things, saving as, the help bundle, updates and removal. Group
    // "shell": the window's line is attached by the program that runs the brain for Lightsmith's window (bob-core at
    // the switch-over); until then each route answers as Node does without Bob's own window.
    Route { group: "shell", method: "POST", path: "/api/window-front", handle: shell::window::post_window_front },
    Route { group: "shell", method: "POST", path: "/api/window-bar", handle: shell::window::post_window_bar },
    Route { group: "shell", method: "POST", path: "/api/watchdog/restart", handle: shell::window::post_watchdog_restart },
    Route { group: "shell", method: "POST", path: "/api/quit", handle: shell::window::post_quit },
    Route { group: "shell", method: "POST", path: "/api/wake", handle: shell::window::post_wake },
    Route { group: "shell", method: "POST", path: "/api/open", handle: shell::open::post_open },
    Route { group: "shell", method: "POST", path: "/api/open-at", handle: shell::open::post_open_at },
    Route { group: "shell", method: "POST", path: "/api/clipboard", handle: shell::open::post_clipboard },
    Route { group: "shell", method: "GET", path: "/api/file/doc", handle: shell::open::get_file_doc },
    Route { group: "shell", method: "GET", path: "/api/file/pdf", handle: shell::open::get_file_pdf },
    Route { group: "shell", method: "POST", path: "/api/save-as", handle: shell::save::post_save_as },
    Route { group: "shell", method: "POST", path: "/api/diagram/save", handle: shell::save::post_diagram_save },
    Route { group: "shell", method: "GET", path: "/api/help-bundle", handle: shell::help_bundle::get_help_bundle },
    Route { group: "shell", method: "POST", path: "/api/help-bundle", handle: shell::help_bundle::post_help_bundle },
    Route { group: "shell", method: "GET", path: "/api/update/check", handle: shell::update::get_update_check },
    Route { group: "shell", method: "POST", path: "/api/update/start", handle: shell::update::post_update_start },
    Route { group: "shell", method: "POST", path: "/api/update/restart", handle: shell::update::post_update_restart },
    Route { group: "shell", method: "GET", path: "/api/uninstall", handle: shell::update::get_uninstall },
    Route { group: "shell", method: "POST", path: "/api/uninstall", handle: shell::update::post_uninstall },
    // Coding agents (shell/coding_agents.rs): adding, asking, stopping and passing work, Claude Code's hooks and one
    // agent asking another. The list itself (GET) is rooms.rs's, which shows the running list once there is one.
    Route { group: "shell", method: "POST", path: "/api/coding-agents", handle: shell::coding_agents::route },
    Route { group: "shell", method: "POST", path: "/api/coding-agents/*", handle: shell::coding_agents::route },
    // The rooms (rooms.rs), cut-over: the Telegram bridge and the coding agents are Node's memory, made at start.
    Route { group: "rooms-live", method: "GET", path: "/api/telegram", handle: bots::routes::get_telegram },
    Route { group: "rooms-live", method: "POST", path: "/api/telegram", handle: bots::routes::post_telegram },
    Route { group: "rooms-live", method: "GET", path: "/api/discord", handle: bots::routes::get_discord },
    Route { group: "rooms-live", method: "POST", path: "/api/discord", handle: bots::routes::post_discord },
    Route { group: "rooms-live", method: "GET", path: "/api/rooms/discord", handle: bots::routes::get_room },
    Route { group: "rooms-live", method: "POST", path: "/api/rooms/discord", handle: bots::routes::post_room },
    Route { group: "rooms-live", method: "GET", path: "/api/coding-agents", handle: rooms::get_coding_agents },
    Route { group: "rooms", method: "GET", path: "/api/email-account", handle: rooms::get_email_account },
    Route { group: "rooms", method: "POST", path: "/api/email-account", handle: rooms::post_email_account },
    // The agent (cut-over): the chat loop, its cards and Stop. Its events stream (GET /api/events) is bob-core's own
    // streaming route over Desk::events, switched on with this group.
    // Answer without refusing: the chat model's switch, its set-up job and Stop.
    Route { group: "agent", method: "GET", path: "/api/refusal", handle: refusal::get_view },
    Route { group: "agent", method: "POST", path: "/api/refusal/switch", handle: refusal::switch },
    Route { group: "agent", method: "POST", path: "/api/refusal/setup", handle: refusal::setup },
    Route { group: "agent", method: "POST", path: "/api/refusal/stop", handle: refusal::stop },
    Route { group: "agent", method: "POST", path: "/api/gaming-lock", handle: agent::game_switch::post_gaming_lock },
    Route { group: "agent", method: "POST", path: "/api/chat", handle: agent::live::post_chat },
    Route { group: "agent", method: "POST", path: "/api/approve", handle: agent::live::post_approve },
    Route { group: "agent", method: "POST", path: "/api/walk-key", handle: agent::walk::post_walk_key },
    Route { group: "agent", method: "POST", path: "/api/walk-run", handle: agent::walk::post_walk_run },
    Route { group: "agent", method: "POST", path: "/api/stop", handle: agent::live::post_stop },
    Route { group: "agent", method: "POST", path: "/api/stop-after", handle: agent::live::post_stop_after },
    Route { group: "agent", method: "POST", path: "/api/jobs/undo", handle: agent::live::post_jobs_undo },
    // The Schedules Hand's list in Settings (hands-schedules.js schedulesRoute): the person's click is the OK.
    // Stop everything on the Hands page: every Hand's job, app, helper and browser stops; Hands go off in Settings.
    Route { group: "agent", method: "POST", path: "/api/hands/stop-all", handle: agent::live::post_hands_stop_all },
    Route { group: "agent", method: "GET", path: "/api/hands/schedules", handle: agent::schedules_hand::get_route },
    Route { group: "agent", method: "POST", path: "/api/hands/schedules", handle: agent::schedules_hand::post_route },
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
    Route { group: "chat-writes", method: "POST", path: "/api/chats/delete", handle: chat_writes::delete_chats },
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
    // Work on repositories: Make the code copy (git clone into inn/own-code; code_copy.rs).
    Route { group: "settings-writes", method: "POST", path: "/api/self-work/copy", handle: code_copy::post },
    // The model shop's changes and the assistant presets (cut-over: Node holds its download list and settings in memory).
    Route { group: "model-writes", method: "POST", path: "/api/models/download", handle: model_writes::download },
    Route { group: "model-writes", method: "POST", path: "/api/models/role", handle: model_writes::pick },
    Route { group: "model-writes", method: "POST", path: "/api/models/use", handle: model_writes::pick },
    Route { group: "model-writes", method: "POST", path: "/api/cloud-brains/use", handle: cloud_brains::use_brain },
    Route { group: "model-writes", method: "POST", path: "/api/chat-heads", handle: chat_heads::post_heads },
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
    Route { group: "model-writes", method: "POST", path: "/api/models/find-on-drives", handle: model_find::post },
    Route { group: "model-writes", method: "POST", path: "/api/catalog-find", handle: catalog_pages::find },
    Route { group: "model-writes", method: "POST", path: "/api/catalog-added/look", handle: catalog_pages::added },
    Route { group: "model-writes", method: "POST", path: "/api/catalog-added/add", handle: catalog_pages::added },
    Route { group: "model-writes", method: "POST", path: "/api/own-models/pick", handle: own_models::pick },
    Route { group: "model-writes", method: "POST", path: "/api/own-models/inspect", handle: own_models::inspect_route },
    Route { group: "model-writes", method: "POST", path: "/api/own-models", handle: own_models::add },
    Route { group: "model-writes", method: "POST", path: "/api/own-models/remove", handle: own_models::remove },
    Route { group: "settings-writes", method: "POST", path: "/api/settings-undo", handle: settings_undo::post },
    // Mesh (Bob's Bob-Net) settings and the reads that need no other device (mesh.rs), cut-over: each device's last hello, the
    // introductions, pairings under way and a lent card are Node's memory; Rust answers as a Node that just started.
    // The routes that talk to other devices stay Node's.
    Route { group: "mesh", method: "GET", path: "/api/share-brains", handle: mesh::get_share },
    Route { group: "mesh", method: "POST", path: "/api/share-brains", handle: mesh::post_share },
    Route { group: "mesh", method: "POST", path: "/api/lend/card", handle: mesh_card::post_card },
    Route { group: "mesh", method: "GET", path: "/api/share-brains/links", handle: mesh_check::get_links },
    Route { group: "mesh", method: "GET", path: "/api/share-brains/wifi", handle: wifi_tune::get_wifi },
    Route { group: "mesh", method: "POST", path: "/api/share-brains/wifi", handle: wifi_tune::post_wifi },
    Route { group: "mesh", method: "GET", path: "/api/share-brains/link-log", handle: mesh::get_link_log },
    Route { group: "mesh", method: "GET", path: "/api/bob-net/carry-out", handle: mesh::get_carry_out },
    Route { group: "mesh", method: "GET", path: "/api/bob-net/pair", handle: mesh_pair::get_pair },
    Route { group: "mesh", method: "POST", path: "/api/bob-net/pair", handle: mesh_pair::post_pair },
    Route { group: "mesh", method: "GET", path: "/api/bob-net/find", handle: mesh_pair::get_find },
    Route { group: "mesh", method: "POST", path: "/api/bob-net/answer", handle: mesh_pair::post_answer },
    Route { group: "mesh", method: "GET", path: "/api/bob-net/tailnet", handle: mesh_pair::get_tailnet },
    Route { group: "mesh", method: "GET", path: "/api/pair/hello", handle: mesh_pair::get_hello },
    Route { group: "mesh", method: "GET", path: "/api/lend/hello", handle: mesh_lend::get_hello },
    Route { group: "mesh", method: "POST", path: "/api/lend/chat", handle: mesh_lend::post_chat },
    // Whole jobs from other devices (mesh_jobs.rs).
    Route { group: "mesh", method: "POST", path: "/api/guest/jobs", handle: mesh_jobs::post_jobs },
    Route { group: "mesh", method: "GET", path: "/api/guest/jobs/*", handle: mesh_jobs::job_route },
    Route { group: "mesh", method: "POST", path: "/api/guest/jobs/*", handle: mesh_jobs::job_route },
    Route { group: "mesh", method: "POST", path: "/api/net-chat/answer", handle: mesh_jobs::post_net_answer },
    Route { group: "mesh", method: "POST", path: "/api/pair/ask", handle: mesh_pair::post_ask },
    Route { group: "mesh", method: "POST", path: "/api/pair/status", handle: mesh_pair::post_status },
    Route { group: "mesh", method: "POST", path: "/api/pair/finish", handle: mesh_pair::post_finish },
    Route { group: "mesh", method: "GET", path: "/api/lend/powers", handle: mesh_card::get_powers },
    // Sending files, folders and models between Mesh devices (mesh_files.rs): the other device's calls, then the window's.
    Route { group: "mesh", method: "GET", path: "/api/bob-net/files/get", handle: mesh_files::device_get },
    Route { group: "mesh", method: "GET", path: "/api/bob-net/files/hash", handle: mesh_files::device_hash },
    Route { group: "mesh", method: "POST", path: "/api/bob-net/files/offer", handle: mesh_files::device_offer },
    Route { group: "mesh", method: "POST", path: "/api/bob-net/files/offer-folder", handle: mesh_files::device_offer },
    Route { group: "mesh", method: "POST", path: "/api/bob-net/files/said", handle: mesh_files::device_said },
    Route { group: "mesh", method: "POST", path: "/api/bob-net/files/stop", handle: mesh_files::device_stop },
    Route { group: "mesh", method: "GET", path: "/api/net-files", handle: mesh_files::window_view },
    Route { group: "mesh", method: "POST", path: "/api/net-files/pick", handle: mesh_files::window_pick },
    Route { group: "mesh", method: "POST", path: "/api/net-files/send", handle: mesh_files::window_send },
    Route { group: "mesh", method: "POST", path: "/api/net-files/answer", handle: mesh_files::window_act },
    Route { group: "mesh", method: "POST", path: "/api/net-files/stop", handle: mesh_files::window_act },
    Route { group: "mesh", method: "POST", path: "/api/net-files/resume", handle: mesh_files::window_act },
    Route { group: "mesh", method: "POST", path: "/api/net-files/forget", handle: mesh_files::window_act },
    // Slice 9: chat and memory writes (chat_memory/, its own module).
    Route { group: "kit-writes", method: "POST", path: "/api/prompts", handle: chat_memory::kit::post_prompts },
    Route { group: "kit-writes", method: "POST", path: "/api/refs", handle: chat_memory::kit::post_ref },
    Route { group: "kit-writes", method: "POST", path: "/api/refs/upright", handle: chat_memory::kit::post_ref_upright },
    Route { group: "kit-writes", method: "POST", path: "/api/refs/update", handle: chat_memory::kit::post_ref_change },
    Route { group: "kit-writes", method: "POST", path: "/api/refs/delete", handle: chat_memory::kit::post_ref_change },
    Route { group: "kit-writes", method: "POST", path: "/api/own-kit/delete", handle: chat_memory::kit::post_own_kit },
    Route { group: "kit-writes", method: "POST", path: "/api/own-kit/restore", handle: chat_memory::kit::post_own_kit },
    Route { group: "kit-writes", method: "POST", path: "/api/own-kit/purge", handle: chat_memory::kit::post_own_kit },
    Route { group: "memory-writes", method: "POST", path: "/api/memory/text", handle: chat_memory::memory::post_text },
    Route { group: "memory-writes", method: "GET", path: "/api/memory/sources", handle: chat_memory::memory::get_sources },
    Route { group: "memory-writes", method: "POST", path: "/api/memory/forget", handle: chat_memory::memory::post_forget },
    Route { group: "memory-writes", method: "POST", path: "/api/memory/recall", handle: chat_memory::memory::post_recall },
    Route { group: "memory-writes", method: "POST", path: "/api/digest/now", handle: chat_memory::memory::post_digest_now },
    Route { group: "chat-writes", method: "GET", path: "/api/fade", handle: chat_memory::chats::get_fade },
    Route { group: "chat-writes", method: "GET", path: "/api/amnesia", handle: chat_memory::chats::get_amnesia },
    Route { group: "chat-writes", method: "POST", path: "/api/amnesia", handle: chat_memory::chats::post_amnesia },
    Route { group: "chat-writes", method: "POST", path: "/api/chat/try", handle: chat_memory::chats::post_try },
    Route { group: "chat-writes", method: "POST", path: "/api/chat/save-test", handle: chat_memory::chats::post_save_test },
    Route { group: "chat-writes", method: "POST", path: "/api/chat/save-lesson", handle: chat_memory::lessons::post_save_lesson },
    Route { group: "chat-writes", method: "GET", path: "/api/chat-hat", handle: agent::chat_hats::get_chat_hat },
    Route { group: "chat-writes", method: "POST", path: "/api/chat-hat", handle: agent::chat_hats::post_chat_hat },
    Route { group: "chat-writes", method: "POST", path: "/api/chats/share", handle: chat_memory::chats::post_share },
    Route { group: "chat-writes", method: "POST", path: "/api/chats/look", handle: chat_memory::chats::post_look },
    Route { group: "chat-writes", method: "POST", path: "/api/chats/bring-in", handle: chat_memory::chats::post_bring_in },
    // Window leftovers (window_routes.rs, more_tools.rs): the theme for the cube and Quick view, the model downloads
    // list, the computer's folder picker, and Settings' More tools.
    Route { group: "settings", method: "GET", path: "/api/look", handle: window_routes::get_look },
    Route { group: "models", method: "GET", path: "/api/downloads", handle: window_routes::get_downloads },
    Route { group: "settings-writes", method: "POST", path: "/api/pick-folder", handle: window_routes::post_pick_folder },
    Route { group: "settings", method: "GET", path: "/api/more-tools", handle: more_tools::get },
    Route { group: "settings-writes", method: "POST", path: "/api/more-tools", handle: more_tools::post },
];

/// Groups bob-core answers whatever --rust says: routes under /api/core/ that Node never had.
pub const ALWAYS: &[&str] = &["config", "find-files"];

/// The groups that exist, for checking --rust.
/// Cut-over groups with no routes of their own: background work that starts only when bob-core runs the group
/// (Brain::start_groups), or a change to how another group's routes behave.
pub const BACKGROUND_GROUPS: &[&str] = &["engine-keeper"];

pub fn groups() -> Vec<&'static str> {
    let mut g: Vec<&str> = ROUTES.iter().map(|r| r.group).chain(BACKGROUND_GROUPS.iter().copied()).collect();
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
