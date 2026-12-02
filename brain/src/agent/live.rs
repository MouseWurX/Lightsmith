// The chat agent loop, live (PORT.md step 3b): POST /api/chat puts a job in the queue (brain-queue.js enqueue), one
// job runs at a time (pump), and its turn (brain-turns.js startTurn and run) asks the model server for real, streams
// its words to /api/events, runs the tools, waits on OK cards (/api/approve), stops on /api/stop, and saves the chat
// the way brain-chats.js saveSession does, so history.rs reads it back.
//
// The steps and the request bodies are flow.rs's (the same builder the prompt test checks byte for byte); this file
// is the `Driver` that answers them live. What isn't ported answers `Unsupported` by name and the turn ends with that
// error, never with something Node wouldn't do. tests/live.rs runs it against the scripted model server and compares
// the events and the saved chat with Bob's recordings. MAP.md lists what is left.
//
// Nothing here reads the real computer: the settings, the clock and the engine come in through `Setup`.

use super::flow::{self, Clock, Driver, Ran};
use super::guards;
use super::run_tools::{self, KEEPS_FOR_LATER, OUTSIDE_CARD_NOTE};
use super::{file_tools, jsre, together, tools};
use super::stream::{self, Fail, Wait};
use super::{unsupported, Built, Env};
use crate::{js, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// brain-words.js APPROVAL_TIMEOUT_MS: a card nobody answers in 10 minutes isn't a no; the job waits in Tasks.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(600);
/// The words a stopped turn ends with (brain-turns.js startTurn).
const STOPPED_LINE: &str = "\n\n*(Stopped.)*";
const SAID_NO: &str = "The user said no. Do not try again; say it is fine and ask what to do instead.";
/// llamacpp.js TEXT_CALL_START: a reply that starts like a tool call written as text is held back.
fn text_call_start(s: &str) -> bool {
    s.starts_with('{') || s.starts_with("```") || s.starts_with("<tool_call>") || s.starts_with("<|")
}

/// Bob's own engine as the loop sees it (brain-loading.js ensureModel, llamacpp.js).
pub trait Link: Send + Sync {
    /// Has `model` loaded with `ctx` (the chat memory the request was built for). When a load is needed, `loading` is
    /// told first, with the seconds it usually takes and the brain it replaces (if any), so the chat can say so.
    fn ensure(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String>;
    /// Whether `model` is loaded with `ctx` already (no load needed). A link that can't tell says yes.
    fn loaded(&self, _model: &str, _ctx: Option<u64>) -> bool {
        true
    }
    /// Where the engine answers.
    fn port(&self) -> u16;
    /// The chat memory the brain is loaded with (engine.currentCtx || lc.ctx || DEFAULT_CTX).
    fn ctx(&self) -> u64;
    /// How long to wait, and how often to look (stream.rs).
    fn wait(&self) -> Wait;
}

/// Lamplight through the engine port (engine/): loaded when it isn't, with the same Opts.
pub struct EngineLink {
    pub engines: Arc<crate::engine::Engines>,
    /// Bob's settings, for the engine's command line.
    pub cfg: Value,
    pub wait: Wait,
}

impl Link for EngineLink {
    fn loaded(&self, model: &str, ctx: Option<u64>) -> bool {
        self.engines.main.is_loaded(model, &crate::engine::Opts { ctx, cpu: false })
    }
    fn ensure(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        let o = crate::engine::Opts { ctx, cpu: false };
        if self.engines.main.is_loaded(model, &o) {
            return Ok(());
        }
        let from = self.engines.main.loaded().first().map(|l| l.name.clone());
        loading(self.engines.main.estimate_load(&self.cfg, model), from);
        self.engines.start(&self.cfg, model, &o).map(|_| ())
    }
    fn port(&self) -> u16 {
        self.engines.main.report().port
    }
    fn ctx(&self) -> u64 {
        self.engines.main.loaded().first().map(|l| l.ctx).unwrap_or(crate::engine::args::DEFAULT_CTX)
    }
    fn wait(&self) -> Wait {
        self.wait
    }
}

/// The events stream (/api/events): every event goes to every window listening. A window that has gone is dropped at
/// the next event.
#[derive(Clone, Default)]
pub struct Bus {
    subs: Arc<Mutex<Vec<Sender<Value>>>>,
    /// OK cards not answered yet (brain.js waitingCards): a window that opens later gets them (1.5.206).
    cards: Arc<Mutex<Vec<Value>>>,
}

impl Bus {
    pub fn subscribe(&self) -> Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        self.subs.lock().unwrap().push(tx);
        rx
    }
    pub fn send(&self, ev: Value) {
        match ev["type"].as_str() {
            Some("approval") => self.cards.lock().unwrap().push(ev.clone()),
            Some("approval-result") => self.cards.lock().unwrap().retain(|c| c["id"] != ev["id"]),
            _ => {}
        }
        self.subs.lock().unwrap().retain(|s| s.send(ev.clone()).is_ok());
    }
    /// How many windows are listening.
    pub fn listeners(&self) -> usize {
        self.subs.lock().unwrap().len()
    }
}

/// An engine that is already running on this computer (bob-core --agent-engine): nothing is loaded or swapped, the
/// replies come from whatever it holds. The /health rule still applies.
pub struct FixedLink {
    pub port: u16,
    pub wait: Wait,
}

impl Link for FixedLink {
    fn ensure(&self, _model: &str, _ctx: Option<u64>, _loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        Ok(())
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn ctx(&self) -> u64 {
        crate::engine::args::DEFAULT_CTX
    }
    fn wait(&self) -> Wait {
        self.wait
    }
}

/// The 20-second line that tells a window a quiet Bob from a stuck one (server.js, item 214).
pub const BEAT: &str = "data: {\"type\":\"beat\"}\n\n";

/// GET /api/events, written by whoever holds the connection: the opening lines, then every event as it comes, and the
/// beat after `beat` of quiet. `write` answers false once the window has gone; then the pump stops and its listener is
/// dropped from the bus at the next event.
pub fn pump_events(first: Vec<Value>, rx: Receiver<Value>, beat: Duration, write: &mut dyn FnMut(String) -> bool) {
    for ev in &first {
        if !write(sse(ev)) {
            return;
        }
    }
    let mut last = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(250).min(beat)) {
            Ok(ev) => {
                if !write(sse(&ev)) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if last.elapsed() >= beat {
                    if !write(BEAT.to_string()) {
                        return;
                    }
                    last = Instant::now();
                } else if !write(String::new()) {
                    return; // nothing to say: only asks whether the window is still there
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// One event as /api/events writes it.
pub fn sse(ev: &Value) -> String {
    format!("data: {}\n\n", serde_json::to_string(ev).unwrap_or_default())
}

// ---- ids --------------------------------------------------------------------------------------------------------

pub(crate) fn random_bytes(n: usize) -> Vec<u8> {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.extend_from_slice(&h.finish().to_le_bytes());
    }
    out.truncate(n);
    out
}

/// chats.js newMsgId: 8 hex characters.
pub fn new_msg_id() -> String {
    random_bytes(4).iter().map(|b| format!("{b:02x}")).collect()
}

/// crypto.randomUUID.
pub fn new_uuid() -> String {
    let mut b = random_bytes(16);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

// ---- the desk: queue, jobs, cards, stop ------------------------------------------------------------------------

/// What the loop needs from outside. The app passes the real computer; tests pass a temp home and fixed values.
pub struct Setup {
    /// Bob's settings and what the prompts need about the computer, read fresh for each job.
    pub env: Box<dyn Fn() -> Built<Env> + Send + Sync>,
    pub link: Arc<dyn Link>,
    /// Milliseconds since 1970: the real clock in the app.
    pub now: Box<dyn Fn() -> i64 + Send + Sync>,
    /// The time zone the turn note names.
    pub zone: String,
    /// Where chats are saved (inn/bob/sessions).
    pub sessions: PathBuf,
}

/// An answer on an OK card (brain-asking.js answerApproval).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    No,
    Yes,
    /// Allow all: the rest of the job's cards of this kind are allowed.
    All,
    /// Allow for today (commands only; on another card a plain yes).
    Today,
}

impl Answer {
    fn allowed(self) -> bool {
        self != Answer::No
    }
}

#[derive(Debug, Clone)]
struct Job {
    id: String,
    session: String,
    text: String,
    effort: String,
    /// waiting, working, done, cancelled or failed (brain-queue.js job.state).
    state: String,
    at: i64,
    started_at: Option<i64>,
    done_at: Option<i64>,
    error: Option<String>,
    /// Brain.guessKind: chat, picture, video, research, code or data.
    kind: String,
    /// job-home.js jobHome: the chat's title when the job came in, and where pictures go.
    title: String,
    folder: String,
    who: String,
    /// The copies this job handed work to (brain-hats.js runHat): the Tasks panel's steps.
    steps: Vec<Value>,
}

impl Job {
    fn waiting(&self) -> bool {
        self.state == "waiting"
    }

    /// brain-queue.js jobsView for one job.
    fn view(&self) -> Value {
        let out = self.steps.iter().find(|x| x["state"] == "in progress");
        let status = match self.state.as_str() {
            "waiting" => "queued",
            "working" if out.is_some() => "delegated",
            "working" => "in progress",
            "done" => "completed",
            s => s,
        };
        let mut v = json!({ "id": self.id, "sessionId": self.session, "kind": self.kind, "text": js::slice(&self.text, 140), "state": self.state, "status": status, "at": self.at });
        if let Some(t) = self.started_at {
            v["startedAt"] = json!(t);
        }
        if let Some(t) = self.done_at {
            v["doneAt"] = json!(t);
        }
        if let Some(e) = &self.error {
            v["error"] = json!(e);
        }
        v["pics"] = json!(0);
        v["delegatedTo"] = out.map(|o| json!({ "hat": o["hat"], "label": o["label"], "copy": o["copy"] })).unwrap_or(Value::Null);
        let from = self.steps.len().saturating_sub(8);
        v["steps"] = Value::Array(self.steps[from..].to_vec());
        v["effort"] = json!(if self.effort.is_empty() { "low" } else { self.effort.as_str() });
        v["home"] = json!({ "title": self.title, "folder": self.folder });
        v
    }

    /// The job as queue.json keeps it (brain-queue.js saveQueue writes the job objects).
    fn saved(&self) -> Value {
        let mut v = json!({ "id": self.id, "sessionId": self.session, "text": self.text, "refs": [], "state": self.state, "at": self.at, "kind": self.kind, "effort": self.effort, "home": { "chat": self.session, "title": self.title, "profile": self.who, "folder": self.folder } });
        if let Some(t) = self.started_at {
            v["startedAt"] = json!(t);
            v["steps"] = Value::Array(self.steps.clone());
        }
        if let Some(t) = self.done_at {
            v["doneAt"] = json!(t);
        }
        if let Some(e) = &self.error {
            v["error"] = json!(e);
        }
        v
    }
}

/// brain-queue.js loadQueue: queue.json as Bob left it. A job that was running when he closed is marked interrupted
/// (handoff.js interruptedNote's plain line: this port keeps no step record to name what it had started). Jobs from
/// before are kept and shown, not run: picking them up again isn't ported.
fn load_queue(setup: &Setup) -> Vec<Value> {
    let Some(file) = setup.sessions.parent().map(|d| d.join("queue.json")) else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(&file) else { return Vec::new() };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { return Vec::new() };
    list.into_iter()
        .filter(|j| j.is_object() && js::truthy(j.get("id")) && js::truthy(j.get("text")))
        .map(|mut j| {
            if j["state"] == "working" {
                j["state"] = json!("interrupted");
                j["error"] = json!("Bob was closed while this was running. Carry on picks up from where it stopped.");
            }
            j
        })
        .collect()
}

/// brain-queue.js jobsView for a job kept from queue.json.
fn kept_view(j: &Value) -> Value {
    let state = j["state"].as_str().unwrap_or("").to_string();
    let status = match state.as_str() {
        "waiting" => "queued",
        "working" => "in progress",
        "done" => "completed",
        s => s,
    };
    let mut v = json!({ "id": j["id"], "sessionId": j["sessionId"], "kind": j["kind"], "text": js::slice(j["text"].as_str().unwrap_or(""), 140), "state": state, "status": status, "at": j["at"] });
    for k in ["startedAt", "doneAt", "error"] {
        if let Some(x) = j.get(k).filter(|x| !x.is_null()) {
            v[k] = x.clone();
        }
    }
    v["pics"] = json!(j.get("refs").and_then(Value::as_array).map_or(0, Vec::len));
    v["delegatedTo"] = Value::Null;
    let steps = j.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
    v["steps"] = Value::Array(steps[steps.len().saturating_sub(8)..].to_vec());
    v["effort"] = json!(j.get("effort").and_then(Value::as_str).filter(|e| !e.is_empty()).unwrap_or("low"));
    if let Some(h) = j.get("home").filter(|h| h.is_object()) {
        v["home"] = json!({ "title": h.get("title").and_then(Value::as_str).unwrap_or(""), "folder": h.get("folder").and_then(Value::as_str).unwrap_or("") });
    }
    v
}

/// brain.js Brain.guessKind: what a message asks for, by its words.
fn guess_kind(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let has = |p: &str| jsre::test(p, "", &t);
    if has(r"\b(this|the|that|attached|my) (picture|image|photo|pic|screenshot)\b") && (has(r"\?\s*$") || has(r"^(what|who|where|which|how|why|is|are|can|does|do|describe|tell me)\b")) {
        return "chat";
    }
    if has(r"\b(video|clip|film|animate)\b") {
        return "video";
    }
    if has(r"\b(paint|draw|picture|image|illustrat|render)\b") {
        return "picture";
    }
    if has(r"\b(research|look up|find out|search|sources)\b") {
        return "research";
    }
    if has(r"\b(code|bug|function|compile|script)\b") {
        return "code";
    }
    if has(r"\b(spreadsheet|csv|table|data entry)\b") {
        return "data";
    }
    "chat"
}

#[derive(Default)]
struct State {
    queue: Vec<Job>,
    running: Option<(String, Arc<AtomicBool>)>,
    /// Each waiting card: its answer (Allow, Deny, "all" or "today"; the words typed on it: ask_user's pick).
    approvals: HashMap<String, Sender<(Answer, String)>>,
    worker: bool,
}

struct Inner {
    setup: Setup,
    bus: Bus,
    st: Mutex<State>,
    /// Bob's state as the status line shows it (brain.js setState): state, detail, model, and how a brain loads.
    status: Mutex<Value>,
    /// Jobs queue.json held from before this run that this port doesn't run (kept as they are when it is written).
    kept: Mutex<Vec<Value>>,
    /// Switches offered on a Set it up card, and when (Node's brain.offers; kept while Bob runs).
    offers: Mutex<Vec<(String, i64)>>,
}

/// The chat desk: POST /api/chat, /api/approve, /api/stop and the events. Cheap to clone; all clones share one queue.
#[derive(Clone)]
pub struct Desk {
    inner: Arc<Inner>,
}

impl Desk {
    pub fn new(setup: Setup) -> Desk {
        Desk { inner: Arc::new(Inner { kept: Mutex::new(load_queue(&setup)), setup, bus: Bus::default(), st: Mutex::new(State::default()), status: Mutex::new(json!({ "state": "idle", "detail": "", "model": null })), offers: Mutex::new(Vec::new()) }) }
    }

    pub fn subscribe(&self) -> Receiver<Value> {
        self.inner.bus.subscribe()
    }

    /// GET /api/events (server.js): Bob's state first, then the OK cards still waiting (marked replay), then the events.
    pub fn events(&self) -> (Vec<Value>, Receiver<Value>) {
        let rx = self.inner.bus.subscribe();
        let mut first = vec![{
            let mut ev = json!({ "type": "status" });
            for (k, v) in self.inner.status.lock().unwrap().as_object().cloned().unwrap_or_default() {
                ev[k] = v;
            }
            ev
        }];
        for c in self.inner.bus.cards.lock().unwrap().iter() {
            let mut c = c.clone();
            c["replay"] = json!(true);
            first.push(c);
        }
        (first, rx)
    }

    /// How many windows listen to the events.
    pub fn listeners(&self) -> usize {
        self.inner.bus.listeners()
    }

    /// The desk for a home on this computer: Bob's settings read fresh for each job, the engine Lamplight (or the one
    /// already running that bob-core was pointed at), the real clock.
    pub fn for_brain(b: &crate::Brain) -> Desk {
        let (home, machine) = (b.home.clone(), b.machine.clone());
        let cfg = b.cfg();
        let link: Arc<dyn Link> = match b.agent_engine {
            Some(port) => Arc::new(FixedLink { port, wait: Wait::default() }),
            None => Arc::new(EngineLink { engines: Arc::new(crate::engine::Engines::default()), cfg: cfg.clone(), wait: Wait::default() }),
        };
        let zone = cfg.get("timeZone").and_then(Value::as_str).filter(|z| !z.is_empty()).map(str::to_string).unwrap_or_else(|| machine.time_zone.clone());
        let sessions = home.data_dir.join("sessions");
        Desk::new(Setup {
            env: Box::new(move || {
                let cfg = crate::config::load(&home, &machine);
                let Some(free) = (machine.free_mem)() else { return unsupported("the free memory on this system (read on Linux only so far)") };
                let caps = crate::setup::capabilities(&cfg, &machine);
                let c = |k: &str| caps.get(k) == Some(&Value::Bool(true));
                let can = super::Can { hearing: c("hearing"), pictures: c("pictures"), video: c("video"), edits: c("edits"), voice: c("voice"), music: c("music"), sfx: c("sfx"), workshop: c("workshop") };
                Ok(Env { cfg, home: home.clone(), os: super::Os::from_platform(&machine.platform), home_dir: machine.home_dir.display().to_string(), ram_total: machine.total_mem.unwrap_or(0), ram_free: free, can, max_ctx: None, meaning_groups: Vec::new(), recalled: String::new() })
            }),
            link,
            now: Box::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)),
            zone,
            sessions,
        })
    }

    /// POST /api/chat { sessionId, text, effort } (server.js, brain-queue.js enqueue): { jobId, turnId, ahead }.
    pub fn chat(&self, body: &Value) -> Reply {
        let text = match body.get("text") {
            Some(Value::String(s)) => s.clone(),
            Some(v) if js::truthy(Some(v)) => text_of(v),
            _ => String::new(),
        };
        if js::trim(&text).is_empty() {
            return Reply::err(400, "empty");
        }
        for k in ["refs", "rent", "redo"] {
            if body.get(k).is_some_and(|v| js::truthy(Some(v)) && v != &json!([])) {
                return Reply::err(501, &format!("not ported yet: {k} on a chat message"));
            }
        }
        if stop_word(&text) {
            return Reply::err(501, "not ported yet: stop and wait words (stop-words.js)");
        }
        let session = body.get("sessionId").map(text_of).unwrap_or_else(|| "main".into());
        let effort = body.get("effort").map(text_of).unwrap_or_else(|| "low".into());
        let id = new_uuid();
        // job-home.js jobHome: the chat's title as it is now, and where pictures go.
        let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
        let file = self.file_of(&session);
        let title = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Vec<Value>>(t.trim_start_matches('\u{feff}')).ok()).map(|m| crate::chats::chat_title(&m.iter().collect::<Vec<_>>())).unwrap_or_default();
        let folder = [cfg.get("saveDir"), cfg.get("painterDir")].into_iter().flatten().find(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
        let effort = if ["low", "medium", "high", "extreme"].contains(&effort.as_str()) { effort } else { "low".to_string() };
        let job = Job { id: id.clone(), session, kind: guess_kind(&text).into(), text, effort, state: "waiting".into(), at: (self.inner.setup.now)(), started_at: None, done_at: None, error: None, title: js::slice(&title, 80), folder, who: super::who(&cfg), steps: Vec::new() };
        let mut st = self.inner.st.lock().unwrap();
        st.queue.push(job);
        self.save_queue(&mut st);
        let ahead = st.queue.iter().filter(|j| j.waiting() && j.id != id).count() + usize::from(st.running.is_some());
        if !st.worker {
            st.worker = true;
            let me = self.clone();
            std::thread::spawn(move || me.pump());
        }
        Reply::ok(json!({ "jobId": id, "turnId": id, "ahead": ahead }))
    }

    /// POST /api/approve { id, allow, note }: 200 when the card was waiting, 404 when it wasn't. allow is true, false,
    /// "all" (Allow all: no more cards of this kind for the rest of the job) or "today" (Allow for today: the same
    /// command in the same folder needs no card until midnight; on a card with no command it is a plain yes).
    pub fn approve(&self, body: &Value) -> Reply {
        let id = body.get("id").map(text_of).unwrap_or_default();
        let answer = match body.get("allow") {
            Some(Value::String(s)) if s == "all" => Answer::All,
            Some(Value::String(s)) if s == "today" => Answer::Today,
            a if js::truthy(a) => Answer::Yes,
            _ => Answer::No,
        };
        if body.get("rows").is_some_and(|v| !v.is_null()) {
            return Reply::err(501, "not ported yet: cards with rows to tick (plans)");
        }
        // A card with every OK of a job on it (together.js): the steps ticked. Only all or none is ported.
        if body.get("items").is_some_and(|v| v.is_array()) {
            return Reply::err(501, "not ported yet: some of the steps on a combined card ticked (items)");
        }
        let note = body.get("note").and_then(Value::as_str).unwrap_or("").to_string();
        let tx = self.inner.st.lock().unwrap().approvals.remove(&id);
        let ok = tx.is_some_and(|t| t.send((answer, note)).is_ok());
        Reply { status: if ok { 200 } else { 404 }, body: json!({ "ok": true }) }
    }

    /// POST /api/stop: the running job stops. { stopped }.
    pub fn stop(&self) -> Reply {
        let st = self.inner.st.lock().unwrap();
        let hit = st.running.as_ref().map(|(_, s)| s.store(true, Ordering::SeqCst)).is_some();
        Reply::ok(json!({ "stopped": hit }))
    }

    /// Whether a job runs or waits.
    pub fn busy(&self) -> bool {
        let st = self.inner.st.lock().unwrap();
        st.running.is_some() || st.queue.iter().any(|j| j.waiting())
    }

    /// brain.js setState: Bob's state for the status line, on the events stream (no turn id).
    fn set_state(&self, state: &str, detail: &str, model: Option<Value>, extra: Option<Value>) {
        let mut cur = self.inner.status.lock().unwrap();
        let model = model.unwrap_or_else(|| cur["model"].clone());
        let mut v = json!({ "state": state, "detail": detail, "model": model });
        for (k, x) in extra.and_then(|e| e.as_object().cloned()).unwrap_or_default() {
            v[k] = x;
        }
        *cur = v.clone();
        drop(cur);
        let mut ev = json!({ "type": "status" });
        for (k, x) in v.as_object().cloned().unwrap_or_default() {
            ev[k] = x;
        }
        self.inner.bus.send(ev);
    }

    /// brain-queue.js saveQueue: queue.json written (finished jobs kept a week, at most 200), then the queue event.
    fn save_queue(&self, st: &mut State) {
        let now = (self.inner.setup.now)();
        let keep = now - 7 * 86_400_000;
        let open = |j: &Job| j.state == "waiting" || j.state == "working";
        st.queue.retain(|j| open(j) || j.done_at.unwrap_or(j.at) >= keep);
        let finished = st.queue.iter().filter(|j| !open(j)).count();
        let mut extra = finished.saturating_sub(200);
        st.queue.retain(|j| {
            if extra > 0 && !open(j) {
                extra -= 1;
                return false;
            }
            true
        });
        let kept = self.inner.kept.lock().unwrap().clone();
        let all: Vec<Value> = kept.iter().cloned().chain(st.queue.iter().map(Job::saved)).collect();
        if let Some(dir) = self.inner.setup.sessions.parent() {
            let _ = std::fs::create_dir_all(dir);
            let file = dir.join("queue.json");
            let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
            if std::fs::write(&tmp, super::file_tools::json_spaced(&Value::Array(all), 1)).is_ok() {
                let _ = std::fs::rename(&tmp, &file);
            }
        }
        let jobs: Vec<Value> = kept.iter().map(kept_view).chain(st.queue.iter().map(Job::view)).collect();
        self.inner.bus.send(json!({ "type": "queue", "jobs": jobs }));
    }

    /// A copy took part of the running job (brain-hats.js runHat), or handed it back: the Tasks panel's step.
    fn hat_step(&self, id: &str, step: Option<Value>, end: Option<&str>) {
        let now = (self.inner.setup.now)();
        let mut st = self.inner.st.lock().unwrap();
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return };
        if let Some(s) = step {
            j.steps.push(s);
        }
        if let Some(state) = end {
            if let Some(s) = j.steps.iter_mut().rev().find(|s| s["state"] == "in progress") {
                s["state"] = json!(state);
                s["doneAt"] = json!(now);
            }
        }
        self.save_queue(&mut st);
    }

    fn pump(&self) {
        loop {
            let job = {
                let mut st = self.inner.st.lock().unwrap();
                let now = (self.inner.setup.now)();
                let Some(j) = st.queue.iter_mut().find(|j| j.waiting()) else {
                    st.worker = false;
                    return;
                };
                j.state = "working".into();
                j.started_at = Some(now);
                j.steps.clear();
                let job = j.clone();
                st.running = Some((job.id.clone(), Arc::new(AtomicBool::new(false))));
                self.save_queue(&mut st);
                job
            };
            let stop = self.inner.st.lock().unwrap().running.as_ref().map(|r| r.1.clone()).unwrap();
            self.run_job(&job, &stop);
            let mut st = self.inner.st.lock().unwrap();
            st.running = None;
        }
    }

    fn file_of(&self, session: &str) -> PathBuf {
        let clean: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        self.inner.setup.sessions.join(format!("{clean}.json"))
    }

    /// brain-turns.js startTurn and run, for one job.
    fn run_job(&self, job: &Job, stop: &Arc<AtomicBool>) {
        let s = &self.inner.setup;
        let bus = self.inner.bus.clone();
        let (turn_id, session) = (job.id.clone(), job.session.clone());
        let emit = move |ev: Value| {
            let mut m: Map<String, Value> = ev.as_object().cloned().unwrap_or_default();
            m.insert("turnId".into(), json!(turn_id));
            m.insert("sessionId".into(), json!(session));
            bus.send(Value::Object(m));
        };
        let started = (s.now)();
        emit(json!({ "type": "start", "text": js::slice(&job.text, 140) }));
        // brain-run-on.js runOn: Bob is thinking (the model he last had stays on the status line).
        self.set_state("thinking", "", None, None);
        let file = self.file_of(&job.session);
        let mut msgs: Vec<Value> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
        let base = msgs.len();
        let register = |id: &str| {
            let (tx, rx) = mpsc::channel();
            self.inner.st.lock().unwrap().approvals.insert(id.to_string(), tx);
            rx
        };
        let forget = |id: &str| {
            self.inner.st.lock().unwrap().approvals.remove(id);
        };
        let env = (s.env)();
        let mut live = Live { emit: &emit, link: s.link.as_ref(), stop, register: &register, forget: &forget, now: &s.now, trace: Vec::new(), stats: None, outside_read: false, ask_id: None, env: None, model: String::new(), corrections: Vec::new(), strikes: guards::Strikes::default(), answers: together::Answers::default(), media: Vec::new(), offered: Vec::new(), session: job.session.clone(), offers: &self.inner.offers, desk: self, job: job.id.clone(), copy: String::new() };
        let mut clock = Clock { start_ms: started, step_ms: 0, sent: 0, zone: s.zone.clone() };
        let res = env.and_then(|env| {
            live.env = Some(env.clone());
            flow::turn(&env, &mut msgs, &mut Vec::new(), &job.text, &job.effort, &mut live, &mut clock)
        });
        // run()'s finally: corrected answers tried again are marked replaced, each correction is a step in "How I got
        // here" (honesty-score.js), then which message the chat shows as the answer, and the rest marked as steps.
        mark_replaced(&mut msgs[base..]);
        let label = if live.model.is_empty() { String::new() } else { brain_label(&live.model) };
        for (text, kind) in live.corrections.iter().take(6) {
            live.trace.push(correction_step(text, kind, &label));
        }
        let (shown, correction, checked, fin_at) = pick_answer(&mut msgs[base..]);
        // Saved files and things shown with show_made go with the answer as cards (at most 24).
        if !live.media.is_empty() {
            let at = fin_at.map(|i| base + i).or_else(|| msgs[base..].iter().rposition(|m| m["role"] == "assistant" && !has_calls(m)).map(|i| base + i));
            let at = at.unwrap_or_else(|| {
                msgs.push(json!({ "role": "assistant", "content": "" }));
                msgs.len() - 1
            });
            let mut list = msgs[at].get("media").and_then(Value::as_array).cloned().unwrap_or_default();
            list.extend(live.media.iter().cloned());
            list.truncate(24);
            msgs[at]["media"] = Value::Array(list);
        }
        let mut fin = json!({ "type": "final", "text": shown });
        if let Some(c) = correction {
            fin["correction"] = c;
        }
        if let Some(c) = checked.filter(|c| !c.is_empty()) {
            fin["checked"] = json!(c);
        }
        emit(fin);
        if let Err(e) = &res {
            if stop.load(Ordering::SeqCst) {
                emit(json!({ "type": "token", "text": STOPPED_LINE }));
            } else {
                let text = e.to_string();
                emit(json!({ "type": "error", "text": text }));
                if !msgs.last().is_some_and(|m| m["role"] == "assistant" && js::truthy(m.get("failed"))) {
                    msgs.push(json!({ "role": "assistant", "content": "", "correction": format!("⚠ {}", js::slice(&text, 400)), "failed": true, "at": (s.now)() }));
                }
            }
        }
        // startTurn's finally: the steps go with the answer, the chat is saved, the answer's id and the fill.
        let last_answer = |msgs: &[Value]| msgs.iter().rposition(|m| m["role"] == "assistant" && !has_calls(m) && !js::truthy(m.get("step")));
        if !live.trace.is_empty() {
            let list = Value::Array(live.trace.iter().take(MAX_TRACE).cloned().collect());
            if let Some(i) = last_answer(&msgs) {
                msgs[i]["steps"] = list.clone();
            }
            emit(json!({ "type": "steps", "list": list }));
        }
        self.save(&file, &mut msgs);
        if let Some(id) = last_answer(&msgs).and_then(|i| msgs[i].get("id").cloned()) {
            emit(json!({ "type": "answer-id", "id": id }));
        }
        if let Some((used, ctx)) = live.stats {
            if let Some(i) = last_answer(&msgs) {
                msgs[i]["fill"] = json!({ "used": used, "ctx": ctx });
                self.save(&file, &mut msgs);
            }
            emit(json!({ "type": "chat-fill", "used": used, "ctx": ctx }));
        }
        emit(json!({ "type": "done" }));
        // startTurn's finally: idle once no turn runs, then the job's end on the Tasks list.
        self.set_state("idle", "", None, None);
        let mut st = self.inner.st.lock().unwrap();
        if let Some(j) = st.queue.iter_mut().find(|j| j.id == job.id) {
            let (state, error) = match &res {
                Ok(()) => ("done", None),
                Err(_) if stop.load(Ordering::SeqCst) => ("cancelled", None),
                Err(e) => ("failed", Some(js::slice(&e.to_string(), 200))),
            };
            j.state = state.into();
            j.error = error;
            j.done_at = Some((s.now)());
            let after = if state == "done" { "completed" } else { state };
            for step in j.steps.iter_mut().filter(|x| x["state"] == "in progress") {
                step["state"] = json!(after);
            }
        }
        self.save_queue(&mut st);
    }

    /// brain-chats.js saveSession: every user and assistant message gets an id and a time, pictures stay on the
    /// shelf, and the file is written in one go.
    fn save(&self, file: &PathBuf, msgs: &mut [Value]) {
        let now = (self.inner.setup.now)();
        for m in msgs.iter_mut() {
            if m["role"] != "user" && m["role"] != "assistant" {
                continue;
            }
            if !js::truthy(m.get("id")) {
                m["id"] = json!(new_msg_id());
            }
            if !js::truthy(m.get("at")) {
                m["at"] = json!(now);
            }
        }
        // historyKeep (at least 40 messages, more for a big chat memory): Node moves older messages to the chat's older
        // file, which isn't ported. A chat that long is kept whole here rather than cut, so nothing is lost.
        let keep: Vec<Value> = msgs
            .iter()
            .map(|m| {
                let mut m = m.clone();
                if let Some(o) = m.as_object_mut() {
                    o.remove("images");
                }
                m
            })
            .collect();
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, serde_json::to_string(&keep).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
}

/// brain-words.js MAX_TRACE: steps kept with an answer.
const MAX_TRACE: usize = 40;

// ---- the routes (group "agent") ------------------------------------------------------------------------------------

/// POST /api/chat (server.js): the message goes in the queue.
pub fn post_chat(b: &crate::Brain, c: &crate::Call) -> Reply {
    b.desk().chat(c.body.as_ref().unwrap_or(&Value::Null))
}

/// POST /api/approve (server.js): an answer on a waiting card.
pub fn post_approve(b: &crate::Brain, c: &crate::Call) -> Reply {
    b.desk().approve(c.body.as_ref().unwrap_or(&Value::Null))
}

/// POST /api/stop (queue-routes.js): the running job stops.
pub fn post_stop(b: &crate::Brain, _c: &crate::Call) -> Reply {
    b.desk().stop()
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => js::string(Some(other)),
    }
}

/// stop-words.js: a whole short message like "stop" or "hold on" is acted on by the app. Not ported: such a message
/// is refused instead (see `Desk::chat`).
fn stop_word(text: &str) -> bool {
    let t = js::trim(text).to_lowercase();
    let t = t.trim_end_matches(['.', '!']);
    matches!(t, "stop" | "no no" | "hold on" | "wait" | "go on" | "pause" | "cancel" | "never mind" | "nevermind") || t.starts_with("wait ")
}

fn has_calls(m: &Value) -> bool {
    m.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

/// honesty-score.js KIND_WORDS: the kinds a correction step may name.
const KINDS: &[&str] = &["claims", "record", "switch", "setting", "sent", "looked", "number", "quote", "link", "other"];

/// honesty-score.js correctionStep: a correction as a step in "How I got here".
fn correction_step(text: &str, kind: &str, brain: &str) -> Value {
    let clip = |t: &str, n: usize| js::slice(js::trim(&js::squash_space(t)), n);
    let kind = if KINDS.contains(&kind) { kind } else { "other" };
    let mut s = json!({ "tool": "correction", "what": format!("App's note: {}", clip(text, 150)), "ok": false, "ms": 0, "chars": 0, "correction": true, "kind": kind });
    if !brain.is_empty() {
        s["brain"] = json!(clip(brain, 80));
    }
    s
}

/// honesty-score.js markReplaced: an answer with a correction that has a later answer after it was tried again.
fn mark_replaced(added: &mut [Value]) {
    let said = |m: &Value| m["role"] == "assistant" && !has_calls(m) && !js::trim(m.get("content").and_then(Value::as_str).unwrap_or("")).is_empty();
    for i in 0..added.len() {
        if !said(&added[i]) || added[i].get("correction").is_none() || js::truthy(added[i].get("replaced")) {
            continue;
        }
        if added[i + 1..].iter().any(said) {
            added[i]["replaced"] = json!(true);
        }
    }
}

/// clean-answer.js pickAnswer: the last plain answer is shown, with its correction, and the moot's minutes as `checked`;
/// anything else he wrote is a step. (A reviewer's corrected answer is refused before this.)
fn pick_answer(added: &mut [Value]) -> (String, Option<Value>, Option<String>, Option<usize>) {
    let said = |m: &Value| m["role"] == "assistant" && !js::trim(m.get("content").and_then(Value::as_str).unwrap_or("")).is_empty();
    let fin = added.iter().rposition(|m| m["role"] == "assistant" && !has_calls(m) && m.get("moot").is_none() && said(m)).or_else(|| added.iter().rposition(|m| said(m) && m.get("moot").is_none())).or_else(|| added.iter().rposition(said));
    let checked = added.iter().rev().find(|m| m.get("moot").and_then(Value::as_str) == Some("minutes") && said(m)).map(|m| m["content"].as_str().unwrap_or("").to_string());
    for (i, m) in added.iter_mut().enumerate() {
        if Some(i) == fin || m["role"] != "assistant" {
            continue;
        }
        if said(m) {
            m["step"] = json!(true);
        }
    }
    match fin {
        Some(i) => {
            if let Some(o) = added[i].as_object_mut() {
                o.remove("step");
            }
            (added[i].get("content").and_then(Value::as_str).unwrap_or("").to_string(), added[i].get("correction").filter(|c| js::truthy(Some(c))).cloned(), checked, Some(i))
        }
        None => (String::new(), None, checked, None),
    }
}

/// hands-settings.js freeOn: "Work without asking" (Settings, Hands; off by default).
fn free_on(cfg: &Value) -> bool {
    let yes = |p: &str| cfg.pointer(p) == Some(&json!(true));
    yes("/hands/enabled") && yes("/hands/free") && !yes("/hands/held")
}

/// setup-offer.js HAND_CAN: what a Hand lets Bob do, as the Set it up card says it.
fn hand_can(id: &str) -> Option<&'static str> {
    Some(match id {
        "files" => "move, copy, rename, zip and tidy files, only in the folders you tick",
        "run" => "run a command, script or program you approve",
        "schedules" => "do a job by myself at set times while I'm open",
        "apps" => "open apps and click or type in them, one approved step at a time",
        "office" => "convert files and make or change documents, spreadsheets and slides",
        "security" => "check this replicant matrix's protection, run scans and look at suspicious files without opening them",
        "maker" => "write a small new tool when none of mine fits, after you OK it on a card",
        "mcp" => "work inside apps like Unreal Engine or Blender through their MCP add-on",
        _ => return None,
    })
}

/// brain-loading.js brainLabel for the main slot: "Brain (name)", the catalogue's name when it has one.
pub fn brain_label(model: &str) -> String {
    let same = |a: &str, b: &str| {
        let n = |x: &str| if x.contains(':') { x.to_string() } else { format!("{x}:latest") };
        !a.is_empty() && !b.is_empty() && n(a) == n(b)
    };
    let nice = crate::config::catalog()["models"].as_array().into_iter().flatten().find(|m| m["ollama"].as_str().is_some_and(|o| same(o, model)) && m["name"].as_str().is_some()).and_then(|m| m["name"].as_str()).map(str::to_string);
    format!("Brain ({})", nice.unwrap_or_else(|| model.strip_suffix(":latest").unwrap_or(model).to_string()))
}

/// brain-words.js loadLine for the main brain: a load into an empty engine, or a swap.
fn load_line(model: &str, from: Option<&str>, secs: u64) -> String {
    let lc = |t: String| {
        let mut c = t.chars();
        c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    let unit = if secs == 1 { "second" } else { "seconds" };
    let now = lc(brain_label(model));
    match from {
        None => format!("Loading the {now}. Back in about {secs} {unit}."),
        Some(f) => {
            let old = lc(brain_label(f));
            let old = old.strip_prefix("brain (").map(|r| format!("main brain ({r}")).unwrap_or(old);
            format!("Swapping brains: my {old} goes out and the {now} comes in. Back in about {secs} {unit}.")
        }
    }
}

// ---- the live driver -----------------------------------------------------------------------------------------------

/// One turn's live side: the model's answers streamed, the tools run, the cards and Stop.
struct Live<'a> {
    emit: &'a dyn Fn(Value),
    link: &'a dyn Link,
    stop: &'a AtomicBool,
    register: &'a dyn Fn(&str) -> Receiver<(Answer, String)>,
    forget: &'a dyn Fn(&str),
    now: &'a (dyn Fn() -> i64 + Send + Sync),
    /// "How I got here": one line per tool step.
    trace: Vec<Value>,
    /// The last reply's tokens and the chat memory (for the meter).
    stats: Option<(u64, u64)>,
    /// A web page or file was read this turn (outside-text.js): anything that keeps something asks first.
    outside_read: bool,
    ask_id: Option<String>,
    env: Option<Env>,
    model: String,
    /// The turn's corrections (text, kind), for its record and "How I got here" (brain-turns.js honestAfter).
    corrections: Vec<(String, String)>,
    strikes: guards::Strikes,
    /// What this job was allowed or refused on cards (Allow all, the combined cards).
    answers: together::Answers,
    /// Files saved or shown this turn (made events): kept with the answer (brain-turns.js run).
    media: Vec<Value>,
    /// Set it up cards already shown this turn (brain-setup-offers.js ctx.offered).
    offered: Vec<String>,
    /// The chat this turn is in (made.json names it).
    session: String,
    /// Switches offered on a card, and when (brain-setup-offers.js pendingSwitches).
    offers: &'a Mutex<Vec<(String, i64)>>,
    /// The desk, for the status line and the job's line in Tasks.
    desk: &'a Desk,
    job: String,
    /// The copy wearing a hat now (the hat event names it).
    copy: String,
}

impl Live<'_> {
    fn emit(&self, ev: Value) {
        (self.emit)(ev)
    }

    /// brain-asking.js approve: the card (its type and id are put in here) and the answer; Stop is a no.
    fn card(&self, card: Value) -> Built<Answer> {
        let id = new_uuid();
        let rx = (self.register)(&id);
        let mut ordered = json!({ "type": "approval", "id": id });
        for (k, v) in card.as_object().cloned().unwrap_or_default() {
            ordered[k] = v;
        }
        self.desk.set_state("waiting", card["text"].as_str().unwrap_or(""), None, None);
        self.emit(ordered);
        let from = Instant::now();
        let allowed = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((v, _)) => break v,
                Err(RecvTimeoutError::Disconnected) => break Answer::No,
                Err(RecvTimeoutError::Timeout) => {
                    if self.stop.load(Ordering::SeqCst) {
                        break Answer::No;
                    }
                    if from.elapsed() > APPROVAL_TIMEOUT {
                        (self.forget)(&id);
                        self.desk.set_state("thinking", "", None, None);
                        return unsupported("a card nobody answered in 10 minutes (the job waits in Tasks for the OK)");
                    }
                }
            }
        };
        (self.forget)(&id);
        self.emit(json!({ "type": "approval-result", "id": id, "allowed": allowed.allowed() }));
        self.desk.set_state("thinking", "", None, None);
        Ok(allowed)
    }

    /// brain-asking.js askUser (item 25): one question with choices on a card. The pick (or what was typed under
    /// "Something else") goes back; no answer in 10 minutes, or Stop, and Bob carries on with his best guess.
    fn ask_user(&self, args: &Value, who: &str) -> Result<String, String> {
        let squash = |t: &str, n: usize| js::slice(js::trim(&js::squash_space(t)), n);
        let q = squash(&args.get("question").filter(|v| js::truthy(Some(v))).map(text_of).unwrap_or_default(), 300);
        let given: Vec<Value> = match args.get("choices") {
            Some(Value::Array(a)) => a.clone(),
            Some(v) if js::truthy(Some(v)) => vec![v.clone()],
            _ => Vec::new(),
        };
        let mut list: Vec<String> = Vec::new();
        for c in &given {
            let c = squash(&if c.is_null() { String::new() } else { text_of(c) }, 120);
            if !c.is_empty() && !list.contains(&c) {
                list.push(c);
            }
        }
        list.truncate(6);
        if q.is_empty() || list.len() < 2 {
            return Err("ask_user needs a question and at least 2 choices.".into());
        }
        let id = new_uuid();
        let rx = (self.register)(&id);
        self.desk.set_state("waiting", &q, None, None);
        self.emit(json!({ "type": "approval", "id": id, "text": q, "ask": { "question": q, "choices": list } }));
        let from = Instant::now();
        let said = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((v, note)) => break if v.allowed() { js::slice(js::trim(&note), 500) } else { String::new() },
                Err(RecvTimeoutError::Disconnected) => break String::new(),
                Err(RecvTimeoutError::Timeout) => {
                    if self.stop.load(Ordering::SeqCst) || from.elapsed() > APPROVAL_TIMEOUT {
                        break String::new();
                    }
                }
            }
        };
        (self.forget)(&id);
        self.emit(json!({ "type": "approval-result", "id": id, "allowed": !said.is_empty() }));
        self.desk.set_state("thinking", "", None, None);
        Ok(if said.is_empty() { format!("{who} didn't answer. Carry on with your best guess and say which you picked.") } else { format!("{who} picked: {said}") })
    }

    /// together.js askOnce: one card with every step on it. Returns how many were allowed.
    fn ask_once(&mut self, items: &[together::Item]) -> Built<usize> {
        let card = json!({ "text": together::TOGETHER_TEXT, "allowAll": false, "hand": true, "together": items.iter().map(together::Item::card).collect::<Vec<_>>() });
        let answer = self.card(card)?;
        Ok(self.answers.keep(items, answer.allowed()))
    }

    /// together.js askTogetherTool's run.
    fn ask_together(&mut self, env: &Env, args: &Value) -> Built<Result<String, String>> {
        if free_on(&env.cfg) {
            return Ok(Ok("No cards right now (\"work without asking\" is on), so just do the steps.".into()));
        }
        let steps = together::steps_of(args);
        if steps.is_empty() {
            return Ok(Ok("Error: no steps given. List each step as { tool, args }.".into()));
        }
        let items = together::gather(env, &steps, &self.answers, &file_tools::has_check)?;
        if items.is_empty() {
            return Ok(Ok("None of those steps needs an OK. Go ahead and do them.".into()));
        }
        let allowed = self.ask_once(&items)?;
        Ok(Ok(together::answer_text(&items, allowed)))
    }

    /// The made event (made.js): saved files on a card in the chat, kept with the answer (brain-turns.js media).
    fn made(&mut self, items: Vec<Value>, show: bool) {
        for x in &items {
            let url = x.get("url").cloned().unwrap_or(Value::Null);
            if js::truthy(Some(&url)) && !self.media.iter().any(|m| m["url"] == url) {
                self.media.push(json!({ "type": "file", "kind": x["kind"], "url": url, "name": x["name"], "path": x["path"] }));
            }
        }
        let mut ev = json!({ "type": "made", "items": items });
        if show {
            ev["show"] = json!(true);
        }
        self.emit(ev);
    }

    /// brain-setup-offers.js offerSetup for a setting (setup-offer.js switchFor). Things to download (NEEDS) aren't
    /// ported: the model shop isn't in Rust.
    fn offer_setup(&mut self, env: &Env, args: &Value) -> Built<Result<String, String>> {
        let who = super::who(&env.cfg);
        let what = args.get("what").map(|v| js::string(Some(v))).unwrap_or_default();
        if self.offered.contains(&what) {
            return Ok(Ok(format!("The card for this is already under the chat. Don't call offer_setup again and don't repeat what you said: if you've told {who} about the card, stop here.")));
        }
        let hand = what.strip_prefix("hand:");
        if what != "web" && what != "workshop" && hand.is_none() {
            return unsupported("offer_setup for something to download (the model shop isn't ported)");
        }
        let cfg = &env.cfg;
        let yes = |p: &str| cfg.pointer(p) == Some(&json!(true));
        let held = yes("/hands/held");
        let on = match hand {
            None if what == "web" => yes("/webSearch"),
            None => yes("/workshop/enabled"),
            Some(id) => !held && yes("/hands/enabled") && yes(&format!("/hands/{id}/on")),
        };
        if on {
            return unsupported("offer_setup for a setting that is already on (Node looks at the last failed call)");
        }
        if held && hand.is_some() {
            return unsupported("offer_setup while Hands are held");
        }
        let Some(sw) = tools::switches_off(env).into_iter().find(|s| s.key == what) else {
            return unsupported("offer_setup for a Hand this system doesn't have, or only as a trial");
        };
        let (place, can, privacy) = match hand {
            None if what == "web" => ("Settings, How Bob works", "look things up on the internet".to_string(), "Only the search words and page addresses leave your replicant matrix (your computer)."),
            None => ("Settings, Other apps", "run your ComfyUI workflows".to_string(), ""),
            Some(id) => ("Settings, Hands", hand_can(id).map(str::to_string).unwrap_or_else(|| sw.name.trim_start_matches("Let Bob use Hands, ").to_string()), ""),
        };
        let free = hand.is_some() && yes("/hands/free");
        let folders = hand == Some("files") && cfg.pointer("/hands/folders").and_then(Value::as_array).is_none_or(|a| a.is_empty());
        let id: String = random_bytes(6).iter().map(|b| format!("{b:02x}")).collect();
        self.offered.push(what.clone());
        self.offers.lock().unwrap().push((what.clone(), (self.now)()));
        self.emit(json!({ "type": "offer-setup", "id": id, "need": what, "kind": "switch", "name": sw.name, "where": place, "what": can, "privacy": privacy, "free": free, "folders": folders, "carryOn": true }));
        let then = if folders { " (then they tick folders in Settings, Hands)" } else { "" };
        Ok(Ok(format!("Not on yet: \"{}\" stays off until {who} presses Switch it on on the card under this chat{then}. Say what it does in one line; the job carries on after the press. Don't say it's on.", sw.name)))
    }
}

impl Driver for Live<'_> {
    fn asked(&mut self, user: &mut Value) {
        let id = new_msg_id();
        user["at"] = json!((self.now)());
        user["id"] = json!(id);
        self.ask_id = Some(id.clone());
        self.emit(json!({ "type": "asked", "id": id }));
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn event(&mut self, ev: Value) {
        if ev["type"] == "hat" {
            self.copy = ev["copy"].as_str().unwrap_or("").to_string();
        }
        if ev["type"] == "correction" {
            let text = ev["text"].as_str().unwrap_or("").to_string();
            if !text.is_empty() {
                // brain-turns.js: a correction with no kind of its own is 'claims' for the two claim notes.
                let kind = match ev.get("kind").and_then(Value::as_str) {
                    Some(k) if !k.is_empty() => k.to_string(),
                    _ if text == guards::CLAIM_CORRECTION || text == guards::OBSERVE_CORRECTION => "claims".into(),
                    _ => String::new(),
                };
                self.corrections.push((text, kind));
            }
        }
        self.emit(ev);
    }

    fn said(&mut self, msg: &mut Value) {
        let id = new_msg_id();
        msg["id"] = json!(id);
        msg["at"] = json!((self.now)());
        self.emit(json!({ "type": "said", "id": id }));
    }

    fn exists(&self, path: &str) -> bool {
        std::path::Path::new(path).exists()
    }

    fn struck(&self) -> Vec<String> {
        self.strikes.off.clone()
    }

    fn hat_start(&mut self, task: &str) {
        let step = json!({ "hat": "reviewer", "label": "Review", "copy": self.copy, "task": js::slice(task, 140), "state": "in progress", "at": (self.now)() });
        self.desk.hat_step(&self.job, Some(step), None);
        self.desk.set_state("busy", &format!("{} is on it (Review)", self.copy), None, None);
    }

    fn hat_end(&mut self, ok: bool) {
        let state = if ok { "completed" } else if self.stopped() { "cancelled" } else { "failed" };
        self.desk.hat_step(&self.job, None, Some(state));
    }

    fn pending(&self) -> Vec<String> {
        let now = (self.now)();
        self.offers.lock().unwrap().iter().filter(|(_, at)| now - at < 7_200_000).map(|(k, _)| k.clone()).collect()
    }

    fn reply(&mut self, body: &Value, review: bool) -> Built<Value> {
        if self.stopped() {
            return unsupported("Stopped.");
        }
        let model = body["model"].as_str().unwrap_or("").to_string();
        let ctx = body.get("max_tokens").and_then(Value::as_u64);
        if review {
            // brain-hats.js: a review brain that still has to load has its own load line and a quiet hat line.
            if !self.link.loaded(&model, ctx) {
                return unsupported("a reviewer copy whose brain has to load first (the moot's load line)");
            }
        } else {
            self.model = model.clone();
        }
        let desk = self.desk;
        let mut said = |secs: u64, from: Option<String>| {
            let line = load_line(&model, from.as_deref(), secs);
            (self.emit)(json!({ "type": "announce", "text": line, "seconds": secs }));
            // brain-loading.js ensureModel: loading, and how (into an empty engine, or a swap).
            desk.set_state("loading", &line, Some(json!(model)), Some(json!({ "mode": if from.is_some() { "swap" } else { "load" }, "from": from.clone().unwrap_or_default() })));
        };
        if self.link.ensure(&model, ctx, &mut said).is_err() {
            return unsupported("a brain that didn't load (Node's load retries and fallback brain)");
        }
        if !review {
            self.desk.set_state("thinking", "", Some(json!(model)), None);
        }
        let offered: Vec<String> = body.get("tools").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.pointer("/function/name").and_then(Value::as_str).map(str::to_string)).collect();
        let tools_on = !offered.is_empty();
        let mut content = String::new();
        let mut held: Option<bool> = None;
        let emit = self.emit;
        let mut on = |d: &str| {
            content.push_str(d);
            if !tools_on {
                emit(json!({ "type": "token", "text": d }));
            } else {
                match held {
                    None => {
                        if !js::trim(&content).is_empty() {
                            if text_call_start(content.trim_start_matches(js::is_js_space)) {
                                held = Some(true);
                            } else {
                                held = Some(false);
                                emit(json!({ "type": "token", "text": content }));
                            }
                        }
                    }
                    Some(false) => emit(json!({ "type": "token", "text": d })),
                    Some(true) => {}
                }
            }
        };
        let text = serde_json::to_string(body).unwrap_or_default();
        let got = stream::chat(self.link.port(), &text, &self.link.wait(), self.stop, &mut on);
        let got = match got {
            Ok(g) => g,
            Err(Fail::Stopped) => return unsupported("Stopped."),
            Err(Fail::Lost(why)) => return unsupported(format!("an engine that was lost mid-reply ({why}; Node loads it again and asks once more)")),
            Err(Fail::Server(why)) => return unsupported(format!("an error from the engine ({why})")),
        };
        if held == Some(true) {
            return unsupported("a reply that starts like a tool call written as text (llamacpp.js textCalls)");
        }
        if got.finish == "length" {
            return unsupported("a reply cut at the length limit");
        }
        if !got.done && got.finish.is_empty() {
            return unsupported("a reply that stopped before its end mark (Node loads the brain again and asks once more)");
        }
        if let Some(t) = &got.timings {
            let n = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
            let used = n("prompt_n") + n("cache_n") + n("predicted_n");
            if used > 0 {
                self.stats = Some((used, self.link.ctx()));
            }
        }
        let mut msg = json!({ "role": "assistant", "content": got.content });
        if !got.calls.is_empty() {
            let mut calls = Vec::new();
            for (id, name, raw) in &got.calls {
                let args: Value = if raw.is_empty() {
                    json!({})
                } else {
                    match serde_json::from_str(raw) {
                        Ok(v) => v,
                        Err(_) => return unsupported("a call whose arguments aren't JSON (loop-help.js mendCalls)"),
                    }
                };
                let Some(id) = id else { return unsupported("a call with no id from the engine (tool-kinds.js giveIds)") };
                calls.push(json!({ "id": id, "function": { "name": name, "arguments": args } }));
            }
            msg["tool_calls"] = Value::Array(calls);
        }
        Ok(msg)
    }

    /// brain-run-on.js askTogether: two or more calls in one reply that each need an OK go on one card first.
    fn together(&mut self, calls: &[Value]) -> Built<()> {
        let Some(env) = self.env.clone() else { return Ok(()) };
        if free_on(&env.cfg) {
            return Ok(());
        }
        let steps: Vec<(String, Value, String)> = calls
            .iter()
            .filter(|c| c.get("bounce").is_none())
            .map(|c| (c.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string(), c.pointer("/function/arguments").cloned().unwrap_or(json!({})), String::new()))
            .collect();
        if steps.iter().filter(|s| file_tools::has_check(&s.0)).count() < 2 {
            return Ok(());
        }
        let items = together::gather(&env, &steps, &self.answers, &file_tools::has_check)?;
        if items.len() < 2 {
            return Ok(());
        }
        self.ask_once(&items)?;
        Ok(())
    }

    fn tool(&mut self, call: &Value, _msgs: &[Value]) -> Built<Ran> {
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        let Some(env) = self.env.clone() else { return unsupported("a tool with no settings") };
        let summary = run_tools::summary(&name, &args)?;
        let look = run_tools::is_look(&name);
        let who = super::who(&env.cfg);
        // Item 200: a tool that failed five times in a row in this job isn't run again (before its line in the chat).
        if self.strikes.blocked(&name) {
            return Ok(Ran { text: guards::struck_out(&name, &who, &self.strikes.last_error(&name)), ok: None, hinted: true, ..Default::default() });
        }
        self.emit(json!({ "type": "tool", "name": name, "summary": summary }));
        let changed = |me: &Self| {
            // turn-changes.js: a tool that changes things saves the job's record inside the turn, so the turn counts as
            // changed (Node records the queue file as one of the turn's changes; see MAP.md).
            if !look {
                if let Some(a) = &me.ask_id {
                    me.emit(json!({ "type": "turn-changed", "askId": a }));
                }
            }
        };
        let declined = |me: &Self, text: &str| {
            changed(me);
            Ok(Ran { text: text.into(), ok: None, action: Some(guards::Action::new(&name, &args, true, "declined")), ..Default::default() })
        };
        // The tool's own card (its check), or the card anything that keeps something shows after outside text.
        let checked = file_tools::has_check(&name);
        let after_outside = self.outside_read;
        if checked || (after_outside && KEEPS_FOR_LATER.contains(&name.as_str())) {
            let mut need = if checked {
                match file_tools::check(&env, &name, &args)? {
                    Ok(n) => n,
                    // A check that refuses throws in Node: the call ends there, with no step in "How I got here" and
                    // nothing saved, so the turn isn't marked changed.
                    Err(why) => return Ok(Ran { text: format!("Error: {why}"), ok: Some(false), ..Default::default() }),
                }
            } else {
                None
            };
            if after_outside {
                need = match need {
                    Some(n) => Some(file_tools::Need { text: format!("{}{OUTSIDE_CARD_NOTE}", n.text), diff: n.diff }),
                    None if KEEPS_FOR_LATER.contains(&name.as_str()) => Some(file_tools::Need { text: format!("{summary}{OUTSIDE_CARD_NOTE}"), diff: None }),
                    None => None,
                };
            }
            let group = file_tools::approval_group(&name);
            if let Some(need) = need {
                if !after_outside && free_on(&env.cfg) {
                    return unsupported("\"Work without asking\" (the auto-approved line instead of a card)");
                }
                let all =group.is_some_and(|g| self.answers.all.iter().any(|a| a == g)) && !after_outside;
                if !all {
                    let earlier = if self.answers.any() { self.answers.take(&name, &args, &need) } else { None };
                    match earlier {
                        Some(together::Earlier::No) => return declined(self, "The user said no to this on the card. Do not try again; say it is fine and ask what to do instead."),
                        Some(together::Earlier::Ok) => self.emit(json!({ "type": "allowed-earlier", "text": need.text })),
                        other => {
                            let unlisted = match other {
                                Some(together::Earlier::Changed) => " (This changed since the list you saw, so Bob is asking again.)",
                                _ if !self.answers.ok.is_empty() => " (This wasn't on the list you saw.)",
                                _ => "",
                            };
                            let mut card = json!({ "text": format!("{}{unlisted}", need.text) });
                            if let Some(d) = &need.diff {
                                card["diff"] = json!(d);
                            }
                            card["allowAll"] = json!(group.is_some());
                            let answer = self.card(card)?;
                            if !answer.allowed() {
                                return declined(self, SAID_NO);
                            }
                            if let (Answer::All, Some(g)) = (answer, group) {
                                self.answers.all.push(g.to_string());
                            }
                        }
                    }
                }
            }
        }
        let started = Instant::now();
        let today = run_tools::ymd((self.now)());
        let before = if name == "edit_file" { file_tools::file_before(&args) } else { None };
        let ctx = run_tools::Ctx { env: &env, today, now: (self.now)() };
        let ran = match name.as_str() {
            "ask_user" => self.ask_user(&args, &who),
            "ask_together" => self.ask_together(&env, &args)?,
            "show_made" => {
                let (text, items) = file_tools::show_made(&env, &args, (self.now)())?;
                if !items.is_empty() {
                    self.made(items, true);
                }
                Ok(text)
            }
            "offer_setup" => self.offer_setup(&env, &args)?,
            _ => run_tools::run(&ctx, &name, &args)?,
        };
        let mut text = match ran {
            Ok(t) => t,
            Err(m) => format!("Error: {m}"),
        };
        // verify.js afterTool: a saved file is read back.
        let (ok_checked, replaced) = file_tools::after_tool(&name, &args, &text, before.as_ref())?;
        if let Some(t) = replaced {
            text = t;
        }
        let ok = ok_checked && !text.starts_with("Error:");
        let declined_now = text.starts_with("The user said no ") || text.starts_with("The user said no.");
        // Items 186-188: the turn's results in full, for the answer's checks.
        let seen = (!text.starts_with("Error:")).then(|| js::slice(&text, 100_000));
        if run_tools::is_outside(&name) && !text.starts_with("Error:") {
            text = run_tools::mark_outside(&name, &text);
            self.outside_read = true;
        }
        let action = guards::Action::new(&name, &args, ok || declined_now, &text);
        let mut hinted = false;
        if !declined_now && (ok || !guards::bad_address(&text)) && self.strikes.record(&name, ok, &text) == guards::STRIKES {
            text.push_str(&guards::strike_note(&name, &who));
            hinted = true;
        }
        let ms = started.elapsed().as_millis() as u64;
        self.trace.push(json!({ "tool": name, "what": js::slice(&summary, 160), "ok": ok, "ms": ms, "chars": js::len16(&text), "brain": js::slice(&brain_label(&self.model), 80) }));
        // Files the tool saved: on the Made by Bob list, and a card in the chat.
        if ok {
            let mut items = Vec::new();
            for p in file_tools::made_paths(&name, &text) {
                if let Some(it) = file_tools::made_add(&env, &p, &name, &self.session, (self.now)())? {
                    items.push(it);
                }
            }
            if !items.is_empty() {
                self.made(items, false);
            }
        }
        changed(self);
        Ok(Ran { text, ok: Some(ok), hinted, whole: false, action: Some(action), seen })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_go_out_one_by_one_with_the_beat_and_stop_when_the_window_goes() {
        let bus = Bus::default();
        let rx = bus.subscribe();
        bus.send(json!({ "type": "approval", "id": "c1", "text": "Save it?" }));
        bus.send(json!({ "type": "approval", "id": "c2", "text": "And this?" }));
        bus.send(json!({ "type": "approval-result", "id": "c1", "allowed": true }));
        assert_eq!(bus.cards.lock().unwrap().len(), 1, "an answered card leaves the waiting list");
        let mut got: Vec<String> = Vec::new();
        let mut write = |f: String| {
            if !f.is_empty() {
                got.push(f);
            }
            got.len() < 5
        };
        pump_events(vec![json!({ "type": "status", "state": "idle" })], rx, Duration::from_millis(30), &mut write);
        assert_eq!(got[0], "data: {\"type\":\"status\",\"state\":\"idle\"}\n\n");
        assert_eq!(got[1], sse(&json!({ "type": "approval", "id": "c1", "text": "Save it?" })));
        assert!(got[4] == BEAT, "a quiet stream gets the beat: {got:?}");
        assert_eq!(BEAT, "data: {\"type\":\"beat\"}\n\n");
        // The pump has stopped and dropped its receiver: the bus forgets that window at the next event.
        bus.send(json!({ "type": "brain" }));
        assert_eq!(bus.listeners(), 0);
    }

    #[test]
    fn ids_look_like_nodes() {
        let id = new_msg_id();
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        let u = new_uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert_ne!(new_uuid(), u);
    }

    #[test]
    fn lines_and_labels() {
        assert_eq!(brain_label("qwen3.6:27b"), "Brain (qwen3.6:27b)");
        assert_eq!(load_line("qwen3.6:27b", None, 5), "Loading the brain (qwen3.6:27b). Back in about 5 seconds.");
        assert_eq!(run_tools::ymd(0), "1970-01-01");
        assert_eq!(run_tools::ymd(1_773_480_360_000), "2026-03-14");
    }

    #[test]
    fn answer_picked_and_steps_marked() {
        let mut added = vec![json!({ "role": "user", "content": "hi" }), json!({ "role": "assistant", "content": "Looking.", "tool_calls": [{ "id": "a" }] }), json!({ "role": "tool", "content": "x" }), json!({ "role": "assistant", "content": "Done." })];
        assert_eq!(pick_answer(&mut added).0, "Done.");
        assert_eq!(added[1]["step"], json!(true));
        assert!(added[3].get("step").is_none());
    }
}
