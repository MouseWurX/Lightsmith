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
use super::{chats, file_tools, handoff, jsre, stop_words, together, tools, turn_changes};
use super::stream::{self, Fail, Wait};
use super::{unsupported, Built, Env};
use crate::{js, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod away;

/// brain-words.js APPROVAL_TIMEOUT_MS (Bob, Dec 10 2026): a card nobody answers in 3 minutes isn't a no. The step is left
/// for the person's OK, the job goes on without it, and then waits in Tasks to ask again (decisions.rs).
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(180);
/// The words a stopped turn ends with (brain-turns.js startTurn).
const STOPPED_LINE: &str = "\n\n*(Stopped.)*";
/// Bob PR 489 (Milestone 10): the note for a read already in the chat. Bob's named lines worked out from the file's size;
/// this says only what is true.
const READ_AGAIN: &str = "Already read above in this job, and the file hasn't changed since. Use what you read there.";

/// read_file's key for repeats: the full path and the piece asked for, with the file's change time. None when the path
/// can't be worked out (the tool says why itself).
fn read_key(env: &super::Env, args: &Value) -> Option<(String, Option<std::time::SystemTime>)> {
    let p = args.get("path").and_then(Value::as_str)?;
    let file = run_tools::resolve_user_path(env, p).ok().map(|f| js::resolve(&f))?;
    let t = std::fs::metadata(&file).ok()?.modified().ok();
    let piece = |k: &str| args.get(k).map(|v| js::string(Some(v))).unwrap_or_default();
    Some((format!("{}|{}|{}|{}", js::ps(&file), piece("line"), piece("part"), piece("find")), t))
}

const SAID_NO: &str = "The user said no. Do not try again; say it is fine and ask what to do instead.";

/// Bob's own engine as the loop sees it (brain-loading.js ensureModel, llamacpp.js).
/// One of your devices thinking a reply for this one (share-brains.js Lenders.pick's answer).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lent {
    pub address: String,
    pub name: String,
    pub brain: String,
    pub device: String,
}

/// Why a lent reply didn't come: `busy` when it said no before a word (the next device gets a go), `said` when part
/// of an answer was already on screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LentFail {
    pub busy: bool,
    pub why: String,
    pub said: bool,
}

/// Borrow a brain (share-brains.js Lenders, as brain-run-on.js uses it). The app's is mesh_lend.rs BrainBorrow.
pub trait Borrow: Send + Sync {
    /// The free device with room for a chat this size, skipping those already tried.
    fn pick(&self, skip: &[String], tokens: usize) -> Option<Lent>;
    /// One reply from it, tokens as they come: { role, content, tool_calls } with arguments as objects.
    fn chat(&self, lent: &Lent, messages: &[Value], tools: &[Value], on: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Value, LentFail>;
    /// The devices that would lend but have no room for a chat this size.
    fn too_big_for(&self, tokens: usize) -> Vec<String>;
    /// A line in the logbook (never the chat's words).
    fn log(&self, text: &str);
}

/// This job's borrowing: the device thinking for it now, and those already tried.
#[derive(Default)]
struct Borrowing {
    lender: Option<Lent>,
    tried: Vec<String>,
    logged: Vec<String>,
}

pub trait Link: Send + Sync {
    /// Has `model` loaded with `ctx` (the chat memory the request was built for). When a load is needed, `loading` is
    /// told first, with the seconds it usually takes and the brain it replaces (if any), so the chat can say so.
    fn ensure(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String>;
    /// ensure, on the processor when `cpu` (a session's brain that stays off the graphics card).
    fn ensure_on(&self, model: &str, ctx: Option<u64>, cpu: bool, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        let _ = cpu;
        self.ensure(model, ctx, loading)
    }
    /// Whether `model` is loaded with `ctx` already (no load needed). A link that can't tell says yes.
    fn loaded(&self, _model: &str, _ctx: Option<u64>) -> bool {
        true
    }
    /// Answer without refusing was switched for `model` (refusal.rs): the engine is told now when it can be. "live":
    /// done with the model kept. "reload": it loads again before the next message. "next-load": it isn't loaded.
    /// "no-dial": this engine can't take the saved result, so it has to be set up again.
    fn refusal_changed(&self, _cfg: &Value, _model: &str) -> &'static str {
        "next-load"
    }
    /// One-line notes from the engine launcher for the chat (a load spilled past the card, and what was done), taken
    /// once.
    fn engine_notes(&self) -> Vec<String> {
        Vec::new()
    }
    /// The brain the engine holds now and the chat memory it was loaded with, if one was asked for (llamacpp.js
    /// current and currentCtx). A link that can't tell says None, and a request sends the memory it asks for.
    fn current(&self) -> Option<(String, Option<u64>)> {
        None
    }
    /// Whether the engine picked the context size itself, whatever was asked for (Lamplight's GUPPI).
    fn sizes_itself(&self) -> bool {
        false
    }
    /// Lets go of every brain the engine holds (a Lab job needs the card). A link that holds none does nothing.
    fn unload_all(&self) {}
    /// About how many seconds loading `model` on the main server takes (llamacpp.js estimateLoad), when known.
    fn estimate(&self, _model: &str) -> Option<u64> {
        None
    }
    /// Where the engine answers.
    fn port(&self) -> u16;
    /// The chat memory the brain is loaded with (engine.currentCtx || lc.ctx || DEFAULT_CTX).
    fn ctx(&self) -> u64;
    /// How long to wait, and how often to look (stream.rs).
    fn wait(&self) -> Wait;
    /// Lets go of the brain and stops the engine (llamacpp.js stopServer), before its files are replaced. A link
    /// that doesn't start an engine has nothing to stop.
    fn stop(&self) {}
    /// Whether there is a second server beside the main one (llamacpp.js besideServer). A link without one says no,
    /// and the reviewer swaps in as before.
    fn beside_on(&self) -> bool {
        false
    }
    /// The brain the second server holds, if any.
    fn beside_current(&self) -> Option<String> {
        None
    }
    /// Has `model` loaded on the second server, on the processor, beside the main brain; `loading` is told first, as
    /// for `ensure`.
    fn ensure_beside(&self, _model: &str, _ctx: Option<u64>, _loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        Err("there is no second server here".into())
    }
    /// Where the second server answers.
    fn beside_port(&self) -> u16 {
        self.port()
    }
    /// Lets go of the second server's brain (llamacpp.js dropBeside), saying which one went.
    fn drop_beside(&self) -> Option<String> {
        None
    }
    /// A Mesh device took its graphics card back: a model running over it loads again without it.
    fn card_taken_back(&self) {}
    /// Whether the model in memory runs over other Mesh devices' cards too.
    fn spread_now(&self) -> bool {
        false
    }
    /// Whether the main brain runs on the processor (llamacpp.js currentCpu).
    fn main_on_cpu(&self) -> bool {
        false
    }
    /// brain-lanes.js besideBytes: what `model` needs in memory with its chat memory (the file and about 60 KB a
    /// token), 6 GB when its file can't be found.
    fn beside_bytes(&self, _model: &str, _ctx: Option<u64>) -> u64 {
        6 << 30
    }
}

/// Lamplight through the engine port (engine/): loaded when it isn't, with the same Opts.
pub struct EngineLink {
    pub engines: Arc<crate::engine::Engines>,
    /// Bob's settings for the engine's command line, read fresh so a model added or picked while the app is open is
    /// known at once.
    pub cfg: Box<dyn Fn() -> Value + Send + Sync>,
    pub wait: Wait,
}

impl Link for EngineLink {
    fn loaded(&self, model: &str, ctx: Option<u64>) -> bool {
        self.engines.main.is_loaded(model, &crate::engine::Opts { ctx, cpu: false, embed: false })
    }
    fn refusal_changed(&self, cfg: &Value, model: &str) -> &'static str {
        let main = &self.engines.main;
        let Some((name, ctx)) = main.current() else { return "next-load" };
        if name != model {
            return "next-load";
        }
        let cpu = main.report().cpu;
        if !main.is_loaded(model, &crate::engine::Opts { ctx, cpu, embed: false }) {
            return "reload";
        }
        if main.sync_refusal(cfg, model) { "live" } else { "no-dial" }
    }
    fn ensure(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        let o = crate::engine::Opts { ctx, cpu: false, embed: false };
        if self.engines.main.is_loaded(model, &o) {
            self.engines.main.sync_refusal(&(self.cfg)(), model);
            return Ok(());
        }
        // The same brain at another chat memory is a load, not a swap (llamacpp.js loadPlan drops nothing).
        let from = self.engines.main.loaded().first().map(|l| l.name.clone()).filter(|n| n != model);
        loading(self.engines.main.estimate_load(&(self.cfg)(), model), from);
        self.engines.start(&(self.cfg)(), model, &o)?;
        self.engines.main.sync_refusal(&(self.cfg)(), model);
        Ok(())
    }
    fn ensure_on(&self, model: &str, ctx: Option<u64>, cpu: bool, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        let o = crate::engine::Opts { ctx, cpu, embed: false };
        if self.engines.main.is_loaded(model, &o) {
            self.engines.main.sync_refusal(&(self.cfg)(), model);
            return Ok(());
        }
        let from = self.engines.main.loaded().first().map(|l| l.name.clone());
        loading(self.engines.main.estimate_load(&(self.cfg)(), model), from);
        self.engines.start(&(self.cfg)(), model, &o)?;
        self.engines.main.sync_refusal(&(self.cfg)(), model);
        Ok(())
    }
    fn current(&self) -> Option<(String, Option<u64>)> {
        self.engines.main.current()
    }
    fn sizes_itself(&self) -> bool {
        self.engines.main.sizes_itself()
    }
    fn engine_notes(&self) -> Vec<String> {
        self.engines.main.take_notes()
    }
    fn estimate(&self, model: &str) -> Option<u64> {
        Some(self.engines.main.estimate_load(&(self.cfg)(), model))
    }
    fn unload_all(&self) {
        self.engines.main.stop();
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
    fn stop(&self) {
        self.engines.main.stop();
    }
    fn beside_on(&self) -> bool {
        true
    }
    fn beside_current(&self) -> Option<String> {
        self.engines.beside.current().map(|(m, _)| m)
    }
    fn ensure_beside(&self, model: &str, ctx: Option<u64>, loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
        if self.engines.beside.is_loaded(model, &crate::engine::Opts { ctx, cpu: true, embed: false }) {
            return Ok(());
        }
        let main = self.engines.main.current().map(|(m, _)| m);
        loading(self.engines.beside.estimate_load(&(self.cfg)(), model), main);
        self.engines.start_beside(&(self.cfg)(), model, ctx).map(|_| ())
    }
    fn beside_port(&self) -> u16 {
        self.engines.beside.report().port
    }
    fn drop_beside(&self) -> Option<String> {
        let held = self.beside_current();
        if held.is_some() {
            self.engines.beside.stop();
        }
        held
    }
    fn card_taken_back(&self) {
        self.engines.main.card_taken_back();
    }
    fn spread_now(&self) -> bool {
        self.engines.main.spread_now()
    }
    fn main_on_cpu(&self) -> bool {
        self.engines.main.loaded().first().is_some_and(|l| !l.uses_card)
    }
    fn beside_bytes(&self, model: &str, ctx: Option<u64>) -> u64 {
        match crate::engine::args::resolve(&(self.cfg)(), model).ok().and_then(|f| crate::engine::parts::held_bytes(&f.gguf)) {
            Some(n) => (n as f64 * 1.1).round() as u64 + ctx.unwrap_or(32768).min(131072) * 60 * 1024,
            None => 6 << 30,
        }
    }
}

/// The events stream (/api/events): every event goes to every window listening. A window that has gone is dropped at
/// the next event.
#[derive(Clone, Default)]
pub struct Bus {
    subs: Arc<Mutex<Vec<Sender<Value>>>>,
    /// The open windows' listeners, kept apart so they can be ended when someone else signs in.
    windows: Arc<Mutex<Vec<Sender<Value>>>>,
    /// OK cards not answered yet (brain.js waitingCards): a window that opens later gets them (1.5.206).
    cards: Arc<Mutex<Vec<Value>>>,
    /// Jobs done here for other Mesh devices: each hears its own job's events.
    guests: Arc<crate::mesh_jobs::Guests>,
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
        self.windows.lock().unwrap().retain(|s| s.send(ev.clone()).is_ok());
        self.guests.watch(&ev);
    }
    /// A window's events: they end when `end_windows` is called.
    fn subscribe_window(&self) -> Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        self.windows.lock().unwrap().push(tx);
        rx
    }
    fn end_windows(&self) {
        self.windows.lock().unwrap().clear();
    }
    /// How many windows are listening.
    pub fn listeners(&self) -> usize {
        self.subs.lock().unwrap().len() + self.windows.lock().unwrap().len()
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

/// Rows that sit beside the desk's own jobs on Tasks, kept apart from them (hk-runs.js: the housekeeping rounds), and
/// what Tasks' buttons and a new message do to them. Nothing that picks, resumes or waits on jobs sees them.
pub trait Beside: Send + Sync {
    /// The rows, in the shape of the desk's own (queueView adds them after its jobs).
    fn view(&self) -> Vec<Value>;
    /// Stop on one of them (brain-queue.js cancelJob for an id that isn't a job).
    fn cancel(&self, id: &str) -> bool;
    /// Remove on one of them (removeJob for an id that isn't a job).
    fn remove(&self, id: &str) -> bool;
    /// Clear completed (clearCompleted).
    fn clear_finished(&self);
    /// A new job came in: anything asking the brain gives way at once (enqueue's housekeeper.pause()).
    fn pause(&self);
}

/// Keep order on Discord as the chat's discord_mod tool sees it (discord-mod.js modTool).
pub trait KeepOrder: Send + Sync {
    /// The card an action needs first, always shown whatever else is set; None when it needs none.
    fn card(&self, args: &Value) -> Option<String>;
    fn run(&self, args: &Value) -> String;
}

/// The model shop as the queue sees it (brain.shop): a job told to wait for its downloads starts once they are in.
pub trait Downloads: Send + Sync {
    /// Each download on the list, (id, state).
    fn states(&self) -> Vec<(String, String)>;
    /// What a download is called (shop.describe(id).name), or the id.
    fn name_of(&self, id: &str) -> String;
}

/// A Set it up card waiting for its answer (setup-offer.js SetupOffers): the switch it turns on, or the model shop's
/// plan, and the job that carries on after the press. Kept a day while Bob runs.
#[derive(Debug, Clone)]
pub struct Offer {
    pub id: String,
    pub sw: Option<String>,
    pub plan: Option<Value>,
    pub job: Option<String>,
    pub at: i64,
    /// The Add it card (folder-offer.js): the folder it adds to the Hands folders.
    pub folder: Option<String>,
}

/// SetupOffers.add: cards older than a day go first.
fn add_offer(list: &Mutex<Vec<Offer>>, o: Offer) {
    let mut l = list.lock().unwrap();
    l.retain(|x| o.at - x.at <= 86_400_000);
    l.push(o);
}

/// What came back from an OK card: the answer, the words typed, and the steps ticked on a combined card (`items`, at
/// most 200; None when the card was answered whole).
/// A card's answer: allowed or not, the note typed with it, the steps ticked on a combined card, and the rows ticked
/// on a Files card (None when it was answered whole).
type Said = (Answer, String, Option<Vec<Value>>, Option<Vec<String>>);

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

#[derive(Debug, Clone, Default)]
struct Job {
    id: String,
    session: String,
    text: String,
    effort: String,
    /// waiting, working, paused, done, cancelled, failed or interrupted (brain-queue.js job.state).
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
    /// Pause (Tasks, or a wait word): what it was paused from and when; a delay's wake-up time.
    paused_from: Option<String>,
    paused_at: Option<i64>,
    resume_at: Option<i64>,
    /// Pause pressed while it ran: the turn's end pauses it instead of marking it stopped (job.pausing).
    pausing: bool,
    /// Put aside for a game (job.parked): the turn's end puts it back in line, and it waits until Gaming ends.
    parked: bool,
    /// "Stop after this step" (a wrap word): the loop wraps up at its next step (job.stopAfter).
    stop_after: bool,
    /// Remove pressed while it ran: it leaves the list once it has stopped (job.dropAfter).
    drop_after: bool,
    /// Carrying on after a pause or a restart (handoff.js): the note the brain is told, the steps already done, the
    /// step that was cut off, whether the chat says it picks up, and how often it picked itself up.
    carry_on: Option<String>,
    before: Vec<Value>,
    cut_step: Option<Value>,
    pick_up: bool,
    resumed: u64,
    /// The job's record (handoff.js Ledger view), saved with it in queue.json.
    handoff: Option<Value>,
    /// Set it up pressed while this job's reply was still going: the note it carries on with once the reply ends
    /// (job.again).
    again: Option<String>,
    /// The downloads it waits for ({ id, ids, name }: brain-queue.js waitForDownload); pump skips it until they are in.
    after: Option<Value>,
    /// What it was last doing (meanwhile.js watch): the alarm word's line names it.
    last_step: String,
    /// Pictures the message came with (ids).
    refs: Vec<Value>,
    /// A job from an earlier run with no home (Tasks shows none).
    no_home: bool,
    /// Fields a job from an earlier run's queue.json carries that this port doesn't use: written back as they were.
    extra: Map<String, Value>,
}

/// A job's part in rented GPUs and services (brain-run-on.js job.rent, rentOk, rentAgain, ctx.rentOffered).
#[derive(Debug, Clone, Default)]
struct Rent {
    /// Asked for with the chat page's switch or a pressed card, and approved on its own card.
    want: bool,
    ok: bool,
    /// Runs again after its card was answered.
    again: bool,
    /// Another person's job never rents.
    guest: bool,
    /// The rental that waits for its card, and the one the replies come from now.
    slot: Option<Value>,
    on: Option<Value>,
    offered: bool,
    said: bool,
    /// It couldn't answer, so the rest ran here.
    fell: bool,
    /// The chat's size at the start of this run.
    tokens: usize,
}

impl Rent {
    fn of(j: &Job) -> Rent {
        let yes = |k: &str| j.extra.get(k) == Some(&Value::Bool(true));
        Rent { want: yes("rent"), ok: yes("rentOk"), again: yes("rentAgain"), guest: j.extra.contains_key("guest"), ..Rent::default() }
    }
}

/// The fields `Job::saved` writes; the rest of a loaded job's fields are kept in `extra`.
const JOB_FIELDS: &[&str] = &["id", "sessionId", "text", "refs", "state", "at", "kind", "effort", "home", "startedAt", "steps", "doneAt", "error", "pausedFrom", "pausedAt", "resumeAt", "carryOn", "before", "cutStep", "pickUp", "resumed", "handoff", "again", "after", "parked"];

impl Job {
    fn waiting(&self) -> bool {
        self.state == "waiting"
    }

    /// Being sent to another Mesh device, or waiting for one that can do it.
    fn held_away(&self, now: i64) -> bool {
        self.extra.contains_key("away") || self.extra.get("awayHold").and_then(Value::as_i64).is_some_and(|t| t > now)
    }

    /// brain-queue.js jobsView for one job.
    fn view(&self, cfg: &Value) -> Value {
        let out = self.steps.iter().find(|x| x["state"] == "in progress");
        // With another Mesh device now, or done by one.
        let away = self.extra.get("away").and_then(|a| a["name"].as_str()).filter(|_| self.state == "working");
        let by = away.or_else(|| self.extra.get("sentTo").and_then(Value::as_str).filter(|_| self.state != "waiting" && self.state != "working"));
        let guest = self.extra.get("guest").and_then(|g| g["from"].as_str());
        let status = match self.state.as_str() {
            "waiting" => "queued",
            "working" if out.is_some() || away.is_some() => "delegated",
            "working" if ["rent", "rentOk"].iter().all(|k| self.extra.get(*k) == Some(&json!(true))) && self.extra.get("ranHere") != Some(&json!(true)) => "rented",
            "working" => "in progress",
            "done" => "completed",
            s => s,
        };
        let mut v = json!({ "id": self.id, "sessionId": self.session, "kind": self.kind, "text": format!("{}{}", guest.map(|g| format!("From {g}: ")).unwrap_or_default(), js::slice(&self.text, 140)), "state": self.state, "status": status, "at": self.at });
        if let Some(t) = self.started_at {
            v["startedAt"] = json!(t);
        }
        if let Some(t) = self.done_at {
            v["doneAt"] = json!(t);
        }
        if let Some(e) = &self.error {
            v["error"] = json!(e);
        }
        v["pics"] = json!(self.refs.len());
        let sent = |n: &str| json!({ "hat": "away", "label": "another Mesh device", "copy": n, "sent": true });
        v["delegatedTo"] = away.map(sent).or_else(|| out.map(|o| json!({ "hat": o["hat"], "label": o["label"], "copy": o["copy"] }))).or_else(|| by.map(sent)).unwrap_or(Value::Null);
        let from = self.steps.len().saturating_sub(8);
        v["steps"] = Value::Array(self.steps[from..].to_vec());
        v["effort"] = json!(if self.effort.is_empty() { "low" } else { self.effort.as_str() });
        if self.waiting() && self.pick_up {
            v["pickUp"] = json!(true);
        }
        if self.waiting() && (self.parked && held_for_gaming(cfg) || waits_for_gaming(cfg, &self.kind, &self.effort)) {
            v["gaming"] = json!({ "tag": GAMING_TAG, "hint": GAMING_HINT });
        }
        if !self.no_home {
            v["home"] = json!({ "title": self.title, "folder": self.folder });
        }
        if self.state == "paused" {
            if let Some(f) = &self.paused_from {
                v["pausedFrom"] = json!(f);
            }
            if let Some(t) = self.paused_at {
                v["pausedAt"] = json!(t);
            }
        }
        v
    }

    /// The job as queue.json keeps it (brain-queue.js saveQueue writes the job objects).
    fn saved(&self) -> Value {
        let mut v = json!({ "id": self.id, "sessionId": self.session, "text": self.text, "refs": self.refs, "state": self.state, "at": self.at, "kind": self.kind, "effort": self.effort });
        if !self.no_home {
            v["home"] = json!({ "chat": self.session, "title": self.title, "profile": self.who, "folder": self.folder });
        }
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
        if let Some(f) = &self.paused_from {
            v["pausedFrom"] = json!(f);
        }
        if let Some(t) = self.paused_at {
            v["pausedAt"] = json!(t);
        }
        if let Some(t) = self.resume_at {
            v["resumeAt"] = json!(t);
        }
        if let Some(a) = &self.after {
            v["after"] = a.clone();
        }
        if let Some(c) = &self.carry_on {
            v["carryOn"] = json!(c);
            v["before"] = Value::Array(self.before.clone());
            v["cutStep"] = self.cut_step.clone().unwrap_or(Value::Null);
        }
        if self.pick_up {
            v["pickUp"] = json!(true);
        }
        if self.resumed > 0 {
            v["resumed"] = json!(self.resumed);
        }
        if let Some(h) = &self.handoff {
            v["handoff"] = h.clone();
        }
        if let Some(a) = &self.again {
            v["again"] = json!(a);
        }
        for (k, x) in &self.extra {
            v[k.as_str()] = x.clone();
        }
        v
    }

    /// A job as an earlier run's queue.json kept it.
    fn from_saved(j: &Value) -> Job {
        let s = |k: &str| j.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |k: &str| j.get(k).and_then(Value::as_f64).map(|f| f as i64);
        let home = j.get("home").filter(|h| h.is_object());
        let hs = |k: &str| home.and_then(|h| h.get(k)).and_then(Value::as_str).unwrap_or("").to_string();
        let extra = j.as_object().map(|o| o.iter().filter(|(k, _)| !JOB_FIELDS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        Job {
            id: js::string(j.get("id")),
            session: s("sessionId"),
            text: js::string(j.get("text")),
            effort: s("effort"),
            state: s("state"),
            at: n("at").unwrap_or(0),
            started_at: n("startedAt"),
            done_at: n("doneAt"),
            error: j.get("error").and_then(Value::as_str).map(str::to_string),
            kind: s("kind"),
            title: hs("title"),
            folder: hs("folder"),
            // Earlier versions kept the owner's name here; only a person's id counts.
            who: Some(hs("profile")).filter(|w| crate::people::is_person_id(w)).unwrap_or_default(),
            steps: j.get("steps").and_then(Value::as_array).cloned().unwrap_or_default(),
            paused_from: j.get("pausedFrom").and_then(Value::as_str).map(str::to_string),
            paused_at: n("pausedAt"),
            resume_at: n("resumeAt"),
            carry_on: j.get("carryOn").and_then(Value::as_str).map(str::to_string),
            before: j.get("before").and_then(Value::as_array).cloned().unwrap_or_default(),
            cut_step: j.get("cutStep").filter(|c| c.is_object()).cloned(),
            pick_up: j.get("pickUp") == Some(&Value::Bool(true)),
            resumed: j.get("resumed").and_then(Value::as_u64).unwrap_or(0),
            handoff: j.get("handoff").filter(|h| h.is_object()).cloned(),
            again: j.get("again").and_then(Value::as_str).map(str::to_string),
            after: j.get("after").filter(|a| a.is_object()).cloned(),
            refs: j.get("refs").and_then(Value::as_array).cloned().unwrap_or_default(),
            no_home: home.is_none(),
            extra,
            ..Job::default()
        }
    }

    /// handoff.js carryOnPlan on this job, kept on it (job.before, job.cutStep, job.carryOn). Returns the mode.
    fn plan_carry_on(&mut self) -> &'static str {
        let plan = handoff::carry_on_plan(&self.before, self.handoff.as_ref());
        self.before = handoff::finished_steps(&self.before, self.handoff.as_ref());
        self.cut_step = plan.cut;
        self.carry_on = plan.note;
        plan.mode
    }
}

/// brain-queue.js loadQueue: queue.json as Bob left it. A job that was running when he closed may have half finished:
/// its record says what it did. With "Resume jobs after restart" on (off by default) it carries on from the last
/// finished step by itself, at most twice; otherwise it waits in Tasks as interrupted, for Carry on.
fn load_queue(setup: &Setup, now: i64) -> Vec<Job> {
    let Some(file) = setup.sessions.parent().map(|d| d.join("queue.json")) else { return Vec::new() };
    let resume_on = (setup.env)().ok().is_some_and(|e| e.cfg.get("resumeJobs") == Some(&Value::Bool(true)));
    load_queue_file(&file, resume_on, now)
}

/// brain-queue.js loadQueue on one queue file.
fn load_queue_file(file: &Path, resume_on: bool, now: i64) -> Vec<Job> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { return Vec::new() };
    let mut out = Vec::new();
    for j in list.iter().filter(|j| j.is_object()) {
        let mut job = Job::from_saved(j);
        if j.get("guest").is_some_and(|g| js::truthy(Some(g))) && (job.state == "working" || job.state == "waiting") {
            job.state = "cancelled".into();
            job.error = Some(if crate::mesh_jobs::is_room_chat(&job.session) { "Lightsmith was closed before this finished." } else { "Lightsmith was closed; the other device runs it again." }.into());
        }
        // With another device when this computer was closed: Carry on or Try again runs it from here.
        for k in ["away", "awayHold", "awayAfter", "awayWaits"] {
            job.extra.shift_remove(k);
        }
        if job.state == "working" {
            let mode = job.plan_carry_on();
            let tries = job.resumed;
            if resume_on && mode != "wait" && tries < handoff::MAX_AUTO_RESUMES {
                job.state = "waiting".into();
                job.resumed = tries + 1;
                job.pick_up = true;
                job.steps.clear();
                job.at = now;
                job.error = None;
            } else {
                job.state = "interrupted".into();
                job.error = Some(handoff::interrupted_note(job.handoff.as_ref()));
                if resume_on && mode != "wait" {
                    job.error = Some(format!("Bob was closed partway through this {} times, so he stopped picking it up on his own. Carry on picks up from where it stopped.", tries.max(2)));
                }
            }
        }
        if js::truthy(j.get("id")) && js::truthy(j.get("text")) {
            out.push(job);
        }
    }
    out
}

/// brain-queue.js saveQueue's file part: finished jobs kept a week (at most 200), queue.json written.
fn write_queue(file: &Path, queue: &mut Vec<Job>, now: i64) {
    let keep = now - 7 * 86_400_000;
    // Remove pressed on a running job: it leaves the list once it has stopped. A paused job is kept like a waiting one.
    queue.retain(|j| !(j.drop_after && j.state != "working"));
    let open = |j: &Job| j.state == "waiting" || j.state == "working" || j.state == "paused";
    queue.retain(|j| open(j) || j.done_at.unwrap_or(j.at) >= keep);
    let finished = queue.iter().filter(|j| !open(j)).count();
    let mut extra = finished.saturating_sub(200);
    queue.retain(|j| {
        if extra > 0 && !open(j) {
            extra -= 1;
            return false;
        }
        true
    });
    // A guest chat's jobs are never written down (guest-chat.js).
    let all: Vec<Value> = queue.iter().filter(|j| !crate::chats::is_guest_id(&j.session)).map(Job::saved).collect();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
    turn_changes::before_change(file);
    if std::fs::write(&tmp, super::file_tools::json_spaced(&Value::Array(all), 1)).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
    turn_changes::after_change(file);
}

/// saveQueue while the chat desk isn't running here (Node runs the chats): the queue as Node holds it since its start
/// (loadQueue), written back as saveQueue writes it. A session switch saves the queue whoever runs the chats.
pub fn resave_queue(data_dir: &Path, cfg: &Value, now: i64) {
    let file = data_dir.join("queue.json");
    let mut queue = load_queue_file(&file, cfg.get("resumeJobs") == Some(&Value::Bool(true)), now);
    write_queue(&file, &mut queue, now);
}

/// A finished job (done, failed or cancelled) and its time: doneAt, else at (housekeeping.js `j.doneAt || j.at || 0`).
fn finished_at(j: &Job) -> Option<i64> {
    ["done", "failed", "cancelled"].contains(&j.state.as_str()).then(|| j.done_at.filter(|t| *t != 0).unwrap_or(j.at))
}

/// Housekeeping's look at Tasks while the chat desk isn't running here: the finished jobs' times in queue.json as Node
/// holds it since its start (loadQueue).
pub fn finished_times_in(data_dir: &Path, cfg: &Value, now: i64) -> Vec<i64> {
    load_queue_file(&data_dir.join("queue.json"), cfg.get("resumeJobs") == Some(&Value::Bool(true)), now).iter().filter_map(finished_at).collect()
}

/// Housekeeping's tidy of Tasks while the chat desk isn't running here: the finished jobs `old` picks leave queue.json,
/// saved as saveQueue writes it. How many went.
pub fn drop_finished_in(data_dir: &Path, cfg: &Value, now: i64, old: &dyn Fn(i64) -> bool) -> usize {
    let file = data_dir.join("queue.json");
    let mut queue = load_queue_file(&file, cfg.get("resumeJobs") == Some(&Value::Bool(true)), now);
    let before = queue.len();
    queue.retain(|j| !finished_at(j).is_some_and(old));
    let gone = before - queue.len();
    write_queue(&file, &mut queue, now);
    gone
}

/// stop-words.js targetJob: the job the words are about. The one running in this chat; else the newest waiting there;
/// else its newest paused one; else, the only job of yours running anywhere. A resume is about the newest paused job in
/// this chat.
fn target_job(queue: &[Job], session: &str, kind: stop_words::Kind) -> Option<String> {
    let own: Vec<&Job> = queue.iter().filter(|j| !j.drop_after && !j.extra.contains_key("guest")).collect();
    // The newest pause first (sorted by pausedAt, newest first; the first of equals).
    let newest_paused = |list: Vec<&Job>| -> Option<String> {
        let mut best: Option<&Job> = None;
        for j in list {
            if best.is_none_or(|b| j.paused_at.unwrap_or(0) > b.paused_at.unwrap_or(0)) {
                best = Some(j);
            }
        }
        best.map(|j| j.id.clone())
    };
    if kind == stop_words::Kind::Resume {
        return newest_paused(own.iter().copied().filter(|j| j.state == "paused" && j.session == session).collect());
    }
    let here: Vec<&Job> = own.iter().copied().filter(|j| j.session == session).collect();
    if let Some(w) = here.iter().find(|j| j.state == "working") {
        return Some(w.id.clone());
    }
    if let Some(w) = here.iter().rev().find(|j| j.waiting()) {
        return Some(w.id.clone());
    }
    if let Some(p) = newest_paused(here.iter().copied().filter(|j| j.state == "paused").collect()) {
        return Some(p);
    }
    let anywhere: Vec<&Job> = own.iter().copied().filter(|j| j.state == "working").collect();
    if anywhere.len() == 1 {
        Some(anywhere[0].id.clone())
    } else {
        None
    }
}

/// brain-queue.js PAUSED_LINE: what the job's chat says when Pause stops it partway.
const PAUSED_LINE: &str = "Paused. It waits in Tasks; Resume carries on from the last finished step.";

/// What a public room's request asks for (bots/discord.rs), by its words alone.
pub(crate) fn kind_of(text: &str) -> &'static str {
    guess_kind(text, false)
}

/// brain.js Brain.guessKind: what a message asks for, by its words.
fn guess_kind(text: &str, has_pics: bool) -> &'static str {
    let t = text.to_lowercase();
    let has = |p: &str| jsre::test(p, "", &t);
    if (has_pics || has(r"\b(this|the|that|attached|my) (picture|image|photo|pic|screenshot)\b")) && (has(r"\?\s*$") || has(r"^(what|who|where|which|how|why|is|are|can|does|do|describe|tell me)\b")) {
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
    approvals: HashMap<String, Sender<Said>>,
    worker: bool,
    /// Each delayed job's timer (stop-words.js delayTimers): a new count makes the old timer do nothing.
    delays: HashMap<String, u64>,
    /// Notes for a running job, waiting for its next step (meanwhile.js watch.notes): typed in its chat (Steer mid-job,
    /// true) or passed along by the app for the Quick brain (Quick brain sees the job, false).
    notes: HashMap<String, Vec<(String, bool)>>,
    /// Jobs another Mesh device is doing now (away.rs), and the OK cards that came from them: card id, job id.
    away: HashMap<String, Arc<away::AwayNow>>,
    away_cards: HashMap<String, String>,
    /// Messages for the running job's chat from outside its turn, added when it ends.
    late: Vec<(String, Vec<Value>)>,
}

/// The desk's way to the web and the web state its tools share.
/// Hands back the locked box (secret_box.rs) when a tool needs it.
pub type BoxFn = Arc<dyn Fn() -> Arc<crate::secret_box::LockedBox> + Send + Sync>;

type WebWay = (Arc<dyn crate::outside::Fetch>, Arc<Mutex<super::web::State>>);

/// A guest chat's messages, the older ones put away by a trim or "Sum up and carry on", and their summary.
#[derive(Clone, Debug, Default)]
pub struct GuestChat {
    pub msgs: Vec<Value>,
    pub older: Vec<Value>,
    pub summary: String,
    /// How many of `older` the summary covers.
    pub upto: usize,
}

/// redo.js: the hidden notes for Try again and Edit.
const REDO_NOTE: &str = "The user pressed Try again: answer their message above afresh. Don't mention an earlier answer unless they ask.";
const EDIT_NOTE: &str = "The user edited their message above and sent it again: answer it as it reads now.";
/// The longest a message waits for the knowledge library. A search takes a few hundredths of a second; a new pack's
/// first indexing takes minutes, and goes on without the message.
const KNOWLEDGE_WAIT: Duration = Duration::from_secs(3);

/// guest-chat.js GUEST_BLOCKED and GUEST_NO_MEMORY: the tools that would keep something from a guest chat.
const GUEST_BLOCKED: &[&str] = &["remember", "take_note", "save_howto", "forget_topic", "notice_board"];
const GUEST_NO_MEMORY: &str = "Not in a guest chat: nothing from it is remembered or noted. Tell the user to ask in an ordinary chat if they want it kept.";

struct Inner {
    /// The way to send jobs to other Mesh devices (away.rs), when the app put it there.
    senders: Mutex<Option<(Arc<crate::mesh_jobs::Senders>, away::AwayTimes)>>,
    /// Guest chats, and the chats with other devices: in memory only, never saved.
    /// Chats with a device that isn't asked for answers.
    net_quiet: Mutex<std::collections::HashSet<String>>,
    setup: Setup,
    bus: Bus,
    st: Mutex<State>,
    /// Bob's state as the status line shows it (brain.js setState): state, detail, model, and how a brain loads.
    status: Mutex<Value>,
    /// Set it up cards waiting for an answer (Node's brain.offers; kept while Bob runs).
    offers: Mutex<Vec<Offer>>,
    /// Each chat's tool groups kept from its last messages (brain.stickyGroups; the newest 50 chats).
    sticky: Mutex<Vec<(String, flow::Sticky)>>,
    /// Quick follow-ups in long chats: every group each chat was offered (brain.steadyGroups; the newest 50 chats).
    steady: Mutex<Vec<(String, Vec<String>)>>,
    /// Quick brain sees the job: the record of the job running now (meanwhile.js JobWatch), never saved.
    watch: Mutex<Option<super::quick::Watch>>,
    /// The rows beside the jobs (the housekeeping rounds), when the app put them there.
    beside: Mutex<Option<Arc<dyn Beside>>>,
    /// The model shop, when the app put it there.
    downloads: Mutex<Option<Arc<dyn Downloads>>>,
    /// brain.lastActivity: the last message, turn end, session switch or click (any POST), for the idle round.
    last_activity: std::sync::atomic::AtomicI64,
    /// The way to the web for fetch_page and web_search, and the state the web tools keep (web-search.js pacing, the
    /// sites that blocked a job), when the app put them there.
    web: Mutex<Option<WebWay>>,
    /// The keys the backup search services use (secret-box.js keyValue); none until the brain hands them over.
    web_keys: Mutex<Option<super::web::KeyFn>>,
    /// The way to the Lab for the Lab tools (lab_tools.rs), where the app gives one.
    lab: Mutex<Option<Arc<dyn super::lab_tools::LabDoor>>>,
    /// The routines the Routines Hand's tool reaches (routines_hand.rs), where the app gives them.
    routines: Mutex<Option<Arc<dyn super::routines_hand::RoutinesDoor>>>,
    /// Your other devices on the Mesh that lend their brain (mesh_lend.rs), where the app gives them.
    borrow: Mutex<Option<Arc<dyn Borrow>>>,
    /// The app itself, for the tools that need more than the turn (brain_door.rs), where the app gives it.
    door: Mutex<Option<Arc<dyn super::brain_door::BrainDoor>>>,
    /// The way to outside programs (Windows' Recycle Bin through PowerShell for the Files Hand), where the app gives one.
    outside: Mutex<Option<Arc<dyn crate::outside::Outside>>>,
    /// The only tools that run, where someone set them (`Desk::set_only_tools`); None lets every tool run.
    only_tools: Mutex<Option<Vec<String>>>,
    /// The locked box the spending sheet is sealed with (receipts.rs): the brain's own, or a test's.
    locked: Mutex<Option<BoxFn>>,
    /// The way to a mail server (mail_read.rs real_connect); tests set a scripted one.
    mail: Mutex<Option<super::mail_read::Connect>>,
    /// The Office Hand's helpers (LibreOffice, FFmpeg, the system's picture converter); tests pass a replay.
    office: Mutex<Option<Arc<dyn super::office_hand::OfficeRun>>>,
    /// brain.memProject: the project each chat was last on by name, for Relevant memories only.
    mem_project: Mutex<HashMap<String, String>>,
    /// brain.notesProject: the project or topic the last message was on, for an Auto note's #tag (recall.rs).
    notes_project: Mutex<String>,
    /// Jobs, Reuse look-ups: searches and pages read in the last hour (brain.lookCache).
    game_on: AtomicBool,
    look_cache: Mutex<super::job_helps::LookCache>,
    /// Commands allowed here for today (Hands, Allow this here for today; brain-tool-runs.js todayOk): "cwd\ncommand"
    /// to the end of that day.
    today_ok: Mutex<HashMap<String, i64>>,
    /// Keep order on Discord, for the discord_mod tool (bots/discord_mod.rs), where the app gives it.
    keep_order: Mutex<Option<Arc<dyn KeepOrder>>>,
    /// The chat-page Hands switch (hands.js holdHands): each stop adds one, and a Hand card or command started before
    /// it ends (a card answers No, a command stops).
    hold_gen: std::sync::atomic::AtomicU64,
    /// Hand cards and commands waiting or running now, for the count the switch answers with.
    hand_busy: std::sync::atomic::AtomicUsize,
    /// How long a card waits for an answer, in milliseconds (APPROVAL_TIMEOUT; tests set a short one).
    card_wait: std::sync::atomic::AtomicU64,
    /// The walk-through cards waiting now, by card id (walk.rs; brain.walks).
    walks: Mutex<HashMap<String, super::walk::Walk>>,
    /// Brains whose chat template refused a system message after the first (system-notes.js, llamacpp.js
    /// noMidSystem): their later system notes go in folded (request.rs fold_system) from then on.
    no_mid_system: Mutex<std::collections::HashSet<String>>,
    /// Guest chats (guest-chat.js), by id: held here only, gone when they are left or the app closes.
    guests: Mutex<HashMap<String, GuestChat>>,
    /// brain.waking: a load for POST /api/wake is under way, so another doesn't start beside it.
    waking: std::sync::atomic::AtomicBool,
    /// Rented GPUs and services (rental_run.rs): the Hire it cards, the machines running, the approval.
    rentals: crate::rental_run::Rentals,
    /// The keys the rented services use (rooms.rs rent_key); a desk without them uses the web tools' keys.
    rent_keys: Mutex<Option<super::web::KeyFn>>,
}

/// The chat desk: POST /api/chat, /api/approve, /api/stop and the events. Cheap to clone; all clones share one queue.
#[derive(Clone)]
pub struct Desk {
    inner: Arc<Inner>,
}

impl Desk {
    pub fn new(setup: Setup) -> Desk {
        let queue = load_queue(&setup, (setup.now)());
        // Jobs: a receipt's Undo lasts a week (server.js pruneReceipts at start).
        if let Ok(env) = (setup.env)() {
            super::job_helps::prune_receipts(&env.home.data_dir, (setup.now)());
        }
        let desk = Desk { inner: Arc::new(Inner { senders: Default::default(), guests: Default::default(), net_quiet: Default::default(), setup, bus: Bus::default(), st: Mutex::new(State { queue, ..State::default() }), status: Mutex::new(json!({ "state": "idle", "detail": "", "model": null })), offers: Mutex::new(Vec::new()), mail: Mutex::new(None), locked: Mutex::new(None), sticky: Mutex::new(Vec::new()), steady: Mutex::new(Vec::new()), watch: Mutex::new(None), beside: Mutex::new(None), downloads: Mutex::new(None), last_activity: std::sync::atomic::AtomicI64::new(0), web: Mutex::new(None), web_keys: Mutex::new(None), lab: Mutex::new(None), routines: Mutex::new(None), borrow: Mutex::new(None), door: Default::default(), outside: Mutex::new(None), only_tools: Mutex::new(None), office: Mutex::new(None), mem_project: Mutex::new(HashMap::new()), notes_project: Mutex::new(String::new()), today_ok: Mutex::new(HashMap::new()), hold_gen: Default::default(), hand_busy: Default::default(), look_cache: Mutex::new(Default::default()), no_mid_system: Mutex::new(Default::default()), waking: Default::default(), rentals: Default::default(), rent_keys: Mutex::new(None), keep_order: Default::default(), card_wait: std::sync::atomic::AtomicU64::new(APPROVAL_TIMEOUT.as_millis() as u64), walks: Mutex::new(HashMap::new()), game_on: Default::default() }) };
        desk.touch();
        // brain.js: anything left waiting when Bob was last closed is picked up a moment after he opens, and "wait 10
        // minutes" left from last time comes back by itself (stop-words.js armDelays).
        let (waiting, delayed): (bool, Vec<(String, i64)>) = {
            let st = desk.inner.st.lock().unwrap();
            (st.queue.iter().any(Job::waiting), st.queue.iter().filter(|j| j.state == "paused").filter_map(|j| j.resume_at.map(|t| (j.id.clone(), t))).collect())
        };
        for (id, at) in delayed {
            desk.arm_delay(&id, at);
        }
        if waiting {
            let me = desk.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1500));
                me.kick();
            });
        }
        desk
    }

    pub fn subscribe(&self) -> Receiver<Value> {
        self.inner.bus.subscribe()
    }

    /// A Set it up card waiting for its answer, by id.
    pub fn offer(&self, id: &str) -> Option<Offer> {
        self.inner.offers.lock().unwrap().iter().find(|o| o.id == id).cloned()
    }

    /// SetupOffers.add: a Set it up card kept for its answer (the offer_setup tool shows them; tests too).
    pub fn add_offer(&self, o: Offer) {
        add_offer(&self.inner.offers, o);
    }

    /// SetupOffers.take: the card's offer, which can be answered once.
    pub fn take_offer(&self, id: &str) -> Option<Offer> {
        let mut l = self.inner.offers.lock().unwrap();
        let i = l.iter().position(|o| o.id == id)?;
        Some(l.remove(i))
    }

    /// brain-queue.js carryOnNow: the job runs again with a note for the brain (a Set it up card was pressed). One
    /// still running takes the note when its reply ends. False when the job isn't there.
    pub fn carry_on_now(&self, id: &str, note: &str) -> bool {
        let mut st = self.inner.st.lock().unwrap();
        let Some(i) = st.queue.iter().position(|j| j.id == id) else { return false };
        if st.queue[i].state == "working" {
            st.queue[i].again = Some(note.to_string());
            return true;
        }
        let mut j = st.queue.remove(i);
        j.carry_on = Some(note.to_string());
        j.before.clear();
        j.cut_step = None;
        j.pick_up = false;
        j.state = "waiting".into();
        j.error = None;
        j.done_at = None;
        j.extra.shift_remove("sentTo");
        j.steps.clear();
        j.at = (self.inner.setup.now)();
        st.queue.push(j);
        self.save_queue(&mut st);
        self.start_worker(&mut st);
        true
    }

    /// Lets the queue see the model shop's downloads (shop.rs).
    pub fn set_downloads(&self, d: Arc<dyn Downloads>) {
        *self.inner.downloads.lock().unwrap() = Some(d);
    }

    /// The way to the web for the chat's web tools, and the state they keep (the brain's shared state in the app, as
    /// Node keeps it at module level; a fresh one in a test, as a fresh Node has).
    pub fn set_web(&self, fetch: Arc<dyn crate::outside::Fetch>, state: Arc<Mutex<super::web::State>>) {
        *self.inner.web.lock().unwrap() = Some((fetch, state));
    }

    /// The Office Hand's helpers (tests: a replay of Bob's recording). Without one, the real programs run.
    pub fn set_office(&self, run: Arc<dyn super::office_hand::OfficeRun>) {
        *self.inner.office.lock().unwrap() = Some(run);
    }

    /// Bob's settings and the computer's details as a job reads them, for a route that runs a Hand's helper.
    pub fn env_now(&self) -> Built<Env> {
        (self.inner.setup.env)()
    }

    /// The Office Hand's helpers this desk uses (the real programs unless a test set others).
    pub fn office_run(&self) -> Arc<dyn super::office_hand::OfficeRun> {
        self.inner.office.lock().unwrap().clone().unwrap_or_else(|| Arc::new(super::office_hand::Real))
    }

    /// The way to outside programs (the brain's in the app).
    pub fn set_outside(&self, outside: Arc<dyn crate::outside::Outside>) {
        *self.inner.outside.lock().unwrap() = Some(outside);
    }

    /// The locked box the spending sheet is sealed with.
    pub fn set_box(&self, f: BoxFn) {
        *self.inner.locked.lock().unwrap() = Some(f);
    }

    /// Lets only these tools run; a call to any other is answered with an error. The model is still offered what the
    /// settings offer. For a run that must not touch the computer or the network (examples/lookup_trial.rs).
    pub fn set_only_tools(&self, names: &[&str]) {
        *self.inner.only_tools.lock().unwrap() = Some(names.iter().map(|n| n.to_string()).collect());
    }

    /// The way read_email and manage_email reach a mail server (the real one is TLS on the network).
    pub fn set_mail(&self, connect: super::mail_read::Connect) {
        *self.inner.mail.lock().unwrap() = Some(connect);
    }

    /// The keys for the backup search services.
    pub fn set_web_keys(&self, key: super::web::KeyFn) {
        *self.inner.web_keys.lock().unwrap() = Some(key);
    }

    /// The keys the rented services use.
    pub fn set_rent_keys(&self, key: super::web::KeyFn) {
        *self.inner.rent_keys.lock().unwrap() = Some(key);
    }

    /// Rented GPUs and services (rental_run.rs).
    pub fn rentals(&self) -> &crate::rental_run::Rentals {
        &self.inner.rentals
    }

    /// The settings as they are now, for a rental.
    pub(crate) fn rent_cfg(&self) -> Value {
        (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null)
    }

    pub(crate) fn rent_key(&self, name: &str) -> String {
        if name.is_empty() {
            return String::new();
        }
        let key = self.inner.rent_keys.lock().unwrap().clone();
        let key = key.or_else(|| self.inner.web_keys.lock().unwrap().clone());
        key.map(|k| js::trim(&k(name)).to_string()).unwrap_or_default()
    }

    pub(crate) fn rent_fetch(&self) -> Option<Arc<dyn crate::outside::Fetch>> {
        self.inner.web.lock().unwrap().as_ref().map(|w| w.0.clone())
    }

    pub(crate) fn rent_log(&self, text: &str) {
        self.log("rent", text);
    }

    pub(crate) fn month_spent(&self) -> f64 {
        match (self.inner.setup.env)() {
            Ok(Env { cfg, machine: Some(m), .. }) => crate::rent::month_spent_at(&m, &cfg, self.now()),
            _ => 0.0,
        }
    }

    /// A rental in the settings, by its id.
    pub(crate) fn rental(&self, id: &str) -> Option<Value> {
        crate::rent::rentals_of_pub(&self.rent_cfg())?["list"].as_array()?.iter().find(|r| r["id"] == id).cloned()
    }

    /// brain-setup-offers.js answerRent: the Hire it card was pressed (the window's or the phone's). Yes: the job runs
    /// again on the rented model. Not now: it runs again here. A card with no job left counts for the next messages.
    pub fn answer_rent(&self, id: &str, yes: bool) -> Value {
        use crate::rental_run::Answered;
        match self.inner.rentals.answer(self, id, yes) {
            Answered::Old(why) => json!({ "ok": false, "why": why }),
            Answered::No { job } => {
                let on = self.rent_again(&job, false, "[Bob note, not from the user: the user pressed Not now on the rented brain card. Do what they asked here, on this computer, with the brains you have.]");
                if on { json!({ "ok": true, "done": "none", "carryOn": true }) } else { json!({ "ok": true, "done": "none" }) }
            }
            Answered::Hired { job, name } => {
                let on = self.rent_again(&job, true, &format!("[Bob note, not from the user: the user hired the rented brain ({name}) for this. Do what they asked.]"));
                json!({ "ok": true, "done": "hired", "name": name, "carryOn": on })
            }
        }
    }

    fn rent_again(&self, id: &str, hired: bool, note: &str) -> bool {
        {
            let mut st = self.inner.st.lock().unwrap();
            let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
            for (k, v) in [("rent", hired), ("rentOk", hired), ("rentAgain", true), ("ranHere", false)] {
                j.extra.insert(k.into(), json!(v));
            }
        }
        self.carry_on_now(id, note)
    }

    /// The Lab the Lab tools reach (the brain's own Lab routes in the app; a fake in tests).
    pub fn set_lab(&self, door: Arc<dyn super::lab_tools::LabDoor>) {
        *self.inner.lab.lock().unwrap() = Some(door);
    }

    /// The routines the Routines Hand's tool lists and runs (the brain's own runner in the app; a fake in tests).
    pub fn set_routines(&self, door: Arc<dyn super::routines_hand::RoutinesDoor>) {
        *self.inner.routines.lock().unwrap() = Some(door);
    }

    /// Keep order on Discord, for the discord_mod tool.
    pub fn set_keep_order(&self, k: Arc<dyn KeepOrder>) {
        *self.inner.keep_order.lock().unwrap() = Some(k);
    }

    /// Borrow a brain: the devices that lend theirs (mesh_lend.rs BrainBorrow).
    pub fn set_borrow(&self, b: Arc<dyn Borrow>) {
        *self.inner.borrow.lock().unwrap() = Some(b);
    }

    /// The app's topics, hearing and picture text reader (the brain's own in the app; a fake in tests).
    pub fn set_door(&self, door: Arc<dyn super::brain_door::BrainDoor>) {
        *self.inner.door.lock().unwrap() = Some(door);
    }

    fn downloads(&self) -> Option<Arc<dyn Downloads>> {
        self.inner.downloads.lock().unwrap().clone()
    }

    /// brain.js log, for the desk's own lines (outside a turn).
    fn log(&self, kind: &str, text: &str) {
        if let Ok(env) = (self.inner.setup.env)() {
            crate::logbook::log(&env.cfg, kind, text);
        }
    }

    /// brain-queue.js waitForDownload (1.5.38, 1.5.91): the job waits in Tasks for these downloads (the chat's "Download
    /// it", a Set it up card), then runs with a note that they are in. A job still running goes back in line when its
    /// turn ends. False when the job isn't there or nothing was named.
    pub fn wait_for_download(&self, id: &str, ids: &[String]) -> bool {
        if ids.is_empty() || !self.inner.st.lock().unwrap().queue.iter().any(|j| j.id == id) {
            return false;
        }
        let name = match self.downloads() {
            Some(d) => ids.iter().map(|x| d.name_of(x)).collect::<Vec<_>>().join(" and "),
            None => ids.join(" and "),
        };
        let now = (self.inner.setup.now)();
        let mut st = self.inner.st.lock().unwrap();
        let Some(i) = st.queue.iter().position(|j| j.id == id) else { return false };
        let chars = {
            let j = &mut st.queue[i];
            j.after = Some(json!({ "id": ids[ids.len() - 1], "ids": ids, "name": name }));
            j.carry_on = Some(format!("[Bob note, not from the user: the {name} the user downloaded for this are on the PC now. Do what they asked.]"));
            j.before.clear();
            j.cut_step = None;
            j.pick_up = false;
            j.text.encode_utf16().count()
        };
        if st.queue[i].state != "working" {
            let mut j = st.queue.remove(i);
            j.state = "waiting".into();
            j.error = None;
            j.done_at = None;
            j.extra.shift_remove("sentTo");
            j.steps.clear();
            j.at = now;
            st.queue.push(j);
        }
        self.log("queue", &format!("waits for the {name} download: a job ({chars} characters)"));
        self.save_queue(&mut st);
        true
    }

    /// Something the user did (brain.lastActivity = Date.now()): a message, a click in the window (any POST but
    /// quitting), the end of a turn, a session switch.
    pub fn touch(&self) {
        self.inner.last_activity.store((self.inner.setup.now)(), Ordering::SeqCst);
    }

    /// When the user last did something here (milliseconds since 1970, by the desk's clock).
    pub fn last_activity(&self) -> i64 {
        self.inner.last_activity.load(Ordering::SeqCst)
    }

    /// housekeeping.js idle: no job running, none waiting, and `ms` quiet since the last activity.
    pub fn quiet_for(&self, ms: i64) -> bool {
        let quiet = (self.inner.setup.now)() - self.inner.last_activity.load(Ordering::SeqCst) >= ms;
        let st = self.inner.st.lock().unwrap();
        quiet && st.running.is_none() && !st.queue.iter().any(|j| j.state == "waiting" || j.state == "working")
    }

    /// brain-queue.js downloadsChanged: the shop's list changed, so a job waiting for a download may go now.
    pub fn downloads_changed(&self) {
        let mut st = self.inner.st.lock().unwrap();
        if st.queue.iter().any(|j| j.waiting() && j.after.is_some()) {
            self.start_worker(&mut st);
        }
    }

    /// Puts rows beside the jobs on Tasks (the housekeeping rounds, hk_brain.rs).
    pub fn set_beside(&self, b: Arc<dyn Beside>) {
        *self.inner.beside.lock().unwrap() = Some(b);
    }

    fn beside(&self) -> Option<Arc<dyn Beside>> {
        self.inner.beside.lock().unwrap().clone()
    }

    /// The desk's clock (milliseconds since 1970): the real one in the app, the test's in a test.
    pub fn now(&self) -> i64 {
        (self.inner.setup.now)()
    }

    /// Bob's own engine as the desk reaches it.
    pub fn link(&self) -> Arc<dyn Link> {
        self.inner.setup.link.clone()
    }

    /// GET /api/events (server.js): Bob's state first, then the OK cards still waiting (marked replay), then the events.
    pub fn events(&self) -> (Vec<Value>, Receiver<Value>) {
        let rx = self.inner.bus.subscribe_window();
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

    /// brain.broadcast: one event to every open window (the write routes' msg-edited, rewound, chat-cleared...).
    pub fn broadcast(&self, ev: Value) {
        self.inner.bus.send(ev);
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
            None => {
                let engines = b.engine.clone();
                engines.main.set_spread(Arc::new(crate::mesh_card::Loader(b.cards().borrower.clone())));
                let (home, machine) = (home.clone(), machine.clone());
                Arc::new(EngineLink { engines: Arc::new(engines), cfg: Box::new(move || crate::config::load(&home, &machine)), wait: Wait::default() })
            }
        };
        let held = link.clone();
        let zone = cfg.get("timeZone").and_then(Value::as_str).filter(|z| !z.is_empty()).map(str::to_string).unwrap_or_else(|| machine.time_zone.clone());
        let sessions = home.data_dir.join("sessions");
        // Undo records older than a week go (server.js pruneTurns at start).
        turn_changes::prune(&home.data_dir, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
        let desk = Desk::new(Setup {
            env: Box::new(move || {
                let mut cfg = crate::config::load(&home, &machine);
                crate::place::settle_picks(&mut cfg, &machine);
                crate::place::settle_auto(&mut cfg, &machine, held.current().is_some());
                // Node's os.freemem always answers; when this system's reading fails, half the memory is taken as free.
                let free = (machine.free_mem)().unwrap_or_else(|| machine.total_mem.unwrap_or(0) / 2);
                let caps = crate::setup::capabilities(&cfg, &machine);
                let c = |k: &str| caps.get(k) == Some(&Value::Bool(true));
                let can = super::Can { hearing: c("hearing"), pictures: c("pictures"), video: c("video"), edits: c("edits"), voice: c("voice"), music: c("music"), sfx: c("sfx"), workshop: c("workshop") };
                Ok(Env { cfg, home: home.clone(), os: super::Os::from_platform(&machine.platform), home_dir: machine.home_dir.display().to_string(), ram_total: machine.total_mem.unwrap_or(0), ram_free: free, can, max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(machine.clone()) })
            }),
            link,
            now: Box::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)),
            zone,
            sessions,
        });
        desk.set_web(b.fetch.clone(), super::web::shared_state());
        desk.set_web_keys(super::web::brain_keys(b));
        desk.set_outside(b.outside.clone());
        let (cache, data, machine, outside) = (b.box_cache.clone(), b.home.data_dir.clone(), b.machine.clone(), b.outside.clone());
        desk.set_box(Arc::new(move || cache.get(&data, &machine, outside.as_ref())));
        let (home, machine, cache, outside) = (b.home.clone(), b.machine.clone(), b.box_cache.clone(), b.outside.clone());
        desk.set_rent_keys(Arc::new(move |name: &str| {
            let cfg = crate::config::load(&home, &machine);
            crate::rooms::rent_key(&cfg, &machine, &cache.get(&home.data_dir, &machine, outside.as_ref()), name)
        }));
        desk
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
        let session = body.get("sessionId").map(text_of).unwrap_or_else(|| "main".into());
        self.touch();
        let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
        // Lock my chats and memory: a chat that can't be read isn't answered (and never written over).
        crate::vault::note(&cfg);
        let msgs = match self.session_msgs(&session) {
            Ok(m) if !crate::vault::shut(&cfg) => m,
            _ => return Reply::err(401, crate::vault::LOCKED),
        };
        let guest_chat = crate::chats::is_guest_id(&session);
        // Try again and Edit (redo.js), after POST /api/chat/redo: the message is in the chat already, pictures and all.
        let redo = body.get("redo").and_then(Value::as_str).filter(|r| ["again", "edit"].contains(r) && cfg.get("chatRedo") != Some(&Value::Bool(false)));
        // Nov 13: stop and wait words ("stop", "no no", "hold on", "wait 10 minutes", "go on"), as a whole short
        // message while a job of yours runs, waits or is paused: the app acts at once (stop-words.js).
        if let Some(r) = self.heed(&session, &text) {
            return r;
        }
        // Jobs, Steer mid-job (job-helps.js steerNote): typed in the running job's own chat, it goes to the job.
        if let Some(r) = self.steer(&session, &text) {
            return r;
        }
        // Quick brain sees the job: "how's it going?" and "tell the job to ..." can't wait behind the job they're about.
        if let Some(r) = self.job_answer(&session, &text) {
            return r;
        }
        let effort = body.get("effort").map(text_of).unwrap_or_else(|| "low".into());
        let id = new_uuid();
        // job-home.js jobHome: the chat's title as it is now, and where pictures go.
        let title = if msgs.is_empty() { String::new() } else { crate::chats::chat_title(&msgs.iter().collect::<Vec<_>>()) };
        let folder = [cfg.get("saveDir"), cfg.get("painterDir")].into_iter().flatten().find(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
        let effort = if ["low", "medium", "high", "extreme"].contains(&effort.as_str()) { effort } else { "low".to_string() };
        // Anything the housekeeper was asking the brain gives way at once.
        if let Some(b) = self.beside() {
            b.pause();
        }
        // Pictures attached (server.js: ids of pictures on the reference shelf, at most 4 kept on the job).
        let env_now = (self.inner.setup.env)();
        let shelf: Vec<String> = env_now.as_ref().map(|e| crate::refs::shelf_list(&e.home.inn_dir)).unwrap_or_default().iter().filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_string)).collect();
        let refs: Vec<Value> = match body.get("refs").filter(|_| redo.is_none()) {
            Some(Value::Array(a)) => a.clone(),
            Some(v) if !v.is_null() => vec![v.clone()],
            _ => Vec::new(),
        }
        .iter()
        .map(text_of)
        .filter(|id| id.len() == 8 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && shelf.contains(id))
        .take(4)
        .map(Value::from)
        .collect();
        let mut extra = Map::new();
        if let Some(r) = redo {
            extra.insert("redo".into(), json!(r));
        }
        // The chat page's Rented GPU switch: this message runs on the rental in its slot, after its card.
        if body.get("rent") == Some(&Value::Bool(true)) {
            extra.insert("rent".into(), json!(true));
        }
        // A guest chat has no file to take a title from, and its words stay out of the logbook.
        let title = if guest_chat { "" } else { title.as_str() };
        if guest_chat {
            crate::logbook::hush(&id, &text);
        }
        let job = Job { id: id.clone(), session, extra, kind: guess_kind(&text, !refs.is_empty()).into(), refs, text, effort, state: "waiting".into(), at: (self.inner.setup.now)(), title: js::slice(title, 80), folder, who: js::string_or_empty(cfg.get("profileNow")), ..Job::default() };
        let mut st = self.inner.st.lock().unwrap();
        st.queue.push(job);
        self.save_queue(&mut st);
        let ahead = st.queue.iter().filter(|j| j.waiting() && j.id != id).count() + usize::from(st.running.is_some());
        self.away_pass(&mut st);
        self.start_worker(&mut st);
        Reply::ok(json!({ "jobId": id, "turnId": id, "ahead": ahead }))
    }

    /// The jobs of one chat that wait or run, by id (the bots' /stop, and their limit of jobs at once).
    pub fn jobs_of(&self, session: &str) -> Vec<String> {
        self.inner.st.lock().unwrap().queue.iter().filter(|j| j.session == session && (j.waiting() || j.state == "working")).map(|j| j.id.clone()).collect()
    }

    /// Whether a job still waits or runs.
    pub fn job_open(&self, id: &str) -> bool {
        self.inner.st.lock().unwrap().queue.iter().any(|j| j.id == id && (j.waiting() || j.state == "working"))
    }

    /// The worker that runs the queue's jobs one at a time, when it isn't running already.
    fn start_worker(&self, st: &mut State) {
        if !st.worker {
            st.worker = true;
            let me = self.clone();
            std::thread::spawn(move || me.pump());
        }
    }

    /// brain-queue.js pump, from outside a call that holds the queue.
    fn kick(&self) {
        let mut st = self.inner.st.lock().unwrap();
        self.start_worker(&mut st);
    }

    /// brain-loading.js setSession's part on the queue: saveQueue (the Gaming wait tags change with the session), then
    /// pump, so jobs that waited for Gaming to end can start.
    pub fn session_switched(&self) {
        self.touch();
        let mut st = self.inner.st.lock().unwrap();
        self.save_queue(&mut st);
        self.away_pass(&mut st);
        self.start_worker(&mut st);
    }

    /// The running job is put aside for a game (brain-loading.js parkJob): it stops, and its turn's end puts it back in
    /// line (park_here).
    pub fn put_aside(&self) {
        let mut st = self.inner.st.lock().unwrap();
        for j in st.queue.iter_mut().filter(|j| j.state == "working") {
            j.parked = true;
        }
        Self::stop_in(&mut st, None);
    }

    /// Waits until no job runs, `most` at most.
    pub fn wait_for_turns(&self, most: Duration) {
        let until = Instant::now() + most;
        while self.inner.st.lock().unwrap().running.is_some() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Whether a job waits for the Gaming session to end, with none running.
    pub fn waits_on_gaming(&self, cfg: &Value) -> bool {
        let st = self.inner.st.lock().unwrap();
        st.running.is_none() && st.queue.iter().any(|j| j.waiting() && (j.parked || waits_for_gaming(cfg, &j.kind, &j.effort)))
    }

    /// A game holds the graphics card now (game_switch.rs): Gaming isn't left by itself until it closes.
    pub fn game_on(&self) -> bool {
        self.inner.game_on.load(Ordering::SeqCst)
    }

    pub fn set_game_on(&self, on: bool) {
        self.inner.game_on.store(on, Ordering::SeqCst);
    }

    /// job-helps.js steerNote: with "Steer mid-job" on, a message typed in the chat of the job running now is a note it
    /// reads before its next step, instead of a new job behind it. None when it isn't (three notes already waiting
    /// make it wait its turn like any message).
    fn steer(&self, session: &str, text: &str) -> Option<Reply> {
        let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
        if !super::job_helps::on(&cfg, "steer") {
            return None;
        }
        // With Quick brain sees the job on, a question about the job is answered from its record instead.
        if super::quick::sees_job_on(&cfg) && super::quick::asks_about_job(text) {
            return None;
        }
        let mut st = self.inner.st.lock().unwrap();
        let id = st.running.as_ref()?.0.clone();
        st.queue.iter().find(|j| j.id == id && j.state == "working" && j.session == session)?;
        let note = super::job_helps::clip(text, super::job_helps::NOTE_MAX);
        let list = st.notes.entry(id).or_default();
        if note.is_empty() || list.len() >= super::job_helps::NOTES_MAX {
            return None;
        }
        list.push((note, true));
        drop(st);
        let line = super::job_helps::steer_line(text);
        self.inner.bus.send(json!({ "type": "busy-note", "sessionId": session, "text": line }));
        Some(Reply::ok(json!({ "jobId": null, "turnId": null, "ahead": 0, "answered": line, "steered": true })))
    }

    /// The notes waiting for a job's next step, taken once (meanwhile.js takeNotes), with whether each was typed in
    /// its chat.
    fn take_notes(&self, id: &str) -> Vec<(String, bool)> {
        self.inner.st.lock().unwrap().notes.remove(id).unwrap_or_default()
    }

    /// brain-prompting.js jobAnswer (Quick brain sees the job): the app's own answer to a message about the job running
    /// now, or None. Bob's Quick brain could take it beside the job when one was free; Lightsmith runs one job at a time,
    /// so the app always answers: a note is passed along, or the record is read out.
    fn job_answer(&self, session: &str, text: &str) -> Option<Reply> {
        let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
        if !super::quick::sees_job_on(&cfg) {
            return None;
        }
        let note = super::quick::note_ask(text);
        if note.is_empty() && !super::quick::asks_about_job(text) {
            return None;
        }
        let watch = self.inner.watch.lock().unwrap().clone()?;
        let answer = if !note.is_empty() {
            // JobWatch note: at most three wait at once; a fourth goes in line like any message.
            let mut st = self.inner.st.lock().unwrap();
            let t = super::job_helps::clip(&note, super::job_helps::NOTE_MAX);
            let list = st.notes.entry(watch.id.clone()).or_default();
            if t.is_empty() || list.len() >= super::job_helps::NOTES_MAX {
                return None;
            }
            list.push((t, false));
            drop(st);
            self.log("meanwhile", "a note was passed along to the big job (by the app: no Quick brain free)");
            super::quick::note_queued_line(&note)
        } else {
            let waiting = self.inner.st.lock().unwrap().notes.get(&watch.id).map_or(0, Vec::len);
            super::quick::status_line(&watch, waiting, (self.inner.setup.now)())
        };
        self.inner.bus.send(json!({ "type": "busy-note", "sessionId": session, "text": answer }));
        Some(Reply::ok(json!({ "jobId": null, "turnId": null, "ahead": 0, "answered": answer })))
    }

    /// The job's record (Quick brain sees the job): a step it took, by its summary line, and show_plan's step count.
    fn watch_step(&self, id: &str, what: &str, planned: usize) {
        let now = (self.inner.setup.now)();
        if let Some(w) = self.inner.watch.lock().unwrap().as_mut().filter(|w| w.id == id) {
            w.plan(planned);
            w.step(what, now);
        }
    }

    /// The job's record: the answer of its last step.
    fn watch_result(&self, id: &str, text: &str) {
        if let Some(w) = self.inner.watch.lock().unwrap().as_mut().filter(|w| w.id == id) {
            w.result(text);
        }
    }

    fn notes_waiting(&self, id: &str) -> bool {
        self.inner.st.lock().unwrap().notes.get(id).is_some_and(|n| !n.is_empty())
    }

    /// stop-words.js heedStopWord: a stop or wait word acted on at once, or None for a normal message.
    fn heed(&self, session: &str, text: &str) -> Option<Reply> {
        let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
        if !stop_words::on(&cfg) {
            return None;
        }
        let mut st = self.inner.st.lock().unwrap();
        // A card or a question waits for the user's answer: a bare "no" answers it.
        let word = stop_words::read(text, !st.approvals.is_empty())?;
        let id = target_job(&st.queue, session, word.kind)?;
        let job = st.queue.iter().find(|j| j.id == id)?.clone();
        // Careful (the owner): a bare "no" or an alarm only counts for a job running or waiting in this same chat. A
        // paused job, or one running in another chat, needs a plain command.
        let loose = word.bare || word.kind == stop_words::Kind::Alarm;
        if word.kind != stop_words::Kind::Resume && (job.state == "paused" || job.session != session) {
            if loose {
                return None;
            }
            if job.state == "paused" && (word.kind == stop_words::Kind::Pause || (word.kind == stop_words::Kind::Delay && word.ms.is_none())) {
                return None;
            }
        }
        let now = (self.inner.setup.now)();
        let line = match word.kind {
            stop_words::Kind::Resume => {
                if !self.resume_in(&mut st, &id) {
                    return None;
                }
                stop_words::RESUME.to_string()
            }
            stop_words::Kind::Stop => self.end_in(&mut st, &job)?,
            stop_words::Kind::Wrap => {
                if job.state == "working" && st.running.as_ref().is_some_and(|r| r.0 == id) {
                    if let Some(j) = st.queue.iter_mut().find(|j| j.id == id) {
                        j.stop_after = true;
                    }
                    stop_words::WRAP.to_string()
                } else {
                    self.end_in(&mut st, &job)?
                }
            }
            k => {
                // pause, delay and alarm all pause (nothing is lost); a delay with a time comes back by itself.
                let on = if k == stop_words::Kind::Alarm { if !job.last_step.is_empty() { job.last_step.clone() } else if job.state == "working" { stop_words::clip_text(&job.text, 60) } else { String::new() } } else { String::new() };
                if job.state != "paused" && !self.pause_in(&mut st, &id) {
                    return None;
                }
                Self::clear_delay(&mut st, &id);
                if k == stop_words::Kind::Delay {
                    if let Some(ms) = word.ms {
                        let at = now + ms;
                        if let Some(j) = st.queue.iter_mut().find(|j| j.id == id) {
                            j.resume_at = Some(at);
                        }
                        drop(st);
                        self.arm_delay(&id, at);
                        st = self.inner.st.lock().unwrap();
                    }
                }
                self.save_queue(&mut st);
                match k {
                    stop_words::Kind::Alarm => stop_words::alarm_line(&on),
                    stop_words::Kind::Delay => stop_words::delay_line(word.ms),
                    _ => stop_words::PAUSE.to_string(),
                }
            }
        };
        drop(st);
        self.inner.bus.send(json!({ "type": "busy-note", "sessionId": session, "text": line }));
        Some(Reply::ok(json!({ "jobId": null, "turnId": null, "ahead": 0, "answered": line, "heard": word.kind.name() })))
    }

    /// stop-words.js endJob and the line for it: a paused job is simply cancelled; the rest as Stop or Cancel.
    fn end_in(&self, st: &mut State, job: &Job) -> Option<String> {
        let waiting = job.state == "waiting" || job.state == "paused";
        let ok = if job.state == "paused" {
            let now = (self.inner.setup.now)();
            if let Some(j) = st.queue.iter_mut().find(|j| j.id == job.id) {
                j.state = "cancelled".into();
                j.paused_from = None;
                j.paused_at = None;
                j.done_at = Some(now);
            }
            self.save_queue(st);
            true
        } else {
            self.cancel_in(st, &job.id)
        };
        if !ok {
            return None;
        }
        Self::clear_delay(st, &job.id);
        Some(if waiting { stop_words::STOP_WAITING } else { stop_words::STOP }.to_string())
    }

    /// stop-words.js clearDelay: a delayed job's timer does nothing any more.
    fn clear_delay(st: &mut State, id: &str) {
        *st.delays.entry(id.to_string()).or_insert(0) += 1;
        if let Some(j) = st.queue.iter_mut().find(|j| j.id == id) {
            j.resume_at = None;
        }
    }

    /// stop-words.js armDelay: the job picks itself back up when its time is up (unless resumed, stopped or removed
    /// meanwhile). The wait is real time from now, whatever the desk's clock says.
    fn arm_delay(&self, id: &str, at: i64) {
        let gen = {
            let mut st = self.inner.st.lock().unwrap();
            let g = st.delays.entry(id.to_string()).or_insert(0);
            *g += 1;
            *g
        };
        let wait = (at - (self.inner.setup.now)()).max(0) as u64;
        let (me, id) = (self.clone(), id.to_string());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(wait));
            let mut st = me.inner.st.lock().unwrap();
            if st.delays.get(&id) != Some(&gen) {
                return;
            }
            let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return };
            if j.state != "paused" || j.resume_at.is_none() {
                return;
            }
            j.resume_at = None;
            let session = j.session.clone();
            if me.resume_in(&mut st, &id) {
                drop(st);
                me.inner.bus.send(json!({ "type": "busy-note", "sessionId": session, "text": stop_words::RESUMED_LATER }));
            }
        });
    }

    /// brain-queue.js cancelJob: a running job stops, a waiting one is cancelled.
    fn cancel_in(&self, st: &mut State, id: &str) -> bool {
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
        if j.state == "working" {
            return Self::stop_in(st, Some(id));
        }
        if j.state != "waiting" {
            return false;
        }
        j.state = "cancelled".into();
        self.save_queue(st);
        true
    }

    /// brain.js stop(id): the running job (that one, or any) stops.
    fn stop_in(st: &mut State, id: Option<&str>) -> bool {
        // With another device: it is told to stop.
        if let Some(a) = id.and_then(|i| st.away.get(i)) {
            a.stop();
            return true;
        }
        if id.is_none() && st.running.is_none() {
            st.away.values().for_each(|a| a.stop());
            return !st.away.is_empty();
        }
        match &st.running {
            Some((rid, flag)) if id.is_none_or(|i| i == rid) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }

    /// brain-queue.js pauseJob: a waiting job is held where it is in line; a running one stops after Bob lets go and
    /// keeps what it has done (Resume carries on from its last finished step).
    fn pause_in(&self, st: &mut State, id: &str) -> bool {
        let now = (self.inner.setup.now)();
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
        if j.state == "waiting" {
            j.state = "paused".into();
            j.paused_from = Some("waiting".into());
            j.paused_at = Some(now);
            self.save_queue(st);
            return true;
        }
        // A job with another device can be stopped, not paused.
        if j.state != "working" || j.extra.contains_key("away") {
            return false;
        }
        j.pausing = true;
        if Self::stop_in(st, Some(id)) {
            return true;
        }
        if let Some(j) = st.queue.iter_mut().find(|j| j.id == id) {
            j.pausing = false;
        }
        false
    }

    /// brain-queue.js resumeJob: a paused job goes back in line where it was, carrying on from its last finished step.
    fn resume_in(&self, st: &mut State, id: &str) -> bool {
        let now = (self.inner.setup.now)();
        Self::clear_delay(st, id);
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
        if j.state != "paused" {
            return false;
        }
        let from_working = j.paused_from.as_deref() == Some("working");
        j.pick_up = from_working && j.carry_on.is_some();
        if from_working {
            j.steps.clear();
            j.resumed = 0;
        }
        j.state = "waiting".into();
        j.paused_from = None;
        j.paused_at = None;
        j.error = None;
        j.at = now;
        self.save_queue(st);
        self.start_worker(st);
        true
    }

    /// GET /api/queue (queue-routes.js): Bob's jobs as Tasks shows them.
    pub fn queue_view(&self) -> Value {
        let st = self.inner.st.lock().unwrap();
        Value::Array(self.rows(&st))
    }

    /// brain-queue.js jobsView. The settings are read only when a job waits (the Gaming wait tag).
    fn rows(&self, st: &State) -> Vec<Value> {
        let mut jobs = self.job_views(st);
        jobs.extend(self.beside().map(|b| b.view()).unwrap_or_default());
        jobs
    }

    /// POST /api/queue/cancel, retry, pause, resume, move, remove and clear (queue-routes.js): { ok }, 404 when the
    /// job isn't there or can't take that.
    pub fn queue_button(&self, what: &str, body: &Value) -> Reply {
        let id = body.get("id").map(text_of).unwrap_or_default();
        let mut st = self.inner.st.lock().unwrap();
        // Stop or Remove on a row beside the jobs (a housekeeping round).
        if (what == "cancel" || what == "remove") && !st.queue.iter().any(|j| j.id == id) {
            drop(st);
            let ok = self.beside().is_some_and(|b| if what == "cancel" { b.cancel(&id) } else { b.remove(&id) });
            return Reply::json(if ok { 200 } else { 404 }, json!({ "ok": ok }));
        }
        let ok = match what {
            "cancel" => self.cancel_in(&mut st, &id),
            "retry" => self.retry_in(&mut st, &id),
            "pause" => self.pause_in(&mut st, &id),
            "resume" => self.resume_in(&mut st, &id),
            "move" => {
                let before = body.get("before").filter(|b| js::truthy(Some(b))).map(text_of);
                self.move_in(&mut st, &id, before.as_deref())
            }
            "remove" => self.remove_in(&mut st, &id),
            "clear" => {
                st.queue.retain(|j| j.state != "done" && j.state != "cancelled");
                // The housekeeping rounds clear with them (their own queue event first), then the queue is saved.
                if let Some(b) = self.beside() {
                    drop(st);
                    b.clear_finished();
                    st = self.inner.st.lock().unwrap();
                }
                self.save_queue(&mut st);
                return Reply::ok(json!({ "ok": true }));
            }
            _ => return Reply::err(404, "not found"),
        };
        Reply::json(if ok { 200 } else { 404 }, json!({ "ok": ok }))
    }

    /// brain-queue.js retryJob: an interrupted job carries on from where it stopped; a failed or cancelled one starts
    /// again from nothing. Either goes to the back of the line.
    fn retry_in(&self, st: &mut State, id: &str) -> bool {
        let now = (self.inner.setup.now)();
        let Some(i) = st.queue.iter().position(|j| j.id == id && ["interrupted", "failed", "cancelled"].contains(&j.state.as_str())) else { return false };
        let mut j = st.queue.remove(i);
        if j.state != "interrupted" {
            j.carry_on = None;
            j.before.clear();
            j.cut_step = None;
        }
        j.pick_up = j.state == "interrupted" && j.carry_on.is_some();
        j.extra.shift_remove("sentTo");
        j.resumed = 0;
        j.state = "waiting".into();
        j.error = None;
        j.at = now;
        j.done_at = None;
        j.steps.clear();
        st.queue.push(j);
        self.save_queue(st);
        self.start_worker(st);
        true
    }

    /// brain-queue.js moveJob: a waiting job goes in front of another waiting job (or to the back of the line).
    fn move_in(&self, st: &mut State, id: &str, before: Option<&str>) -> bool {
        let Some(from) = st.queue.iter().position(|j| j.id == id && j.waiting()) else { return false };
        if before == Some(id) {
            return false;
        }
        let job = st.queue.remove(from);
        let at = before.and_then(|b| st.queue.iter().position(|j| j.id == b && j.waiting())).unwrap_or(st.queue.len());
        st.queue.insert(at, job);
        self.save_queue(st);
        true
    }

    /// brain-queue.js removeJob: a waiting, paused or finished job goes at once; a running one is stopped and leaves
    /// the list when it has.
    fn remove_in(&self, st: &mut State, id: &str) -> bool {
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
        if j.state == "working" {
            j.drop_after = true;
            Self::stop_in(st, Some(id));
            self.save_queue(st);
            return true;
        }
        st.queue.retain(|j| j.id != id);
        self.save_queue(st);
        true
    }

    /// The running job's "Stop after this step" (job.stopAfter).
    /// When the job started (job.startedAt).
    fn started_of(&self, id: &str) -> Option<i64> {
        self.inner.st.lock().unwrap().queue.iter().find(|j| j.id == id).and_then(|j| j.started_at)
    }

    /// job-helps.js stopAfterStep: "Stop after this step" pressed for the running job (`id` empty: whichever runs).
    pub fn stop_after_step(&self, id: &str) -> bool {
        let mut st = self.inner.st.lock().unwrap();
        let Some(run) = st.running.as_ref().map(|r| r.0.clone()) else { return false };
        if !id.is_empty() && id != run {
            return false;
        }
        match st.queue.iter_mut().find(|j| j.id == run && j.state == "working") {
            Some(j) => {
                j.stop_after = true;
                true
            }
            None => false,
        }
    }

    fn stop_after_of(&self, id: &str) -> bool {
        self.inner.st.lock().unwrap().queue.iter().any(|j| j.id == id && j.stop_after)
    }

    /// What the running job is doing now (meanwhile.js watch.step), for the alarm word's line.
    fn note_step(&self, id: &str, what: &str) {
        if let Some(j) = self.inner.st.lock().unwrap().queue.iter_mut().find(|j| j.id == id) {
            j.last_step = what.to_string();
        }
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
        // A Files card's ticked rows (brain-asking.js out.picked).
        let rows = body.get("rows").and_then(Value::as_array).map(|a| super::files_hand::picked_of(a));
        // A card with every OK of a job on it (together.js): the steps ticked.
        let items = body.get("items").and_then(Value::as_array).map(|a| a.iter().take(200).cloned().collect());
        let note = body.get("note").and_then(Value::as_str).unwrap_or("").to_string();
        // A how-to card (howtos.rs): Save keeps the steps, with the name typed on the card; anything else drops them.
        if super::howtos::is_offer(&id) {
            let Ok(env) = (self.inner.setup.env)() else { return Reply::err(500, "The settings couldn't be read.") };
            let out = super::howtos::answer(&env.home.data_dir, &env.cfg, &id, body.get("allow") == Some(&Value::Bool(true)), &note, (self.inner.setup.now)(), new_uuid());
            self.inner.bus.send(json!({ "type": "approval-result", "id": id, "allowed": out["saved"].is_object() }));
            return Reply::ok(out);
        }
        // A card from a job another device is doing.
        if let Some(r) = self.answer_away(&id, body) {
            return r;
        }
        let tx = self.inner.st.lock().unwrap().approvals.remove(&id);
        let ok = tx.is_some_and(|t| t.send((answer, note, items, rows)).is_ok());
        Reply::json(if ok { 200 } else { 404 }, json!({ "ok": true }))
    }

    /// The walk-through card with this id, while it waits.
    pub fn walk(&self, id: &str) -> Option<super::walk::Walk> {
        self.inner.walks.lock().unwrap().get(id).cloned()
    }

    /// Notes on a waiting walk-through card what was saved or run from it.
    pub fn walk_did(&self, id: &str, note: impl FnOnce(&mut super::walk::Walk)) {
        if let Some(w) = self.inner.walks.lock().unwrap().get_mut(id) {
            note(w);
        }
    }

    /// How long a card waits for an answer (the tests' way to a short wait).
    pub fn set_card_wait(&self, wait: Duration) {
        self.inner.card_wait.store(wait.as_millis() as u64, Ordering::SeqCst);
    }

    fn card_wait(&self) -> Duration {
        Duration::from_millis(self.inner.card_wait.load(Ordering::SeqCst))
    }

    /// POST /api/stop: the running job stops. { stopped }.
    pub fn stop(&self) -> Reply {
        // Stop everything stops the Browser Hand's browser too (Bob: hands.js track).
        super::browser_hand::close_browser();
        let mut st = self.inner.st.lock().unwrap();
        let hit = Self::stop_in(&mut st, None);
        Reply::ok(json!({ "stopped": hit }))
    }

    /// hands.js stopEverything (POST /api/hands/stop-all): the running job and any card it waits on, every connected
    /// app started, the Apps helper and the browser; then Hands are switched off in Settings (and "Work without asking"
    /// with them, so it asks again next time). Returns how many things it stopped.
    pub fn stop_everything(&self) -> usize {
        let mut n = super::mcp_hand::stop_all_servers();
        n += usize::from(super::apps_hand::stop_helper());
        super::browser_hand::close_browser();
        let mut st = self.inner.st.lock().unwrap();
        n += usize::from(Self::stop_in(&mut st, None));
        n
    }

    /// Whether a job of this chat runs now (brain.turns), or sits in the queue in one of `states` (with None: in any
    /// state but done). redo.js chatBusy asks for waiting and working; compactChat and clearChat for anything not done.
    pub fn chat_has(&self, session: &str, states: Option<&[&str]>) -> bool {
        let st = self.inner.st.lock().unwrap();
        let running = st.running.as_ref().is_some_and(|(id, _)| st.queue.iter().any(|j| &j.id == id && j.session == session));
        running || st.queue.iter().any(|j| j.session == session && states.map_or(j.state != "done", |s| s.contains(&j.state.as_str())))
    }

    /// The finished jobs' times (housekeeping.js scan's "finished tasks").
    pub fn finished_times(&self) -> Vec<i64> {
        self.inner.st.lock().unwrap().queue.iter().filter_map(finished_at).collect()
    }

    /// The finished jobs `old` picks leave the queue, which is saved (housekeeping.js doItem "tasks"). How many went.
    pub fn drop_finished(&self, old: &dyn Fn(i64) -> bool) -> usize {
        let mut st = self.inner.st.lock().unwrap();
        let before = st.queue.len();
        st.queue.retain(|j| !finished_at(j).is_some_and(old));
        let gone = before - st.queue.len();
        self.save_queue(&mut st);
        gone
    }

    /// Whether a job runs or waits.
    pub fn busy(&self) -> bool {
        let st = self.inner.st.lock().unwrap();
        st.running.is_some() || st.queue.iter().any(|j| j.waiting())
    }

    /// Whether the model is being loaded after a job (`wake`).
    pub fn waking(&self) -> bool {
        self.inner.waking.load(Ordering::SeqCst)
    }

    /// The chat model's context size: the one the engine picked itself while it holds the model, else the setting's.
    fn chat_size(&self, cfg: &Value) -> Option<i64> {
        let (model, _, size) = crate::status::model_for(cfg, "bob");
        let link = &self.inner.setup.link;
        let own = link.current().filter(|(m, _)| *m == model && link.sizes_itself()).and_then(|(_, c)| c);
        own.map(|c| c as i64).or(size)
    }

    /// The chats with a job running or waiting.
    pub fn busy_sessions(&self) -> std::collections::HashSet<String> {
        let st = self.inner.st.lock().unwrap();
        st.queue.iter().filter(|j| j.state == "working" || j.waiting()).map(|j| j.session.clone()).collect()
    }

    /// amnesia.js amnesiaBusy: a turn runs now, or a job is working (a waiting or finished job doesn't count).
    /// share-brains.js guestRefusal's counts: jobs from other devices waiting or working, and jobs waiting.
    pub fn guest_counts(&self) -> (usize, usize) {
        let st = self.inner.st.lock().unwrap();
        let guests = st.queue.iter().filter(|j| j.extra.get("guest").is_some_and(|g| js::truthy(Some(g))) && (j.state == "working" || j.state == "waiting")).count();
        (guests, st.queue.iter().filter(|j| j.waiting()).count())
    }

    /// The jobs waiting or working (helloFor's queue).
    pub fn queue_count(&self) -> usize {
        self.inner.st.lock().unwrap().queue.iter().filter(|j| j.state == "working" || j.state == "waiting").count()
    }

    pub fn working_now(&self) -> bool {
        let st = self.inner.st.lock().unwrap();
        st.running.is_some() || st.queue.iter().any(|j| j.state == "working")
    }

    /// brain.memProject.clear() (Amnesia mode turned off): the project each chat was last on is forgotten.
    pub fn forget_mem_projects(&self) {
        self.inner.mem_project.lock().unwrap().clear();
    }

    /// brain.js setState: Bob's state for the status line, on the events stream (no turn id).
    /// The state now (brain.state.state), for a card to put back after it is answered.
    fn state_now(&self) -> String {
        self.inner.status.lock().unwrap()["state"].as_str().unwrap_or("").to_string()
    }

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
        if let Some(dir) = self.inner.setup.sessions.parent() {
            write_queue(&dir.join("queue.json"), &mut st.queue, (self.inner.setup.now)());
        }
        let jobs = self.rows(st);
        self.inner.bus.send(json!({ "type": "queue", "jobs": jobs }));
    }

    /// brain-queue.js saveQueue from a step of the running job.
    fn save_queue_now(&self) {
        let mut st = self.inner.st.lock().unwrap();
        self.save_queue(&mut st);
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
            // The shop's list first, so the queue is never held while the shop is asked.
            let dl = self.downloads().map(|d| d.states()).unwrap_or_default();
            let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
            let job = {
                let mut st = self.inner.st.lock().unwrap();
                let now = (self.inner.setup.now)();
                // Jobs another Mesh device should do leave the line first (away.rs).
                self.add_late(&mut st);
                self.away_pass(&mut st);
                let mut gave_up = false;
                let mut pick = None;
                for (i, j) in st.queue.iter_mut().enumerate() {
                    if !j.waiting() || j.drop_after || j.held_away(now) || !self.is_theirs(j) {
                        continue;
                    }
                    // 1.5.38: waits for the download it needs.
                    if j.after.is_some() && !download_ready(j, &dl) {
                        gave_up |= j.state == "interrupted";
                        continue;
                    }
                    // Put aside for a game: it waits until Gaming ends.
                    if j.parked {
                        if held_for_gaming(&cfg) {
                            continue;
                        }
                        j.parked = false;
                    }
                    // sessions.js waitsForGaming: in the Gaming session a job that needs the card waits in Tasks until
                    // the session changes (session_switched pumps again). With no Gaming brain, chat waits too, and
                    // says so once.
                    // A public room's job never runs on a computer that is gaming (sessions.js: job.guest.public).
                    if gaming(&cfg) && j.extra.get("guest").is_some_and(|g| g["public"] == true) {
                        continue;
                    }
                    // A chat head's words use nothing of this computer's card.
                    let away = j.kind == "chat" && crate::chat_heads::of_session(&j.session).is_some();
                    if !away && waits_for_gaming(&cfg, &j.kind, &j.effort) {
                        if j.kind == "chat" && no_gaming_brain(&cfg) && j.extra.get("gamingNoted").is_none() {
                            j.extra.insert("gamingNoted".into(), json!(true));
                            self.inner.bus.send(json!({ "type": "busy-note", "sessionId": j.session, "jobId": j.id, "text": GAMING_PAUSED_LINE }));
                        }
                        continue;
                    }
                    pick = Some(i);
                    break;
                }
                if gave_up {
                    self.save_queue(&mut st);
                }
                let Some(i) = pick else {
                    st.worker = false;
                    return;
                };
                let j = &mut st.queue[i];
                j.state = "working".into();
                j.started_at = Some(now);
                j.steps.clear();
                let job = j.clone();
                st.running = Some((job.id.clone(), Arc::new(AtomicBool::new(false))));
                self.save_queue(&mut st);
                // The rest would wait behind this one now.
                self.away_pass(&mut st);
                job
            };
            let stop = self.inner.st.lock().unwrap().running.as_ref().map(|r| r.1.clone()).unwrap();
            self.run_job(&job, &stop);
            let more = {
                let mut st = self.inner.st.lock().unwrap();
                st.running = None;
                self.add_late(&mut st);
                let now = (self.inner.setup.now)();
                st.queue.iter().any(|j| j.waiting() && !j.drop_after && j.after.is_none() && !j.held_away(now))
            };
            // brain-turns.js: pump first, then settle, so a waiting job keeps its brain.
            if !more {
                self.settle(crate::chat_heads::of_session(&job.session).is_some());
            }
        }
    }

    /// brain-loading.js settle, after a job: unless the chat is a big session (Coding), the chat brain comes back
    /// ("Always on" holds it; otherwise Bob goes back to his quick brain so a follow-up is answered fast), then the
    /// `brain` event. Node also lets go of other big brains here and starts the idle clock; one engine holds one brain
    /// here, so waking the chat brain is what swaps them. Node settles beside the next job; here the worker settles
    /// before it picks the next one up, so a message sent while the brain wakes waits for it (unproven in our lab, as
    /// we have yet to test how long that wait is on a real brain).
    /// After a chat head's job (`away`) nothing is loaded: its next message won't need a brain here.
    fn settle(&self, away: bool) {
        let Ok(env) = (self.inner.setup.env)() else { return };
        // brain-lanes.js settle: the reviewer loaded beside the main brain leaves after every job.
        if let Some(m) = self.inner.setup.link.drop_beside() {
            self.inner.bus.send(json!({ "type": "second-brain", "action": "leave", "model": m, "label": bob_label(&env.cfg, &m) }));
            self.inner.bus.send(json!({ "type": "brain" }));
        }
        if !away && crate::status::current_session(&env.cfg)["id"] != "coding" {
            self.wake(&env.cfg);
        }
        self.inner.bus.send(json!({ "type": "brain" }));
    }

    /// POST /api/wake (brain-loading.js wake('typing')): someone started typing, so the chat brain loads now on its own
    /// thread, unless a job runs or a load for this is already under way. Bob also stays light when another Bob is
    /// likely to think the message (borrowLikely); lending to another computer is Bob-Net's, not ported.
    pub fn wake_for_typing(&self) {
        if self.inner.st.lock().unwrap().running.is_some() || self.inner.waking.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            if let Ok(env) = (me.inner.setup.env)() {
                if me.inner.st.lock().unwrap().running.is_none() {
                    me.wake(&env.cfg);
                }
            }
            me.inner.waking.store(false, Ordering::SeqCst);
        });
    }

    /// brain-loading.js wake: the chat brain loaded at its size ("Waking up..." while it loads), unless it already is.
    /// Its size stands for fitCtx as the Low step's does (flow::LOW_CTX).
    fn wake(&self, cfg: &Value) {
        let (model, cpu, _) = crate::status::model_for(cfg, "bob");
        // In the Gaming session nothing loads on the card after a job (Gaming's brain is on the processor already).
        if model.is_empty() {
            return;
        }
        let link = self.inner.setup.link.clone();
        // One brain: the main brain already held, at whatever size, stays as it is (no reload for size alone); one
        // not held loads at the chat brain's size, as every step of a job asks.
        let held = link.current().is_some_and(|(m, _)| m == model);
        let (keep, ctx) = match flow::one_brain_ctx(cfg, held) {
            Some(None) => (true, None),
            Some(size) => (false, size),
            None => (false, flow::session_low_ctx(cfg, &model)),
        };
        let ctx = flow::picked_ctx(cfg, &model).or(ctx);
        let loaded = link.loaded(&model, ctx);
        if !keep && (cpu || !loaded) {
            // "Waking up..." only when the brain isn't held already (a processor brain is asked for again either way).
            if !loaded {
                self.set_state("waking", "Waking up...", Some(json!(model)), None);
                self.inner.bus.send(json!({ "type": "brain" }));
            }
            let _ = link.ensure_on(&model, ctx, cpu, &mut |_, _| {});
        }
        // wake's finally: idle again, or thinking when a message came in while it loaded.
        let running = self.inner.st.lock().unwrap().running.is_some();
        if !running {
            self.set_state("idle", "", None, None);
        } else if self.inner.status.lock().unwrap()["state"] == "waking" {
            self.set_state("thinking", "", None, None);
        }
        self.inner.bus.send(json!({ "type": "brain" }));
    }

    /// A chat's recent messages: a guest chat's from memory, any other's from its file (Locked while Lock my chats and
    /// memory is on and no key is held).
    fn session_msgs(&self, session: &str) -> Result<Vec<Value>, crate::chats::Locked> {
        if crate::chats::is_guest_id(session) {
            return Ok(self.guest_held(session).msgs);
        }
        let text = crate::chats::read_vault_text(&self.file_of(session))?;
        Ok(text.and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default())
    }

    /// A guest chat as held in memory (guest-chat.js): empty when nothing was said yet.
    pub fn guest_held(&self, id: &str) -> GuestChat {
        self.inner.guests.lock().unwrap().get(id).cloned().unwrap_or_default()
    }

    /// Holds a guest chat until it is left or the app closes. Never written to disk.
    pub fn set_guest(&self, id: &str, chat: GuestChat) {
        self.inner.guests.lock().unwrap().insert(id.to_string(), chat);
    }

    /// brain-chats.js forgetGuest: the guest chat was left. Its messages go, and its finished jobs leave Tasks; one
    /// still running is stopped first.
    pub fn forget_guest(&self, id: &str) {
        // A public room's last lines stay for its next job (mesh_jobs.rs).
        if !crate::chats::is_guest_id(id) || crate::mesh_jobs::is_room_chat(id) {
            return;
        }
        let running = self.inner.st.lock().unwrap().running.as_ref().map(|r| r.0.clone());
        let mine = |st: &State| st.queue.iter().filter(|j| j.session == id).map(|j| j.id.clone()).collect::<Vec<_>>();
        let ids = mine(&self.inner.st.lock().unwrap());
        if running.is_some_and(|r| ids.contains(&r)) {
            self.stop();
        }
        let mut st = self.inner.st.lock().unwrap();
        for j in st.queue.iter_mut().filter(|j| j.session == id && j.state == "working") {
            j.drop_after = true;
        }
        st.queue.retain(|j| j.session != id || j.state == "working");
        self.save_queue(&mut st);
        drop(st);
        for j in ids {
            crate::logbook::unhush(&j);
        }
        self.inner.guests.lock().unwrap().remove(id);
    }

    fn file_of(&self, session: &str) -> PathBuf {
        let clean: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        self.sessions_now().join(format!("{clean}.json"))
    }

    /// The chats of whoever is in (people.rs): the owner's, or a person's own. queue.json stays beside the owner's.
    fn sessions_now(&self) -> PathBuf {
        match self.data_dir() {
            Some(d) if crate::people::current(d).is_some() => crate::people::sessions_dir(d),
            _ => self.inner.setup.sessions.clone(),
        }
    }

    fn data_dir(&self) -> Option<&Path> {
        self.inner.setup.sessions.parent()
    }

    /// job-home.js homeOpen: the person who sent this job is in now. A job from before jobs kept that belongs to
    /// whoever is in.
    fn is_theirs(&self, j: &Job) -> bool {
        j.no_home || self.data_dir().is_none_or(|d| crate::people::now_id(d) == j.who)
    }

    /// The jobs as Tasks shows them: only those of whoever is in.
    fn job_views(&self, st: &State) -> Vec<Value> {
        let cfg = if st.queue.iter().any(Job::waiting) { (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null) } else { Value::Null };
        st.queue.iter().filter(|j| !j.drop_after && self.is_theirs(j)).map(|j| j.view(&cfg)).collect()
    }

    /// The jobs of whoever is in, as Tasks shows them, without the rows beside them (checkins.rs reads them).
    pub fn tasks(&self) -> Vec<Value> {
        self.job_views(&self.inner.st.lock().unwrap())
    }

    /// How many OK cards wait for an answer.
    pub fn cards_waiting(&self) -> usize {
        self.inner.bus.cards.lock().unwrap().len()
    }

    /// Someone else is in now (people.rs): what the desk kept about the chats of the one before is dropped, every
    /// window's events end (each opens them again), and jobs that waited for this person may start.
    pub fn person_changed(&self) {
        self.inner.sticky.lock().unwrap().clear();
        self.inner.steady.lock().unwrap().clear();
        self.inner.mem_project.lock().unwrap().clear();
        self.inner.today_ok.lock().unwrap().clear();
        self.inner.offers.lock().unwrap().clear();
        self.inner.bus.cards.lock().unwrap().clear();
        self.inner.notes_project.lock().unwrap().clear();
        if let Some(d) = self.data_dir() {
            super::meaning::forget_person(d);
        }
        self.end_windows();
        self.kick();
    }

    /// Every window's events stream ends (server.js: for (const c of clients) c.end()).
    pub fn end_windows(&self) {
        self.inner.bus.end_windows();
    }

    /// brain-turns.js startTurn and run, for one job.
    fn run_job(&self, job: &Job, stop: &Arc<AtomicBool>) {
        let s = &self.inner.setup;
        let bus = self.inner.bus.clone();
        let (turn_id, session) = (job.id.clone(), job.session.clone());
        // Quick brain sees the job: the job's record starts with it (brain-turns.js watch.start) and takes the words it
        // writes and the copies that take over.
        *self.inner.watch.lock().unwrap() = Some(super::quick::Watch::start(&job.id, &job.text, "Normal", (s.now)()));
        let watch = self.clone();
        let emit = move |ev: Value| {
            if ev["type"] == "token" || (ev["type"] == "hat" && super::truthy(ev.get("copy"))) {
                let now = (watch.inner.setup.now)();
                if let Some(w) = watch.inner.watch.lock().unwrap().as_mut().filter(|w| w.id == turn_id) {
                    if ev["type"] == "token" {
                        w.wrote(ev["text"].as_str().unwrap_or(""));
                    } else {
                        w.step(&format!("{} took over ({})", js::string(ev.get("copy")), ev["label"].as_str().filter(|l| !l.is_empty()).unwrap_or("a copy")), now);
                    }
                }
            }
            let mut m: Map<String, Value> = ev.as_object().cloned().unwrap_or_default();
            m.insert("turnId".into(), json!(turn_id));
            m.insert("sessionId".into(), json!(session));
            bus.send(Value::Object(m));
        };
        let started = (s.now)();
        emit(json!({ "type": "start", "text": js::slice(&job.text, 140) }));
        // 1.5.38: picked up after a pause or a restart.
        if job.pick_up {
            emit(json!({ "type": "announce", "text": handoff::carry_on_line(&job.before, job.cut_step.as_ref()) }));
        }
        // brain-run-on.js runOn: Bob is thinking (the model he last had stays on the status line). With pictures
        // attached, once they are looked at (Live::asked).
        if job.refs.is_empty() {
            self.set_state("thinking", "", None, None);
        }
        let file = self.file_of(&job.session);
        // A locked chat no key opens (locked since the message was sent): the turn stops below, and nothing is written.
        let (mut msgs, locked) = match self.session_msgs(&job.session) {
            Ok(m) => (m, false),
            Err(_) => (Vec::new(), true),
        };
        let base = msgs.len();
        let register = |id: &str| {
            let (tx, rx) = mpsc::channel();
            self.inner.st.lock().unwrap().approvals.insert(id.to_string(), tx);
            rx
        };
        let forget = |id: &str| {
            self.inner.st.lock().unwrap().approvals.remove(id);
        };
        // A chat head's own chat runs on that head (chat_heads.rs), when it may answer.
        let head = crate::chat_heads::of_session(&job.session);
        let env = (s.env)().and_then(|mut e| {
            // A locked chat no key opens: nothing runs. A job from another device reads nothing of the owner's.
            if locked || (crate::vault::shut(&e.cfg) && !job.extra.contains_key("guest")) {
                return super::stop_plainly(crate::vault::LOCKED);
            }
            if job.extra.contains_key("guest") {
                e.cfg[crate::chat_heads::GUEST] = json!(true);
            }
            if let Some(h) = head {
                let Some(m) = e.machine.as_ref() else { return super::stop_plainly("The chat head can't be used: this computer's details weren't read for this job.") };
                if let Err(why) = crate::chat_heads::ready(&e.cfg, m, h) {
                    return super::stop_plainly(why);
                }
                e.cfg = crate::chat_heads::head_cfg(&e.cfg, h, &job.effort);
            }
            Ok(e)
        });
        // The chat brain's memory (the Size setting), for the trim when the chat is saved (chats::Fit). The count kept
        // is saveSession's historyKeep, by that size (brain-mode.js chatBrain).
        let size = if head.is_some() { Some(crate::chat_heads::CTX as i64) } else { env.as_ref().ok().and_then(|e| self.chat_size(&e.cfg)) };
        let keep = chats::history_keep(size.unwrap_or(0));
        let mut live = Live { redo: job.extra.get("redo").and_then(Value::as_str).map(str::to_string), emit: &emit, link: s.link.as_ref(), stop, register: &register, forget: &forget, now: &s.now, trace: Vec::new(), stats: None, outside_read: false, pages: Arc::default(), looked: Default::default(), kept_for: Default::default(), shelf_given: Default::default(), mail_read: false, loaded: Vec::new(), ask_id: None, env: None, model: String::new(), corrections: Vec::new(), strikes: guards::Strikes::default(), answers: together::Answers::default(), media: Vec::new(), offered: Vec::new(), last_failed: None, session: job.session.clone(), offers: &self.inner.offers, desk: self, job: job.id.clone(), copy: String::new(), hat: None, own_started: None, own_scope: None, ledger: handoff::Ledger::default(), carry_on: job.carry_on.clone(), before: job.before.clone(), picks: Default::default(), rows: Default::default(), said: Default::default(), deny_note: Default::default(), receipt: Vec::new(), plan: Default::default(), waited: Default::default(), time_ends: None, time_up: false, made_now: Vec::new(), reads: Default::default(), cut: 0, quiet: false, free_searches: Default::default(), cloud_said: false, speeds: Vec::new(), timed_out: Default::default(), tool_fails: Default::default(), howto_trail: Vec::new(), howto_used: None, howto_offered: false, refs: job.refs.clone(), looking: None, thinking_later: !job.refs.is_empty(), painted: Default::default(), turn_text: job.text.clone(), wants_edit: (false, None), q: Default::default(), switch_to: None, switched_to: job.extra.get("switchedTo").and_then(Value::as_str).map(str::to_string), thought: Default::default(), job_refs: job.refs.len(), rent: Rent::of(job), borrowing: None, review_far: None, guest: job.extra.contains_key("guest"), decided: Vec::new(), left: Default::default(), given: None, map: String::new(), trail: std::sync::Mutex::new(crate::lightwell_browse::Trail::new(&job.text)) };
        let mut clock = Clock { start_ms: started, step_ms: 0, sent: 0, zone: s.zone.clone(), offset: None };
        // A job from another device runs with its own few tools and nothing of the owner's (mesh_jobs.rs guest_cfg); a
        // guest chat with no memory, about-me or how-tos.
        let guest = job.extra.contains_key("guest") || crate::chats::is_guest_id(&job.session);
        let res = env.and_then(|mut env| {
            if let Some(g) = job.extra.get("guest") {
                env.cfg = crate::mesh_jobs::guest_cfg(&env.cfg, g);
            } else if guest {
                crate::mesh_jobs::hush(&mut env.cfg);
            }
            // Only here does what self-improvement found go into use, never in the middle of a chat.
            if base == 0 && !guest {
                crate::improve::go_live(&env.home);
                crate::improve_lora::renew(&env.home, &env.cfg);
            }
            live.env = Some(env.clone());
            // The clock in Bob's time zone, read fresh for each job (a changed setting counts at once).
            if env.machine.is_some() {
                clock.zone = env.zone();
                clock.offset = Some(env.zone_offset(started)?);
            }
            // brain-chats.js recall: the pinned messages, the chat's summary, the topic notes, the memory lines and the
            // quick notes that fit, in the turn note.
            let today = clock.today_if(super::recall::expiry_on(&env.cfg))?;
            // The Memory slot's embedding model, while it is in use anyway (meaning.rs): never for another Bob's job.
            // brain-run-on.js again: the same ask runs a second time (a session switch, Try again, Edit).
            let again = (live.switched_to.is_some() || live.redo.is_some()) && msgs.iter().rfind(|m| m["role"] == "user").is_some_and(|u| flow::hats_text(u).starts_with(&job.text));
            let embed: Option<Arc<super::meaning::Embed>> = if super::meaning::wanted(&env.cfg) && !guest { super::meaning::live(&env.cfg).map(Arc::from) } else { None };
            let mut q = None;
            if guest {
                // Only this chat's own early part, when "Sum up and carry on" put it away.
                let sum = self.guest_held(&job.session).summary;
                env.recalled = if sum.is_empty() { sum } else { super::recall::earlier(&sum) };
                self.inner.notes_project.lock().unwrap().clear();
            } else {
                let (recalled, notes_project, by) = super::recall::recall_by(&env, &job.session, &job.text, &mut self.inner.mem_project.lock().unwrap(), &today, embed.clone());
                env.recalled = recalled;
                q = by;
                *self.inner.notes_project.lock().unwrap() = notes_project;
            }
            // brain-run-on.js: the tool groups the message means, as well as the ones its words name. Not for a run
            // again after a session switch, nor with Send all tools on.
            if let Some(e) = embed {
                if !again && !super::is_true(&env.cfg, "/allTools") {
                    let groups = tools::usable_groups(&env)?;
                    env.meaning_groups = super::meaning::meaning_groups(&env, &job.text, groups, q.clone(), e);
                }
            }
            live.env = Some(env.clone());
            // Learn how-tos: a saved how-to that closely fits this request rides in the turn note (howtos.rs).
            if super::howtos::on(&env.cfg) && !guest && !again {
                if let Some(h) = super::howtos::find_match_by(&env.home.data_dir, &job.text, (s.now)(), q.as_deref()) {
                    emit(json!({ "type": "tool", "name": "howto", "summary": super::howtos::using_line(&h) }));
                    let note = super::howtos::prompt(&h, &super::who(&env.cfg));
                    env.recalled = if env.recalled.is_empty() { note } else { format!("{}\n\n{note}", env.recalled) };
                    live.howto_used = Some(h);
                }
            }
            // What the knowledge library has on the message rides in the turn note, so nobody has to say "look it up".
            // Not for another device's job: the library is this one's.
            if crate::knowledge::tool_on(&env.cfg) && !job.extra.contains_key("guest") {
                let began = Instant::now();
                let today = run_tools::ymd((s.now)());
                if let Some(got) = crate::knowledge::given(&crate::library::dir(&env.home), &env.cfg, &job.text, &today, KNOWLEDGE_WAIT) {
                    let (note, n, kept) = (got.full(), got.count(), got.looked_up());
                    live.outside_read |= !kept.is_empty();
                    live.kept_for.extend(kept);
                    live.shelf_given.extend(got.packs().map(crate::lightwell_again::key));
                    let what = format!("Found {n} {} in the knowledge library", if n == 1 { "entry" } else { "entries" });
                    emit(json!({ "type": "tool", "name": "lookup", "summary": what }));
                    live.trace.push(json!({ "tool": "lookup", "what": what, "ok": true, "ms": began.elapsed().as_millis() as i64, "chars": js::len16(&note), "result": js::slice(&note, 1000) }));
                    env.recalled = if env.recalled.is_empty() { note } else { format!("{}\n\n{note}", env.recalled) };
                    live.given = Some(got);
                }
                // The library's map goes in the same late note, so the prompt cache holds.
                if !crate::lightwell::small_talk(&job.text) {
                    let map = crate::lightwell_browse::note(&crate::library::dir(&env.home), &env.cfg);
                    if !map.is_empty() {
                        live.map = map.clone();
                        env.recalled = if env.recalled.is_empty() { map } else { format!("{}\n\n{map}", env.recalled) };
                    }
                }
            }
            flow::turn(&env, &mut msgs, &mut Vec::new(), &job.text, &job.effort, &mut live, &mut clock)
        });
        if res.is_ok() && !stop.load(Ordering::SeqCst) {
            live.howto_after(&job.session, &job.text, guest);
        }
        // brain-turns.js: notes the job never read are said, so they aren't lost.
        let left: Vec<String> = self.take_notes(&job.id).into_iter().map(|n| n.0).collect();
        if !left.is_empty() {
            emit(json!({ "type": "announce", "text": super::job_helps::note_missed_line(&left) }));
        }
        let mut watch = self.inner.watch.lock().unwrap();
        if watch.as_ref().is_some_and(|w| w.id == job.id) {
            *watch = None;
        }
        drop(watch);
        // run()'s finally: corrected answers tried again are marked replaced, each correction is a step in "How I got
        // here" (honesty-score.js), then which message the chat shows as the answer, and the rest marked as steps.
        mark_replaced(&mut msgs[base..]);
        let label = if live.model.is_empty() { String::new() } else { brain_label(live.cfg_now(), &live.model) };
        for (text, kind) in live.corrections.iter().take(6) {
            live.trace.push(correction_step(text, kind, &label));
        }
        let (mut shown, correction, checked, fin_at) = pick_answer(&mut msgs[base..]);
        // plain-reply.js: the final answer in plain words, in the chat and in what the window shows.
        if let Some(m) = fin_at.filter(|_| !live.guest).map(|i| &mut msgs[base + i]) {
            shown = super::plain_reply::plain(&shown);
            m["content"] = json!(shown);
        }
        if res.is_ok() && !stop.load(Ordering::SeqCst) && correction.is_none() {
            live.keep_looked_up(&shown);
        }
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
                // Nov 12: Pause in Tasks (or a wait word), not a stop: it keeps what it has done.
                if self.pause_here(&job.id, &live.ledger) {
                    emit(json!({ "type": "token", "text": format!("\n\n*({PAUSED_LINE})*") }));
                } else if self.park_here(&job.id, &live.ledger) {
                    emit(json!({ "type": "token", "text": format!("\n\n*({ASIDE_LINE})*") }));
                } else {
                    emit(json!({ "type": "token", "text": STOPPED_LINE }));
                }
            } else {
                let text = e.to_string();
                emit(json!({ "type": "error", "text": text }));
                if !msgs.last().is_some_and(|m| m["role"] == "assistant" && js::truthy(m.get("failed"))) {
                    msgs.push(json!({ "role": "assistant", "content": "", "correction": js::slice(&text, 400), "failed": true, "at": (s.now)() }));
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
        // What the engine really holds the brain with, when a reply said so; else the Size setting.
        let memory = live.stats.map(|(_, ctx)| ctx as usize).filter(|c| *c > 0).or(size.map(|c| c as usize)).unwrap_or(flow::LOW_CTX as usize);
        let fit = chats::Fit { keep, ctx: memory };
        let save = |msgs: &mut Vec<Value>, cut: usize| self.save(&file, msgs, &fit, cut, &job.session);
        save(&mut msgs, live.cut);
        if let Some(id) = last_answer(&msgs).and_then(|i| msgs[i].get("id").cloned()) {
            emit(json!({ "type": "answer-id", "id": id }));
        }
        if let Some((used, ctx)) = live.stats {
            if let Some(i) = last_answer(&msgs) {
                msgs[i]["fill"] = json!({ "used": used, "ctx": ctx });
                save(&mut msgs, 0);
            }
            emit(json!({ "type": "chat-fill", "used": used, "ctx": ctx }));
        }
        // The reply's speed (speed.rs): saved with the answer, shown in the chat, and in the Speed history when on.
        if let Some(sp) = super::speed::turn(&live.speeds) {
            if let Some(i) = last_answer(&msgs) {
                msgs[i]["speed"] = sp.clone();
                save(&mut msgs, 0);
            }
            if let (Some(env), false) = (&live.env, guest) {
                keep_speed_history(&env.cfg, &live.speeds, (s.now)());
            }
            emit(json!({ "type": "reply-speed", "speed": sp }));
        }
        // assume.js: what was decided alone goes under the answer, for the person to check.
        if !live.decided.is_empty() && !live.guest {
            let list = Value::Array(live.decided.iter().map(super::decisions::Decision::view).collect());
            if let Some(i) = last_answer(&msgs) {
                msgs[i]["decisions"] = list.clone();
                self.save(&file, &mut msgs, &fit, 0, &job.session);
            }
            emit(json!({ "type": "decisions", "list": list }));
        }
        // A guest chat's job doesn't wait in Tasks either: nothing of it is kept.
        let left: Vec<String> = if res.is_ok() && !live.guest && !crate::chats::is_guest_id(&job.session) { live.left.borrow().iter().map(|l| l.1.clone()).collect() } else { Vec::new() };
        if !left.is_empty() {
            emit(json!({ "type": "announce", "text": super::decisions::left_line(&left) }));
        }
        emit(json!({ "type": "done" }));
        // startTurn's finally: idle once no turn runs, then the job's end on the Tasks list.
        self.set_state("idle", "", None, None);
        let mut st = self.inner.st.lock().unwrap();
        if let Some(j) = st.queue.iter_mut().find(|j| j.id == job.id) {
            let (state, error) = match &res {
                Ok(()) if !left.is_empty() => ("interrupted", Some(super::decisions::PARKED.to_string())),
                Ok(()) => ("done", None),
                Err(_) if j.state == "paused" => ("paused", None),
                // Put aside for a game: back in line, or waiting for Carry on (park_here).
                Err(_) if j.state == "waiting" => ("waiting", None),
                Err(_) if j.state == "interrupted" => ("interrupted", j.error.take()),
                Err(_) if stop.load(Ordering::SeqCst) => ("cancelled", None),
                Err(e) => ("failed", Some(js::slice(&e.to_string(), 200))),
            };
            j.state = state.into();
            j.error = error;
            // A step nobody gave an OK for: the job waits in Tasks, and Carry on asks again.
            if state == "interrupted" {
                j.handoff = Some(live.ledger.view());
                j.plan_carry_on();
                j.cut_step = None;
                let why = super::decisions::carry_on_why(&left);
                j.carry_on = Some(match j.carry_on.take() {
                    Some(note) => format!("{why}{}", note.find('\n').map_or("]", |i| &note[i..])),
                    None => format!("{why}]"),
                });
            }
            // The job's record, short once it is over (handoff.js slimHandoff).
            j.handoff = Some(handoff::slim(&live.ledger.view()));
            // Carried on (or not) once; the note isn't used again. Pause pressed just as the reply finished: it simply
            // finished.
            j.pausing = false;
            if state != "waiting" {
                j.parked = false;
            }
            if !["paused", "interrupted", "waiting"].contains(&state) && j.after.is_none() {
                j.carry_on = None;
                j.before.clear();
                j.cut_step = None;
                j.pick_up = false;
            }
            // The rented model couldn't take it: the job isn't approved any more, and Tasks says it ran here.
            if live.rent.fell {
                j.extra.insert("ranHere".into(), json!(true));
                j.extra.insert("rentOk".into(), json!(false));
            }
            if j.again.is_none() {
                j.extra.shift_remove("rentAgain");
            }
            j.done_at = Some((s.now)());
            let after = if state == "done" { "completed" } else { state };
            for step in j.steps.iter_mut().filter(|x| x["state"] == "in progress") {
                step["state"] = json!(after);
            }
            if state == "waiting" {
                j.done_at = None;
                j.steps.clear();
            }
            // Set it up pressed while this reply was still going: back in line, carrying on with its note.
            if let Some(note) = j.again.take().filter(|_| j.state != "cancelled") {
                j.carry_on = Some(note);
                j.state = "waiting".into();
                j.error = None;
                j.done_at = None;
                j.steps.clear();
                j.at = (s.now)();
                let i = st.queue.iter().position(|x| x.id == job.id).unwrap();
                let j = st.queue.remove(i);
                st.queue.push(j);
            }
        }
        // 1.5.41: Bob picked another session for this job: it goes back to the front of the line and runs again there.
        let switch = live.switch_to.clone().filter(|_| st.queue.iter().any(|x| x.id == job.id && x.state == "done"));
        if let Some((id, _)) = &switch {
            let i = st.queue.iter().position(|x| x.id == job.id).unwrap();
            let mut j = st.queue.remove(i);
            j.extra.insert("switchedTo".into(), json!(id));
            j.state = "waiting".into();
            j.error = None;
            j.done_at = None;
            j.steps.clear();
            st.queue.insert(0, j);
        }
        // Told to wait for a download while it ran: back in line (its doneAt and steps stay, as in Node).
        if let Some(i) = st.queue.iter().position(|x| x.id == job.id && x.after.is_some() && x.state != "cancelled") {
            let mut j = st.queue.remove(i);
            j.state = "waiting".into();
            j.error = None;
            j.at = (s.now)();
            st.queue.push(j);
        }
        // A job from another device leaves nothing here but what the devices chat keeps.
        if job.extra.contains_key("guest") && !st.queue.iter().any(|j| j.id == job.id && j.waiting()) {
            self.end_guest_chat(&job.session);
        }
        self.save_queue(&mut st);
        drop(st);
        if let (Some((id, why)), Some(env)) = (switch, live.env.as_ref()) {
            self.auto_switch(env, &id, &why);
        }
        // A hired machine stops once no job uses it.
        self.inner.rentals.job_done(self, &job.id);
        self.touch();
    }

    /// brain-loading.js autoSwitch and setSession, for Bob's own pick: saved like a pick on the chat page (picked by
    /// Bob), the queue saved again and the chat page told. The engine loads the session's brain with the next job.
    fn auto_switch(&self, env: &Env, id: &str, why: &str) {
        if crate::status::current_session(&env.cfg)["id"] == id {
            return;
        }
        let Some(machine) = env.machine.as_ref() else { return };
        let Ok(view) = super::auto_session::save_pick(&env.home, machine, id) else { return };
        crate::logbook::log(&env.cfg, "session", &format!("now {id} (Bob's pick{})", if why.is_empty() { String::new() } else { format!(": {why}") }));
        // The brains of the old session are let go (no turn runs now), so the new session's set fits.
        self.inner.setup.link.unload_all();
        let mut st = self.inner.st.lock().unwrap();
        self.save_queue(&mut st);
        drop(st);
        self.inner.bus.send(json!({ "type": "session", "session": view, "by": "bob", "pickedBy": "bob" }));
    }

    /// brain-queue.js pauseHere: the running job was stopped for Pause; what it finished is noted, so Resume can carry
    /// on from there. False when it was a plain stop.
    fn pause_here(&self, id: &str, ledger: &handoff::Ledger) -> bool {
        let now = (self.inner.setup.now)();
        let mut st = self.inner.st.lock().unwrap();
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
        if !j.pausing || j.drop_after {
            return false;
        }
        j.pausing = false;
        j.handoff = Some(ledger.view());
        j.plan_carry_on();
        j.state = "paused".into();
        j.paused_from = Some("working".into());
        j.paused_at = Some(now);
        // With the state, not only at the job's end: a queue event may go out in between.
        j.done_at = Some(now);
        j.error = None;
        true
    }

    /// brain-loading.js parkJob: the running job was stopped for a game. It goes back in line, carrying on from its last
    /// finished step once Gaming ends; one cut off in a step that may be half done waits in Tasks for Carry on. False
    /// when it was a plain stop.
    fn park_here(&self, id: &str, ledger: &handoff::Ledger) -> bool {
        let now = (self.inner.setup.now)();
        let mut st = self.inner.st.lock().unwrap();
        let Some(j) = st.queue.iter_mut().find(|j| j.id == id) else { return false };
        if !j.parked || j.drop_after {
            return false;
        }
        j.handoff = Some(ledger.view());
        if j.plan_carry_on() == "wait" {
            j.state = "interrupted".into();
            j.error = Some(handoff::interrupted_note(j.handoff.as_ref()));
        } else {
            j.state = "waiting".into();
            j.pick_up = true;
            j.at = now;
            j.error = None;
        }
        true
    }

    /// brain-chats.js saveSession: every user and assistant message gets an id and a time, the chat is trimmed in
    /// chunks to fit (chats::trim_chunked; the first `cut` messages go first, as the turn left them out), the older
    /// ones go to its older file, pictures stay on the shelf, and the file is written in one go.
    ///
    /// A guest chat is kept in memory only.
    fn save(&self, file: &std::path::Path, msgs: &mut Vec<Value>, fit: &chats::Fit, cut: usize, session: &str) {
        if crate::chats::is_guest_id(session) {
            chats::stamp(msgs, (self.inner.setup.now)(), new_msg_id);
            if crate::mesh_jobs::is_room_chat(session) {
                return self.keep_guest_chat(session, msgs);
            }
            let dropped = chats::trim_chunked(msgs, fit, cut);
            let mut g = self.guest_held(session);
            g.older.extend(chats::older_of(&dropped));
            g.msgs = msgs.clone();
            self.set_guest(session, g);
            return;
        }
        chats::save_turn(file, &self.sessions_now(), session, msgs, fit, cut, (self.inner.setup.now)(), new_msg_id);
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

/// POST /api/hands/stop-all (hands-routes.js, hands.js stopEverything): everything a Hand keeps running stops, and
/// Hands are switched off in Settings until the person turns them on again. Answers { stopped, ...the Hands view }.
pub fn post_hands_stop_all(b: &crate::Brain, c: &crate::Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Hands can only be changed on this computer itself.");
    }
    let n = b.desk().stop_everything();
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    let mut h = crate::hands::settings(&s.cfg);
    h["enabled"] = json!(false);
    h["free"] = json!(false);
    if let Err(e) = s.save(&json!({ "hands": crate::config::clean_hands(&h) })) {
        return Reply::err(409, &e.to_string());
    }
    crate::logbook::log(&s.cfg, "hands", &format!("STOP EVERYTHING pressed: stopped {n} thing{}, all Hands off, asking again", if n == 1 { "" } else { "s" }));
    let r = crate::hands::get_hands(b, c);
    let mut body = json!({ "stopped": n });
    if let (Some(o), Some(v)) = (body.as_object_mut(), r.body.as_object()) {
        for (k, x) in v {
            o.insert(k.clone(), x.clone());
        }
    }
    Reply::ok(body)
}

/// POST /api/stop (queue-routes.js): the running job stops.
pub fn post_stop(b: &crate::Brain, _c: &crate::Call) -> Reply {
    b.desk().stop()
}

/// POST /api/stop-after { id } (job-helps.js stopAfterStep): the step running now finishes, then Bob answers.
pub fn post_stop_after(b: &crate::Brain, c: &crate::Call) -> Reply {
    let id = c.body.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
    Reply::ok(json!({ "ok": b.desk().stop_after_step(&id) }))
}

/// One Hand card or command in progress, counted while it lives.
struct Busy<'a>(&'a std::sync::atomic::AtomicUsize);

impl<'a> Busy<'a> {
    fn new(n: &'a std::sync::atomic::AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Busy(n)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// POST /api/hands/hold { held } (hands-routes.js, hands.js holdHands): the chat-page Hands switch. true stops every
/// running command, answers waiting Hand cards No and keeps every Hand from being used, without changing the rest of
/// Settings; false lets them carry on, only while Settings has Hands on. Answers the Hands view, with { stopped } when
/// it stopped them.
pub fn post_hands_hold(b: &crate::Brain, c: &crate::Call) -> Reply {
    let held = c.body.as_ref().and_then(|v| v.get("held")) == Some(&Value::Bool(true));
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    let cur = crate::hands::settings(&s.cfg);
    if !held && cur["enabled"] != true {
        return Reply::err(400, "Hands are off in Settings. Turn them on there first (Settings, Hands).");
    }
    let desk = b.desk();
    let stopped = if held {
        let n = desk.inner.hand_busy.load(Ordering::SeqCst);
        desk.inner.hold_gen.fetch_add(1, Ordering::SeqCst);
        n
    } else {
        0
    };
    let mut next = js::spread(Some(&cur));
    next.insert("held".into(), Value::Bool(held));
    let next = crate::config::clean_hands(&Value::Object(next));
    if let Err(e) = s.save(&json!({ "hands": next })) {
        return Reply::err(500, &format!("The Hands switch couldn't be saved: {e}"));
    }
    desk.broadcast(json!({ "type": "hands", "settings": next }));
    crate::logbook::log(&s.cfg, "hands", &if held { format!("Hands switch on the chat page: stopped ({stopped} thing{} stopped)", if stopped == 1 { "" } else { "s" }) } else { "Hands switch on the chat page: back on".to_string() });
    let view = crate::hands::get_hands(b, c);
    if !held {
        return view;
    }
    let mut out = json!({ "stopped": stopped });
    if view.status == 200 {
        for (k, x) in view.body.as_object().cloned().unwrap_or_default() {
            out[k] = x;
        }
    }
    Reply::ok(out)
}

/// POST /api/jobs/undo { id } (server.js, Jobs): Undo one file change from a job receipt (the person's own click).
pub fn post_jobs_undo(b: &crate::Brain, c: &crate::Call) -> Reply {
    let id = c.body.as_ref().and_then(|v| v.get("id")).map(text_of).unwrap_or_default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    match super::job_helps::undo_receipt(&b.home.data_dir, &id, now) {
        Ok(r) => {
            let mut out = json!({ "ok": true });
            for (k, v) in r.as_object().cloned().unwrap_or_default() {
                out[k] = v;
            }
            Reply::ok(out)
        }
        Err(e) => Reply::err(400, &e),
    }
}

/// GET /api/turn-changes?session= (server.js, item 238): the messages in a chat whose turn has changes to undo.
pub fn get_turn_changes(b: &crate::Brain, c: &crate::Call) -> Reply {
    let session = c.query.iter().find(|(k, _)| k == "session").map(|(_, v)| v.clone()).unwrap_or_else(|| "main".into());
    Reply::ok(json!({ "asks": turn_changes::changed_turns(&b.home.data_dir, &session) }))
}

/// POST /api/turn-undo { sessionId, askId } (server.js, item 238): Undo a whole turn from the ... menu on a message.
pub fn post_turn_undo(b: &crate::Brain, c: &crate::Call) -> Reply {
    let body = c.body.clone().unwrap_or(Value::Null);
    let session = body.get("sessionId").filter(|v| js::truthy(Some(v))).map(text_of).unwrap_or_else(|| "main".into());
    let ask = body.get("askId").filter(|v| js::truthy(Some(v))).map(text_of).unwrap_or_default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    turn_changes::undo_reply(&b.home.data_dir, &session, &ask, now)
}

/// brain-queue.js downloadReady: true once every download the job waits for is done. One that failed or was
/// cancelled (or left the list) sends the job to Tasks as interrupted with a plain reason; queued, running or paused,
/// it keeps waiting.
fn download_ready(job: &mut Job, dl: &[(String, String)]) -> bool {
    let Some(after) = job.after.clone() else { return true };
    let ids: Vec<String> = match after.get("ids").and_then(Value::as_array) {
        Some(a) => a.iter().map(|x| js::string(Some(x))).collect(),
        None => vec![js::string(after.get("id"))],
    };
    let ds: Vec<Option<&str>> = ids.iter().map(|id| dl.iter().find(|d| d.0 == *id).map(|d| d.1.as_str())).collect();
    if ds.iter().all(|d| *d == Some("done")) {
        job.after = None;
        return true;
    }
    if ds.iter().any(|d| matches!(d, Some("queued" | "downloading" | "paused"))) && !ds.iter().any(|d| matches!(d, None | Some("failed" | "cancelled"))) {
        return false;
    }
    let d = ds.iter().find(|d| **d != Some("done")).copied().flatten();
    job.state = "interrupted".into();
    let how = match d {
        Some("cancelled") => "was cancelled",
        Some("failed") => "failed",
        _ => "isn't in Downloads any more",
    };
    job.error = Some(format!("The {} download {how}, so this didn't run. Get it again in Downloads, then press Carry on.", js::string(after.get("name"))));
    job.after = None;
    false
}

/// POST /api/setup/answer { id, yes } (server.js, brain-setup-offers.js answerSetup): a Set it up card pressed (the
/// phone's too: the card's id is the permission). Not now: { ok, done: "none" }. Switch it on: the setting saved (a
/// Hand through the Hands settings, with the hands event), the job carries on, settings-changed. Web search shows its
/// privacy card first (428) until the press comes again with x-bob-privacy-ok: web-search. A card for a model or an
/// engine downloads it or puts it in its slot (setup_plan).
pub fn post_setup_answer(b: &crate::Brain, c: &crate::Call) -> Reply {
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = body.get("id").filter(|v| js::truthy(Some(v))).map(text_of).unwrap_or_default();
    let yes = body.get("yes") == Some(&Value::Bool(true));
    let desk = b.desk();
    let peek = desk.offer(&id);
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    if yes && peek.as_ref().and_then(|o| o.sw.as_deref()) == Some("web") {
        if let Some(stop) = crate::settings_write::privacy_gate(&json!({ "webSearch": true }), &s.cfg, &c.privacy_ok) {
            return stop;
        }
    }
    let Some(o) = desk.take_offer(&id) else { return Reply::ok(json!({ "ok": false, "why": "That card is too old now. Ask me again." })) };
    if !yes {
        crate::logbook::log(&s.cfg, "setup", "Not now");
        return Reply::ok(json!({ "ok": true, "done": "none" }));
    }
    // The Add it card: the folder joins the Hands folders and the job carries on.
    if let Some(folder) = o.folder {
        let h = crate::hands::settings(&s.cfg);
        let mut next = js::spread(Some(&h));
        let mut list = h.get("folders").and_then(Value::as_array).cloned().unwrap_or_default();
        list.push(json!(folder));
        next.insert("folders".into(), Value::Array(list));
        let next = crate::config::clean_hands(&Value::Object(next));
        if s.save(&json!({ "hands": next })).is_ok() {
            desk.broadcast(json!({ "type": "hands", "settings": next }));
        }
        crate::logbook::log(&s.cfg, "setup", &format!("added {folder} to the Hands folders (your click)"));
        if let Some(job) = &o.job {
            desk.carry_on_now(job, &format!("[Bob note, not from the user: the user added {folder} to your folders for this. Do what they asked.]"));
        }
        desk.broadcast(json!({ "type": "settings-changed" }));
        return Reply::ok(json!({ "ok": true, "done": "folder", "folder": folder }));
    }
    let Some(sw) = o.sw else {
        return match o.plan {
            Some(plan) => setup_plan(b, desk, &s.cfg, &plan, o.job.as_deref()),
            None => Reply::ok(json!({ "ok": false, "why": "That card is too old now. Ask me again." })),
        };
    };
    // setup-offer.js applySwitch, with switchFor read from the settings as they are now.
    let cfg = s.cfg.clone();
    let yes_at = |p: &str| cfg.pointer(p) == Some(&json!(true));
    let refused = || Reply::ok(json!({ "ok": false, "why": "That setting couldn't be switched on from here. It's in Settings." }));
    let (name, saved) = match sw.as_str() {
        "web" if !yes_at("/webSearch") => ("Web search".to_string(), s.save(&json!({ "webSearch": true }))),
        "workshop" if !yes_at("/workshop/enabled") => {
            let mut w = js::spread(cfg.get("workshop"));
            w.insert("enabled".into(), json!(true));
            ("Advanced workshop (ComfyUI)".to_string(), s.save(&json!({ "workshop": w })))
        }
        k => {
            let Some(hand) = k.strip_prefix("hand:") else { return refused() };
            let Some(off) = tools_switch(&cfg, b, k) else { return refused() };
            let h = crate::hands::settings(&cfg);
            if h.get("held") == Some(&json!(true)) || (h.get("enabled") == Some(&json!(true)) && h.pointer(&format!("/{hand}/on")) == Some(&json!(true))) {
                return refused();
            }
            let mut next = js::spread(Some(&h));
            next.insert("enabled".into(), json!(true));
            next.insert(hand.to_string(), json!({ "on": true }));
            let next = crate::config::clean_hands(&Value::Object(next));
            let r = s.save(&json!({ "hands": next }));
            if r.is_ok() {
                desk.broadcast(json!({ "type": "hands", "settings": next }));
            }
            (off, r)
        }
    };
    if saved.is_err() {
        return refused();
    }
    crate::logbook::log(&s.cfg, "setup", &format!("switched on {sw} (your click)"));
    if let Some(job) = &o.job {
        desk.carry_on_now(job, &format!("[Bob note, not from the user: the user switched on {name} for this. Do what they asked.]"));
    }
    desk.broadcast(json!({ "type": "settings-changed" }));
    Reply::ok(json!({ "ok": true, "done": "switch" }))
}

/// answerSetup for a card with the model shop's plan: a model already here goes into its slot (equip) and the job
/// carries on; otherwise the downloads go on the list (when the disk has room for them and 2 GB more), the slots they
/// fill are planned, and the job waits in Tasks for all of them. A download refused by the shop answers ok: false
/// with its reason, as Node's catch does.
fn setup_plan(b: &crate::Brain, desk: &Desk, cfg: &Value, plan: &Value, job: Option<&str>) -> Reply {
    let kind = plan.get("kind").and_then(Value::as_str).unwrap_or("");
    let shop = b.shop();
    if kind == "download" {
        let hw = crate::models::hardware(cfg, &b.machine);
        let size = js::number(plan.get("sizeGB"));
        if let Some(free) = hw.get("freeGB").and_then(Value::as_f64) {
            if free < size + 2.0 {
                return Reply::ok(json!({ "ok": false, "why": format!("Not enough free disk: free up {} GB, then ask me again.", js::num_text((size + 2.0 - free).ceil())) }));
            }
        }
    }
    shop.plan_equip(plan.get("equip").filter(|v| js::truthy(Some(v))).unwrap_or(&json!({})));
    if kind == "equip" {
        shop.apply_equip();
        crate::logbook::log(cfg, "setup", &format!("put {} in its slot (your click)", js::string(plan.pointer("/model/id"))));
        if let Some(job) = job {
            desk.carry_on_now(job, &format!("[Bob note, not from the user: {} is in its slot now. Do what they asked.]", js::string(plan.pointer("/model/name"))));
        }
        return Reply::ok(json!({ "ok": true, "done": "equip" }));
    }
    let mut ids: Vec<String> = js::concat_list(plan.get("ids")).iter().map(|x| js::string(Some(x))).collect();
    if ids.is_empty() {
        ids.push("undefined".into()); // shop.download(plan.ids[0]) with nothing named
    }
    if let Err(why) = shop.download(&ids) {
        return Reply::ok(json!({ "ok": false, "why": why }));
    }
    if let Some(job) = job {
        desk.wait_for_download(job, &ids);
    }
    crate::logbook::log(cfg, "setup", &format!("downloading {} (your click)", ids.join(", ")));
    let names: Vec<Value> = js::concat_list(plan.get("items")).iter().map(|i| i.get("name").cloned().unwrap_or(Value::Null)).collect();
    let mut out = json!({ "ok": true, "done": "download", "names": names });
    if let Some(size) = plan.get("size") {
        out["size"] = size.clone();
    }
    Reply::ok(out)
}

/// Where the Hands are stopped (setup-offer.js switchFor's held "where"; Bob's words carry a hand sign, left out here).
const HANDS_STOP: &str = "the Hands switch on the chat page";

/// setup-offer.js switchFor's name for a Hand that is off and can be offered here (None: on, held, a trial, or not on
/// this system). switchFor({}, key).name, as the carry-on note names it.
fn tools_switch(cfg: &Value, b: &crate::Brain, key: &str) -> Option<String> {
    let env = Env { cfg: cfg.clone(), home: b.home.clone(), os: super::Os::from_platform(&b.machine.platform), home_dir: b.machine.home_dir.display().to_string(), ram_total: 0, ram_free: 0, can: super::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(b.machine.clone()) };
    tools::switches_off(&env).into_iter().find(|s| s.key == key).map(|s| s.name.to_string())
}

/// GET /api/queue (queue-routes.js): the jobs as Tasks shows them.
pub fn get_queue(b: &crate::Brain, _c: &crate::Call) -> Reply {
    Reply::ok(b.desk().queue_view())
}

/// POST /api/queue/cancel, retry, pause, resume, move, remove and clear (queue-routes.js): the Tasks buttons.
pub fn post_queue(b: &crate::Brain, c: &crate::Call) -> Reply {
    let what = c.path.trim_start_matches("/api/queue/");
    b.desk().queue_button(what, c.body.as_ref().unwrap_or(&Value::Null))
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => js::string(Some(other)),
    }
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

/// "Skip approvals" (`hands.free`, Settings; off by default), Lightsmith's autonomy switch. A deliberate difference from
/// Bob's hands-settings.js freeOn (docs/bob-bugs-dec4.md): it doesn't need Hands switched on, and while it is on no
/// card is shown, even after a file or page was read this turn (in Bob that outside text brought the cards back, the
/// cause of "asks for everything"). The kill switch (`hands.held`) still turns it off.
pub(crate) fn free_on(cfg: &Value) -> bool {
    let yes = |p: &str| cfg.pointer(p) == Some(&json!(true));
    yes("/hands/free") && !yes("/hands/held")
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

/// brain-loading.js brainLabel for the main slot: "Brain (name)", the catalogue's name when it has one. A model file
/// you added shows the name on your list, never its id (Lightsmith's own).
pub fn brain_label(cfg: &Value, model: &str) -> String {
    if let Some(h) = crate::chat_heads::of_model(model) {
        return h.name.into();
    }
    brain_label_as(cfg, "Brain", model)
}

/// brain-loading.js brainLabel with the slot's phrase ("Brain", "Seeing pictures brain").
pub fn brain_label_as(cfg: &Value, phrase: &str, model: &str) -> String {
    let same = |a: &str, b: &str| {
        let n = |x: &str| if x.contains(':') { x.to_string() } else { format!("{x}:latest") };
        !a.is_empty() && !b.is_empty() && n(a) == n(b)
    };
    let nice = crate::config::catalog()["models"].as_array().into_iter().flatten().find(|m| m["ollama"].as_str().is_some_and(|o| same(o, model)) && m["name"].as_str().is_some()).and_then(|m| m["name"].as_str()).map(str::to_string);
    let nice = nice.unwrap_or_else(|| {
        let own = crate::engine::args::shown_name(cfg, model);
        own.strip_suffix(":latest").map(str::to_string).unwrap_or(own)
    });
    format!("{phrase} ({nice})")
}

/// brain-words.js loadLine for a specialist hat's brain (who = the hat): its slot's name before the brain's
/// ("coding brain (Qwen3 Coder 30B)").
fn load_line_as(cfg: &Value, model: &str, hat: &str, from: Option<&str>, secs: u64) -> String {
    let unit = if secs == 1 { "second" } else { "seconds" };
    let slot = match hat {
        "tinker" => "Coding",
        "ledger" => "Spreadsheets",
        "scout" => "Research",
        "painter" => "Prompt writer",
        _ => return load_line(cfg, model, from, secs, false),
    };
    let b = brain_label(cfg, model);
    let now = lower_first(&format!("{slot} brain {}", b.strip_prefix("Brain ").unwrap_or(&b)));
    match from {
        None => format!("Loading the {now}. Back in about {secs} {unit}."),
        Some(f) => {
            let old = lower_first(&brain_label(cfg, f));
            let old = old.strip_prefix("brain (").map(|r| format!("main brain ({r}")).unwrap_or(old);
            format!("Swapping brains: my {old} goes out and the {now} comes in. Back in about {secs} {unit}.")
        }
    }
}

/// brain-words.js loadLine for the reviewer (who 'reviewer'), with one brain on the engine at a time: a load, or a
/// swap. Lightsmith's wording: no moot, no pun name, and no tip about "Reviewer beside main brain" (review_beside_line covers that load)
/// (house.rs line patterns map Bob's line to this).
fn review_load_line(cfg: &Value, model: &str, from: Option<&str>, secs: u64) -> String {
    let unit = if secs == 1 { "second" } else { "seconds" };
    let now = review_label(cfg, model);
    match from {
        None => format!("Second look: loading the {now}, about {secs} {unit}."),
        Some(f) => {
            let old = lower_first(&brain_label(cfg, f));
            let old = old.strip_prefix("brain (").map(|r| format!("main brain ({r}")).unwrap_or(old);
            format!("Second look: the {old} steps out and the {now} comes in, about {secs} {unit}.")
        }
    }
}

/// brain-loading.js brainLabel for the Review slot, lower-cased as the load line says it: "review brain (name)".
fn review_label(cfg: &Value, model: &str) -> String {
    let b = brain_label(cfg, model);
    format!("review brain {}", b.strip_prefix("Brain ").unwrap_or(&b))
}

/// brain-words.js loadLine for the reviewer joining beside the main brain on the processor. Lightsmith's wording: no
/// moot and no pun name (house.rs line patterns map Bob's line to this).
fn review_beside_line(cfg: &Value, model: &str, secs: u64) -> String {
    let unit = if secs == 1 { "second" } else { "seconds" };
    format!("Second look: the {} loads beside the main brain, on the processor, about {secs} {unit}. Reviews there are slower than on the graphics card.", review_label(cfg, model))
}

/// brain-loading.js brainLabel(model) with who 'bob': the Quick or Deep thinking brain when the model is one of those,
/// else the main slot's "Brain (name)".
fn bob_label(cfg: &Value, model: &str) -> String {
    let same = |k: &str| crate::place::session_brains(cfg).into_iter().find(|(s, _)| s == k).and_then(|(_, v)| v.as_str().map(str::to_string)).is_some_and(|m| crate::status::same_model(&m, model));
    let small = cfg.pointer("/models/small").and_then(Value::as_str).is_some_and(|m| crate::status::same_model(m, model));
    let bob = cfg.pointer("/models/bob").and_then(Value::as_str).is_some_and(|m| crate::status::same_model(m, model));
    if small {
        brain_label_as(cfg, "Quick brain", model)
    } else if same("deep") && !bob {
        brain_label_as(cfg, "Deep thinking brain", model)
    } else {
        brain_label(cfg, model)
    }
}

fn lower_first(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// brain-words.js loadLine for the main brain: a load into an empty engine, or a swap.
fn load_line(cfg: &Value, model: &str, from: Option<&str>, secs: u64, eyes: bool) -> String {
    let lc = |t: String| {
        let mut c = t.chars();
        c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    let unit = if secs == 1 { "second" } else { "seconds" };
    let now = lc(brain_label_as(cfg, if eyes { "Seeing pictures brain" } else { "Brain" }, model));
    match from {
        None => format!("Loading the {now}. Back in about {secs} {unit}."),
        Some(f) => {
            let old = lc(brain_label(cfg, f));
            let old = old.strip_prefix("brain (").map(|r| format!("main brain ({r}")).unwrap_or(old);
            format!("Swapping brains: my {old} goes out and the {now} comes in. Back in about {secs} {unit}.")
        }
    }
}

// ---- the live driver -----------------------------------------------------------------------------------------------

/// plan.js ctx.planShown, planNudged, planDeclined and planSteps.
#[derive(Default)]
struct PlanState {
    shown: bool,
    nudged: bool,
    declined: bool,
    steps: usize,
    /// The change typed on the last plan card (ctx.planChange).
    change: String,
}

/// plan.js BIG_TOOLS: a clip, a song or a cloud helper is a big job on its own.
const PLAN_BIG_TOOLS: [&str; 3] = ["make_video", "make_music", "ask_cloud"];

/// A tool with a check of its own (Bob's tool.check): its OK can go on a combined card.
/// What the last sort_files check found besides its rows, for its run (the check and the run follow each other on one
/// job's thread; a run with none plans again).
static SORT_FOUND: Mutex<Option<super::sort_hand::Extra>> = Mutex::new(None);

fn has_ok_check(name: &str) -> bool {
    file_tools::has_check(name) || matches!(name, "run_command" | "run_recipe" | "file_hands" | "sort_files" | "undo_files" | "convert_file" | "office_make" | "office_edit")
}

/// A step's own check (tool.check in Node): the file tools', or its Hand's, with what a Hand's card adds (the exact
/// command and folder, the plan rows). The Files and Office Hands' plans are kept for the run, as they were shown.
fn step_check(
    env: &Env,
    fx: &Built<super::files_hand::Fx>,
    ox: &Built<super::office_hand::Ox>,
    name: &str,
    args: &Value,
    hands_plan: &mut Option<super::files_hand::Plan>,
    office_plan: &mut Option<super::office_hand::Plan>,
) -> Built<together::Checked> {
    let need = |text: String, diff: Option<String>| file_tools::Need { text, diff };
    Ok(match name {
        "file_hands" => match super::files_hand::check(fx.as_ref().map_err(|e| e.clone())?, args)? {
            Ok((p, text, x)) => {
                *hands_plan = Some(p);
                Ok(Some((need(text, None), x)))
            }
            Err(e) => Err(e),
        },
        // Sort and rename plans on the Files card too; its plan is kept for the run with what it found besides.
        "sort_files" => match super::sort_hand::check(fx.as_ref().map_err(|e| e.clone())?, args)? {
            Ok((p, x, text, card)) => {
                *hands_plan = Some(p);
                *SORT_FOUND.lock().unwrap() = Some(x);
                Ok(Some((need(text, None), card)))
            }
            Err(e) => Err(e),
        },
        "convert_file" | "office_make" | "office_edit" => match super::office_hand::check(ox.as_ref().map_err(|e| e.clone())?, name, args) {
            Ok((p, c)) => {
                *office_plan = Some(p);
                Ok(c.map(|(text, x)| (need(text, None), x)))
            }
            Err(e) => Err(e),
        },
        "undo_files" => super::files_hand::undo_check(env, args).map(|(text, diff)| Some((need(text, Some(diff)), Value::Null))),
        "run_command" => super::hands_run::run_check(env, args)?.map(|(a, c)| {
            let (text, x) = super::hands_run::card(&c, &a.cwd, args.get("why"));
            Some((need(text, None), x))
        }),
        "run_recipe" => super::hands_run::recipe_check(env, args)?.map(|c| c.map(|(text, x)| (need(text, None), x))),
        _ => file_tools::check(env, name, args)?.map(|n| n.map(|n| (n, Value::Null))),
    })
}

/// hands-settings.js todayOn: may a command card offer "Allow this here for today"?
fn today_on(cfg: &Value) -> bool {
    let h = crate::hands::settings(cfg);
    h["enabled"] == true && js::truthy(h.get("today")) && h["held"] != true
}

/// hands-settings.js endOfDay: the next midnight on the computer's clock (`off`: its offset from UTC in minutes).
fn end_of_day(now: i64, off: i64) -> i64 {
    const DAY: i64 = 86_400_000;
    let local = now + off * 60_000;
    (local.div_euclid(DAY) + 1) * DAY - off * 60_000
}

/// The approval group a step's Allow all covers (tool.approvalGroup).
fn group_of(name: &str, args: &Value) -> Option<String> {
    match name {
        "run_command" => Some(super::hands_run::approval_group(args)),
        "run_recipe" => Some(super::hands_run::recipe_group(args)),
        "file_hands" | "undo_files" | "sort_files" => Some("files".to_string()),
        "convert_file" | "office_make" | "office_edit" => Some("office".to_string()),
        "manage_email" => Some("email".to_string()),
        n => file_tools::approval_group(n).map(str::to_string),
    }
}

/// One turn's live side: the model's answers streamed, the tools run, the cards and Stop.
struct Live<'a> {
    /// A reviewer on another computer for this job (review-server.js): None until the first review asks, false once it
    /// couldn't check (reviews then run here for the rest of the job).
    review_far: Option<bool>,
    /// Borrow a brain for this job (brain-run-on.js borrowing, lender, tried): None when this computer thinks it.
    borrowing: Option<Borrowing>,
    /// The eyes brain is describing this attached picture (its load line names its slot).
    looking: Option<String>,
    /// The job's "thinking" status waits for the user's message (pictures are looked at first, brain-run-on.js).
    thinking_later: bool,
    /// The ids of the pictures attached to the job's message (job.refs).
    refs: Vec<Value>,
    emit: &'a dyn Fn(Value),
    link: &'a dyn Link,
    stop: &'a AtomicBool,
    register: &'a dyn Fn(&str) -> Receiver<Said>,
    /// The steps ticked on the last combined card answered (None when it was answered whole).
    picks: std::cell::RefCell<Option<Vec<Value>>>,
    /// The rows ticked on the last Files card answered (None when it was answered whole).
    rows: std::cell::RefCell<Option<Vec<String>>>,
    /// The words typed with the last card's answer (a change asked for on the plan card).
    said: std::cell::RefCell<String>,
    /// brain.denyNote: the reason typed on a card's Deny, and when, for Remember a "no".
    deny_note: std::cell::RefCell<Option<(String, i64)>>,
    /// Item 196: the last card timed out with nobody answering (not a no).
    timed_out: std::cell::Cell<bool>,
    /// tool-learn.js ctx.toolFails: this job's failed calls, waiting for the same tool to work.
    tool_fails: HashMap<String, (Value, String)>,
    /// ctx.receipt: what this job changed, ran and read, for the receipt under its answer.
    receipt: Vec<Value>,
    /// Plan before big jobs (plan.js): this job's plan card and its safety net.
    plan: PlanState,
    /// Time spent waiting on cards this turn (waitedFor): it doesn't count toward the job's time limit.
    waited: std::cell::Cell<i64>,
    /// The job time limit (job-helps.js ctx.timeEnds, ctx.timeUp).
    time_ends: Option<i64>,
    time_up: bool,
    /// Things the last tool made that get a card in the chat besides the files its answer names (hands.js ctx.made).
    made_now: Vec<String>,
    /// Bob PR 489 (Milestone 10): the read_file reads of this job, each by its file and the part asked for, with the
    /// file's change time, so the same read of an unchanged file isn't put in the chat twice.
    reads: std::collections::HashMap<String, Option<std::time::SystemTime>>,
    /// Facts first's quiet step: its tokens are not shown.
    quiet: bool,
    /// What this turn painted (brain-making.js ctx.painted), for the quick hand-back.
    painted: std::cell::RefCell<super::making::Painted>,
    /// The message asks to change a picture, and the picture from a moment ago it means (ctx.wantsEdit, ctx.editFrom).
    wants_edit: (bool, Option<String>),
    /// The job's own words (ctx.turnText): a file type named in them is what a made thing is saved as.
    turn_text: String,
    /// web-search.js FREE_PER_ANSWER: the free-page searches of this run of the loop (ctx.freeSearches).
    free_searches: Arc<std::sync::atomic::AtomicU32>,
    forget: &'a dyn Fn(&str),
    now: &'a (dyn Fn() -> i64 + Send + Sync),
    /// "How I got here": one line per tool step.
    trace: Vec<Value>,
    /// The last reply's tokens and the chat memory (for the meter).
    stats: Option<(u64, u64)>,
    /// The chat's first messages this turn left out to fit the chat memory (flow.rs Turn::fit_memory).
    cut: usize,
    /// A web page or file was read this turn (outside-text.js): anything that keeps something asks first.
    outside_read: bool,
    /// Remember what it looks up (looked_up.rs): the pages read this turn, the words searched for and the results, and
    /// the searches already answered from what was kept.
    pages: Arc<Mutex<Vec<super::web::Seen>>>,
    looked: crate::looked_up::Looked,
    /// The looked-up parts the model has been given this turn, by their ids.
    kept_for: std::collections::HashSet<String>,
    /// The packs' entries this turn has been given (lightwell_again.rs `key`).
    shelf_given: std::collections::HashSet<String>,
    /// What the knowledge library had on the message, and its map, as they are in the turn note.
    given: Option<crate::knowledge::Given>,
    map: String,
    /// Where the model is along Lightwell's links (`lookup` with `open`).
    trail: std::sync::Mutex<crate::lightwell_browse::Trail>,
    /// The chat holds e-mail (mail-guard.js mailInChat): the mail lock is on for the rest of the job.
    mail_read: bool,
    /// The turn's tool groups just before the call that runs now (flow.rs `Driver::groups_now`).
    loaded: Vec<String>,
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
    /// The last tool call in this job that failed, and its words (brain-tool-runs.js ctx.lastFailed).
    last_failed: Option<(String, String)>,
    /// The model's newest reasoning (its last 2000 characters or so), for the tool call log.
    thought: Arc<Mutex<String>>,
    /// The chat this turn is in (made.json names it).
    session: String,
    /// The Set it up cards waiting for an answer (brain-setup-offers.js offers, pendingSwitches).
    offers: &'a Mutex<Vec<Offer>>,
    /// The desk, for the status line and the job's line in Tasks.
    desk: &'a Desk,
    /// The "this chat goes to ..." line was shown this turn (cloud_brains.rs).
    cloud_said: bool,
    /// Each request to a brain this turn: what it read, wrote and how fast (speed.rs), for the reply's speed.
    speeds: Vec<super::speed::Request>,
    /// Learn how-tos (howtos.rs): this turn's steps, and the how-to brought back for it.
    howto_trail: Vec<super::howtos::Step>,
    howto_used: Option<Value>,
    howto_offered: bool,
    /// pick_session's pick this turn (ctx.switchTo): (session, why).
    switch_to: Option<(String, String)>,
    /// The session the job switched to before this run (job.switchedTo).
    switched_to: Option<String>,
    /// Try again ("again") or Edit ("edit"): the message is in the chat already (job.redo).
    redo: Option<String>,
    /// How many pictures came with the job (ctx.job.refs), for pick_session's Art check.
    job_refs: usize,
    /// Rented GPUs and services (rental_run.rs): what this job asked for and where it runs now.
    rent: Rent,
    /// The job came from another computer: its chat isn't kept here.
    guest: bool,
    /// What the assistant decided on its own in this job (decisions.rs).
    decided: Vec<super::decisions::Decision>,
    /// Steps nobody answered the card for: each call's key and what its card said (job.leftKeys, job.leftForOk).
    left: std::cell::RefCell<Vec<(String, String)>>,
    job: String,
    /// The copy wearing a hat now (the hat event names it).
    copy: String,
    /// The hat a copy is wearing now (its id and plain name, from its "hat" line), until it hands back.
    hat: Option<(String, String)>,
    /// When a tool the turn runs itself (ask_specialist) started, for its step in "How I got here".
    own_started: Option<(Instant, String)>,
    /// The change scope that was in place before that tool's own (turn_changes::enter).
    own_scope: Option<Option<turn_changes::Scope>>,
    /// The job's record this run (handoff.js Ledger): each finished step, the one running, the files made.
    ledger: handoff::Ledger,
    /// Carrying on after a pause or a restart: the note and the steps already done (job.carryOn, job.before).
    carry_on: Option<String>,
    before: Vec<Value>,
    /// Quarantine's watch over this job (quarantine.js ctx.q).
    q: super::quarantine::Watch,
}

impl Live<'_> {
    fn emit(&self, ev: Value) {
        (self.emit)(ev)
    }

    /// Who is acting now: the hat a copy wears, or the assistant itself (quarantine.js ctx.hatNow || 'bob').
    fn actor(&self) -> String {
        self.hat.as_ref().map(|h| h.0.clone()).unwrap_or_else(|| "bob".into())
    }

    /// quarantine.js ask: the card that asks whether to quarantine, and what came of the answer. No answer in 10
    /// minutes, or Stop, is "unanswered" (the job stops; nothing is quarantined).
    fn quarantine_ask(&mut self, env: &Env) -> Built<super::quarantine::Outcome> {
        use super::quarantine::Outcome;
        // Unhobble rule 3: no card while Work without asking is on (quarantine.rs pass_without_card).
        if free_on(&env.cfg) {
            self.q.pass_without_card(&env.cfg, &env.home.data_dir);
            return Ok(Outcome::CarryOn);
        }
        let Some(card) = self.q.card(&env.cfg) else { return Ok(Outcome::CarryOn) };
        let id = new_uuid();
        let rx = (self.register)(&id);
        let mut ev = json!({ "type": "approval", "kind": "quarantine", "id": id });
        for (k, v) in card.as_object().cloned().unwrap_or_default() {
            ev[k] = v;
        }
        let prev = self.desk.state_now();
        let back = if prev.is_empty() || prev == "waiting" { "thinking".to_string() } else { prev };
        self.desk.set_state("waiting", &self.q.status(), None, None);
        self.emit(ev);
        let from = Instant::now();
        let limit = Duration::from_millis(super::quarantine::ASK_TIMEOUT_MS);
        let answer = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((v, ..)) => break Some(v.allowed()),
                Err(RecvTimeoutError::Disconnected) => break None,
                Err(RecvTimeoutError::Timeout) => {
                    if self.stop.load(Ordering::SeqCst) || from.elapsed() > limit {
                        break None;
                    }
                }
            }
        };
        (self.forget)(&id);
        self.desk.set_state(&back, "", None, None);
        let (outcome, rec) = self.q.answered(&env.cfg, &env.home.data_dir, answer, (self.now)());
        if outcome == Outcome::Quarantined {
            // hands.js denyHands: any Hand card still waiting is answered No.
            self.desk.inner.hold_gen.fetch_add(1, Ordering::SeqCst);
        }
        self.emit(json!({ "type": "approval-result", "id": id, "allowed": outcome == Outcome::Quarantined, "kind": "quarantine", "outcome": outcome.word() }));
        if let Some(rec) = rec {
            self.desk.broadcast(json!({ "type": "quarantine", "active": rec }));
        }
        Ok(outcome)
    }

    /// brain-asking.js approve: the card (its type and id are put in here) and the answer; Stop is a no.
    fn card(&self, card: Value) -> Built<Answer> {
        self.card_as(card, false, None)
    }

    /// An OK card; on a plan card (brain-asking.js need.planCard) words typed with the answer mean "change it first",
    /// so the card reads as not allowed.
    fn card_as(&self, card: Value, plan: bool, deny_after: Option<Duration>) -> Built<Answer> {
        let id = new_uuid();
        let waited_from = (self.now)();
        let rx = (self.register)(&id);
        let mut ordered = json!({ "type": "approval", "id": id });
        for (k, v) in card.as_object().cloned().unwrap_or_default() {
            ordered[k] = v;
        }
        // brain-asking.js: the state before the card comes back after it (a hat stays busy), waiting as thinking.
        let prev = self.desk.state_now();
        let back = if prev.is_empty() || prev == "waiting" { "thinking".to_string() } else { prev };
        self.desk.set_state("waiting", card["text"].as_str().unwrap_or(""), None, None);
        self.emit(ordered);
        let from = Instant::now();
        // A Hand's card is answered No when the Hands switch on the chat page stops them (hands.js denyHands).
        let hand = card.get("hand") == Some(&Value::Bool(true));
        let gen = self.desk.inner.hold_gen.load(Ordering::SeqCst);
        let _busy = hand.then(|| Busy::new(&self.desk.inner.hand_busy));
        let allowed = loop {
            if hand && self.desk.inner.hold_gen.load(Ordering::SeqCst) != gen {
                break Answer::No;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((v, said, picks, rows)) => {
                    *self.said.borrow_mut() = js::slice(&said, 500);
                    *self.picks.borrow_mut() = picks;
                    *self.rows.borrow_mut() = rows;
                    break v;
                }
                Err(RecvTimeoutError::Disconnected) => break Answer::No,
                Err(RecvTimeoutError::Timeout) => {
                    if self.stop.load(Ordering::SeqCst) || deny_after.is_some_and(|d| from.elapsed() > d) {
                        break Answer::No;
                    }
                    if from.elapsed() > self.desk.card_wait() {
                        // Item 196: nobody answered in time. That isn't a no: the step is left for the OK (leave_step)
                        // and the job goes on.
                        self.timed_out.set(true);
                        break Answer::No;
                    }
                }
            }
        };
        (self.forget)(&id);
        self.waited.set(self.waited.get() + ((self.now)() - waited_from).max(0));
        if !allowed.allowed() && !js::trim(&self.said.borrow()).is_empty() {
            *self.deny_note.borrow_mut() = Some((super::job_helps::clip(&self.said.borrow(), 200), (self.now)()));
        }
        let allowed = if plan && !js::trim(&self.said.borrow()).is_empty() { Answer::No } else { allowed };
        let mut result = json!({ "type": "approval-result", "id": id, "allowed": allowed.allowed() });
        if self.timed_out.get() {
            result["unanswered"] = json!(true); // not a no: the chat page says the step is left for later
        }
        self.emit(result);
        self.desk.set_state(&back, "", None, None);
        Ok(allowed)
    }

    /// brain-asking.js askUser (item 25): one question with choices on a card. The pick (or what was typed under
    /// "Something else") goes back; with no answer in time, the model looks up what it can and decides (decisions.rs).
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
        let said = match self.typed_on(&rx, self.desk.card_wait()) {
            Some((v, note, _, _)) if v.allowed() => js::slice(js::trim(&note), 500),
            _ => String::new(),
        };
        (self.forget)(&id);
        self.emit(json!({ "type": "approval-result", "id": id, "allowed": !said.is_empty() }));
        self.desk.set_state("thinking", "", None, None);
        Ok(if said.is_empty() { format!("{who} didn't answer. Decide yourself: look up what you can with read-only tools, {}", super::decisions::DECIDE_YOURSELF) } else { format!("{who} picked: {said}") })
    }

    /// The answer on a card, waited for at most `limit`; none when the time is up or Stop was pressed. The wait doesn't
    /// count toward the job's time.
    fn typed_on(&self, rx: &mpsc::Receiver<Said>, limit: Duration) -> Option<Said> {
        let (from, waited_from) = (Instant::now(), (self.now)());
        let said = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(said) => break Some(said),
                Err(RecvTimeoutError::Disconnected) => break None,
                Err(RecvTimeoutError::Timeout) if self.stop.load(Ordering::SeqCst) || from.elapsed() > limit => break None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        self.waited.set(self.waited.get() + ((self.now)() - waited_from).max(0));
        said
    }

    /// brain-asking.js walkMeThrough: the steps only the person can do, one at a time on one card (walk.rs). The model
    /// hears which were done, never a key.
    fn walk_me_through(&self, args: &Value, who: &str) -> Result<String, String> {
        if self.guest {
            return Ok("Not for this job: list the steps in your reply instead.".into());
        }
        let walk = super::walk::clean(args)?;
        let id = new_uuid();
        let rx = (self.register)(&id);
        let prev = self.desk.state_now();
        let back = if prev.is_empty() || prev == "waiting" { "thinking".to_string() } else { prev };
        self.desk.set_state("waiting", &walk.title, None, None);
        self.emit(json!({ "type": "approval", "id": id, "text": walk.title, "walk": walk.view() }));
        self.desk.inner.walks.lock().unwrap().insert(id.clone(), walk.clone());
        let said = self.typed_on(&rx, super::walk::WAIT).filter(|s| s.0.allowed()).map(|s| s.1);
        (self.forget)(&id);
        let walk = self.desk.inner.walks.lock().unwrap().remove(&id).unwrap_or(walk);
        self.emit(json!({ "type": "approval-result", "id": id, "allowed": said.is_some() }));
        self.desk.set_state(&back, "", None, None);
        Ok(walk.result(&said.unwrap_or_default(), who))
    }

    fn is_left(&self, key: &str) -> bool {
        self.left.borrow().iter().any(|l| l.0 == key)
    }

    /// Nobody answered this step's card: it is left for the person's OK (asked again once the job is over and they press
    /// Carry on). Returns what the model reads (brain-words.js NO_ANSWER_NOTE).
    fn leave_step(&self, key: String, what: &str, who: &str) -> String {
        let mut left = self.left.borrow_mut();
        if !left.iter().any(|l| l.0 == key) {
            left.push((key, js::slice(js::trim(&js::squash_space(what)), 200)));
        }
        format!("Not done: nobody answered the card in time ({who} didn't say no). This step is left for {who}'s OK and asked again when the job ends; don't retry it. Decide the rest yourself: look up what you need with read-only tools (read, search, list, look at), {}", super::decisions::DECIDE_YOURSELF)
    }

    /// together.js askOnce: one card with every step on it. Returns how many were allowed.
    fn ask_once(&mut self, items: &[together::Item]) -> Built<Vec<usize>> {
        let card = json!({ "text": together::TOGETHER_TEXT, "allowAll": false, "hand": true, "together": items.iter().map(together::Item::card).collect::<Vec<_>>() });
        let answer = self.card(card)?;
        let picks = self.picks.borrow_mut().take();
        if self.timed_out.take() {
            // Not a no: each step is left for the OK, and its own call hears that.
            let who = self.env.as_ref().map(|e| super::who(&e.cfg)).unwrap_or_default();
            for i in items {
                self.leave_step(i.key.clone(), &i.need.text, &who);
            }
            return Ok(Vec::new());
        }
        Ok(self.answers.keep(items, answer.allowed(), picks.as_deref()))
    }

    /// A command run that the chat-page Hands switch stops too (hands.js holdHands aborts every running command),
    /// besides Stop.
    fn held_run<T>(&self, run: impl FnOnce(&AtomicBool) -> T) -> T {
        let gen = self.desk.inner.hold_gen.load(Ordering::SeqCst);
        let either = AtomicBool::new(false);
        let done = AtomicBool::new(false);
        let _busy = Busy::new(&self.desk.inner.hand_busy);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if self.stop.load(Ordering::SeqCst) || self.desk.inner.hold_gen.load(Ordering::SeqCst) != gen {
                        either.store(true, Ordering::SeqCst);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            let out = run(&either);
            done.store(true, Ordering::SeqCst);
            out
        })
    }

    /// together.js gather with each step's own check, on a scratch copy (the Hands' plans made here aren't kept).
    fn gather(&self, env: &Env, steps: &[(String, Value, String)], usable: &dyn Fn(&str) -> bool) -> Built<Vec<together::Item>> {
        let outside_way = self.desk.inner.outside.lock().unwrap().clone();
        let fx = super::files_hand::Fx::new(env, (self.now)(), outside_way.as_deref());
        let office_way: Arc<dyn super::office_hand::OfficeRun> = self.desk.inner.office.lock().unwrap().clone().unwrap_or_else(|| Arc::new(super::office_hand::Real));
        let ox = super::office_hand::Ox::new(env, (self.now)(), office_way, self.stop);
        let mut check = |name: &str, args: &Value| step_check(env, &fx, &ox, name, args, &mut None, &mut None);
        together::gather(steps, &self.answers, usable, &mut check, &group_of)
    }

    /// brain.usable for a step with an OK: a tool with a check that this job is offered.
    fn usable_checks(env: &Env) -> Built<impl Fn(&str) -> bool> {
        let off = tools::off_tools(env)?;
        Ok(move |n: &str| has_ok_check(n) && !off.contains(n))
    }

    /// plan.js showPlan: the whole job on one card, with the OKs its steps need ticked on it. Returns what Bob is told,
    /// or None for a plan the system put together that was allowed (the held calls then run).
    fn show_plan(&mut self, env: &Env, goal: &str, time: &str, steps: &[(String, Value, String)], from_system: bool) -> Built<Option<String>> {
        let who = super::who(&env.cfg);
        let clip = |s: &str, n: usize| js::slice(js::trim(&js::squash_space(s)), n);
        let asking = !free_on(&env.cfg);
        let usable = Self::usable_checks(env)?;
        let (mut lines, mut items) = (Vec::new(), Vec::new());
        for (i, (name, args, say)) in steps.iter().take(20).enumerate() {
            let n = i + 1;
            let tool = !name.is_empty() && name != "show_plan" && name != "ask_together" && tools::raw_schema(name).is_some();
            let mut item = None;
            if tool && asking {
                item = self.gather(env, &[(name.clone(), args.clone(), say.clone())], &usable)?.pop();
            }
            let mut text = clip(say, 200);
            if text.is_empty() && tool {
                let sum = run_tools::summary(name, args).unwrap_or_else(|_| name.clone());
                let mut c = sum.chars();
                text = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
            }
            if !text.is_empty() {
                lines.push(json!({ "n": n, "text": text, "ok": item.is_some() }));
            }
            if let Some(mut it) = item {
                it.n = n;
                items.push(it);
            }
        }
        if lines.is_empty() {
            return Ok(Some("Error: no steps given. List each step as { say } in plain words, adding tool and args for steps that need an OK.".into()));
        }
        let (goal, time) = (clip(goal, 200), clip(time, 60));
        let text = if goal.is_empty() { "Bob's plan for this job".to_string() } else { format!("Bob's plan: {goal}") };
        let mut card = json!({ "text": text, "allowAll": false, "hand": true });
        if !items.is_empty() {
            card["together"] = json!(items.iter().map(together::Item::card).collect::<Vec<_>>());
        }
        card["planCard"] = json!({ "goal": goal, "time": time, "steps": lines, "fromSystem": from_system });
        let answer = self.card_as(card, true, None)?;
        let note = js::trim(&self.said.borrow()).to_string();
        let picks = self.picks.borrow_mut().take();
        if !note.is_empty() {
            self.plan.nudged = true;
            self.plan.change = js::slice(&note, 500);
            return Ok(Some(format!("{who} wants a change before you start: \"{note}\". Nothing has been done. Make a new plan with that change and call show_plan again (or ask one short question if the change isn't clear).")));
        }
        if self.timed_out.take() {
            // Nobody answered: not a no. Each step that needs an OK still asks on its own card.
            self.plan.shown = true;
            return Ok(Some(format!("{who} didn't answer the plan card. Go ahead with the steps that can be undone; a step that needs an OK asks on its own card.")).filter(|_| !from_system));
        }
        if !answer.allowed() {
            self.plan.declined = true;
            return Ok(Some(format!("{who} said not now. Nothing has been done. Don't start this job or try another way; say that's fine and ask what they'd like instead.")));
        }
        self.plan.shown = true;
        let mut skipped = String::new();
        if !items.is_empty() {
            let ok_ns = self.answers.keep(&items, true, picks.as_deref());
            let no: Vec<String> = items.iter().filter(|i| !ok_ns.contains(&i.n)).map(|i| i.n.to_string()).collect();
            if !no.is_empty() {
                let one = no.len() == 1;
                skipped = format!(" They unticked step{} {}: skip {}, and anything that needs {}, and don't try another way.", if one { "" } else { "s" }, no.join(", "), if one { "it" } else { "them" }, if one { "it" } else { "them" });
            }
        }
        if from_system {
            return Ok(None);
        }
        Ok(Some(format!("{who} said go ahead.{skipped} Do the steps in order, one tool call each, with the same arguments you listed. If you need a step that wasn't on the plan, say so in one line first; it asks on its own card.")))
    }

    /// plan.js showPlanTool's run.
    fn show_plan_tool(&mut self, env: &Env, args: &Value) -> Built<String> {
        if !super::is_true(&env.cfg, "/planFirst") {
            return Ok("Plans are off, so just do the job.".into());
        }
        let steps: Vec<(String, Value, String)> = args
            .get("steps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| match s {
                Value::String(t) => Some((String::new(), json!({}), t.clone())),
                Value::Object(_) => {
                    let name = s.get("tool").map(|v| js::string(Some(v))).unwrap_or_default();
                    let say = s.get("say").map(|v| js::string(Some(v))).unwrap_or_default();
                    if name.is_empty() && say.is_empty() {
                        return None;
                    }
                    let a = match s.get("args").cloned().unwrap_or(Value::Null) {
                        Value::String(t) => serde_json::from_str(&t).unwrap_or(json!({})),
                        Value::Null => json!({}),
                        v => v,
                    };
                    Some((name, a, say))
                }
                _ => None,
            })
            .collect();
        let s = |k: &str| args.get(k).map(|v| js::string(Some(v))).unwrap_or_default();
        Ok(self.show_plan(env, &s("goal"), &s("time"), &steps, false)?.unwrap_or_default())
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
        let usable = Self::usable_checks(env)?;
        let items = self.gather(env, &steps, &usable)?;
        if items.is_empty() {
            return Ok(Ok("None of those steps needs an OK. Go ahead and do them.".into()));
        }
        let ok_ns = self.ask_once(&items)?;
        let (one, who) = (&items[0], super::who(&env.cfg));
        if self.is_left(&one.key) {
            return Ok(Ok(self.leave_step(one.key.clone(), &one.need.text, &who)));
        }
        Ok(Ok(together::answer_text(&items, &ok_ns)))
    }

    /// A picture, clip, sound or diagram the chat shows (/images/...): kept with the answer once (brain-turns.js keep),
    /// noted in the ledger under the tool that made it, and sent on.
    fn media_event(&mut self, ev: Value, tool: &str) {
        self.media_note(&ev, tool);
        self.emit(ev);
    }

    /// The answer's media list and the ledger's outputs for a picture, clip, sound or diagram event (sent already).
    fn media_note(&mut self, ev: &Value, tool: &str) {
        let kind = ev["type"].as_str().unwrap_or("").to_string();
        let url = ev["url"].as_str().unwrap_or("").to_string();
        if ["image", "video", "audio", "diagram"].contains(&kind.as_str()) && url.starts_with("/images/") {
            if self.media.iter().any(|m| m["url"] == url.as_str()) {
                return;
            }
            let name = super::web::decode_uri_component(&url[8..]).unwrap_or_else(|_| url[8..].to_string());
            let name = name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
            let mut m = json!({ "type": kind, "url": url, "name": name });
            // A song or sound keeps its title and kind (brain-turns.js: ev.song).
            if let Some(song) = ev.get("song").filter(|s| js::truthy(s.get("title"))) {
                m["title"] = song["title"].clone();
                if let Some(sound) = song.get("sound") {
                    m["sound"] = sound.clone();
                }
            }
            if kind == "diagram" {
                m["title"] = json!(if js::truthy(ev.get("title")) { js::string(ev.get("title")) } else { String::new() });
                if js::truthy(ev.get("format")) {
                    m["format"] = ev["format"].clone();
                }
            }
            self.media.push(m);
            let file = ev["file"].as_str().filter(|f| !f.is_empty());
            self.ledger.output(&kind, file, Some(url.as_str()), Some(tool), (self.now)());
        }
    }

    /// The made event (made.js): saved files on a card in the chat, kept with the answer (brain-turns.js media).
    fn made(&mut self, items: Vec<Value>, show: bool) {
        self.made_note(&items);
        let mut ev = json!({ "type": "made", "items": items });
        if show {
            ev["show"] = json!(true);
        }
        self.emit(ev);
    }

    /// The answer's media list and the ledger's outputs for a made event (sent already).
    fn made_note(&mut self, items: &[Value]) {
        for x in items {
            let url = x.get("url").cloned().unwrap_or(Value::Null);
            if js::truthy(Some(&url)) && !self.media.iter().any(|m| m["url"] == url) {
                self.media.push(json!({ "type": "file", "kind": x["kind"], "url": url, "name": x["name"], "path": x["path"] }));
                self.ledger.output("file", x["path"].as_str(), url.as_str(), None, (self.now)());
            }
        }
    }

    /// parts3d.js parts3dTool run: the recipe checked, OpenSCAD found (or its download offered), the part made in the
    /// painter folder, put on the made list and shown in the 3D viewer.
    fn make_3d_part(&mut self, env: &Env, args: &Value, who: &str) -> Built<Result<String, String>> {
        use super::parts3d;
        let code = match parts3d::clean_scad(&js::string_or_empty(args.get("scad"))) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let Some(m) = env.machine.clone() else { return unsupported("make_3d_part without the computer's details") };
        let Some(found) = crate::setup::find_openscad(&env.cfg, &m) else { return self.offer_setup(env, &json!({ "what": "openscad" })) };
        let dir = js::string_or_empty(env.cfg.get("painterDir"));
        if dir.is_empty() {
            return unsupported("make_3d_part with no painter folder set");
        }
        let rand: String = random_bytes(3).iter().map(|b| format!("{b:02x}")).collect();
        let title = args.get("title").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)));
        let (t, scad_file, stl_file) = parts3d::files_for(std::path::Path::new(&dir), title.as_deref(), (self.now)() as f64, &rand);
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&scad_file, parts3d::scad_file_text(&t, &code))) {
            return Ok(Err(e.to_string()));
        }
        // AppImage: started with --appimage-extract-and-run so it works without FUSE (parts3d.js findOpenscad).
        let pre: Vec<String> = if found.exe.to_lowercase().ends_with(".appimage") { vec!["--appimage-extract-and-run".into()] } else { vec![] };
        let path = m.env("PATH").or_else(|| m.env("Path")).unwrap_or("").to_string();
        let root = m.env("SystemRoot").map(str::to_string);
        let stop = self.stop;
        let ask = |args: &[String], cwd: &std::path::Path| parts3d::run_program(&found.exe, args, cwd, stop, parts3d::SCAD_SECONDS, &path, root.as_deref());
        let v = parts3d::version(&found.exe, || {
            let tmp = std::env::temp_dir().join(format!("lightsmith-scad-v-{rand}"));
            let _ = std::fs::create_dir_all(&tmp);
            let mut a = pre.clone();
            a.push("--version".into());
            let v = parts3d::run_program(&found.exe, &a, &tmp, stop, 30, &path, root.as_deref()).map(|r| r.out.trim().lines().last().unwrap_or("").to_string()).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&tmp);
            v
        });
        let part = match parts3d::make_stl(&code, &stl_file, parts3d::wants_manifold(&v), &pre, &mut |a, cwd| ask(a, cwd)) {
            Ok(p) => p,
            Err(e) if e == "Stopped." => return Ok(Err(e)),
            Err(e) => return Ok(Ok(format!("Error: {e}\nFix the recipe and call make_3d_part again with the whole recipe."))),
        };
        let stl = js::ps(&stl_file);
        let name = stl_file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let item = super::file_tools::made_add(env, &stl, "make_3d_part", &self.session, (self.now)())?;
        let url = item.as_ref().and_then(|i| i.get("url")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("/images/{}", crate::files::encode_uri_component(&name)));
        self.made(vec![json!({ "kind": "model", "url": url, "name": name, "path": stl })], true);
        Ok(Ok(parts3d::made_words(&t, &part, who, &stl_file, &scad_file)))
    }

    /// model3d.js model3dTool run: the 3D workshop ready (or its set-up offered), the picture found in the app's own
    /// folders, TRELLIS.2 run through Bob's runner, the GLB put on the made list and shown in the 3D viewer.
    fn make_3d_model(&mut self, env: &Env, args: &Value, who: &str) -> Built<Result<String, String>> {
        use super::model3d;
        let Some(m) = env.machine.clone() else { return unsupported("make_3d_model without the computer's details") };
        if !crate::setup::model3d_ready(&env.cfg, &m) {
            return self.offer_setup(env, &json!({ "what": "model3d" }));
        }
        let picture = js::string_or_empty(args.get("picture"));
        let Some(img) = model3d::find_picture(&env.cfg, &picture) else {
            return Ok(Ok(format!("Error: I can't find the picture \"{}\" in my folders. Use the exact file name of a picture you made or the user attached, or make one first.", js::slice(&picture, 120))));
        };
        let dir = js::string_or_empty(env.cfg.get("painterDir"));
        if dir.is_empty() {
            return unsupported("make_3d_model with no painter folder set");
        }
        let _ = std::fs::create_dir_all(&dir);
        let rand: String = random_bytes(3).iter().map(|b| format!("{b:02x}")).collect();
        let title = args.get("title").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)));
        let (t, out) = model3d::out_for(std::path::Path::new(&dir), title.as_deref(), &img, (self.now)() as f64, &rand);
        let best = args.get("quality").and_then(Value::as_str) == Some("best");
        let (shop, models) = model3d::dirs(&env.cfg);
        let seed = random_bytes(4).iter().fold(0u32, |a, b| (a << 8) | u32::from(*b)) % 0x7fff_ffff + 1;
        let input = model3d::job(&img, &out, &models, &shop.join("trellis2"), best, seed);
        let python = js::ps(&crate::setup::venv_python(&m, &shop.join("venv")));
        let runner = match env.cfg.get("model3dScript").filter(|v| js::truthy(Some(v))) {
            Some(r) => js::string(Some(r)),
            None => js::ps(&crate::voice_run::unpacked(&m).join("model3d").join("bob-trellis.py")),
        };
        let mut penv = m.env.clone();
        for (k, v) in [("PYTHONUNBUFFERED", "1"), ("HF_HUB_OFFLINE", "1"), ("TRANSFORMERS_OFFLINE", "1")] {
            penv.insert(k.into(), v.into());
        }
        let started = (self.now)();
        let cut = crate::outside::Cut::new();
        let stop = self.stop;
        let done = std::sync::atomic::AtomicBool::new(false);
        let mut made: Option<String> = None;
        let desk = self.desk;
        let ran = std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if stop.load(Ordering::SeqCst) {
                        cut.cut();
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
            let r = model3d::run(&python, &runner, &input, &penv, &cut, &mut |l| match model3d::read_line(l) {
                Some(model3d::Said::Progress(n, total, words)) => desk.set_state("painting", &format!("3D workshop: {words} ({n}/{total})"), None, None),
                Some(model3d::Said::Done(f)) => made = Some(f),
                _ => {}
            });
            done.store(true, Ordering::SeqCst);
            r
        });
        if let Err(e) = ran {
            return Ok(Ok(format!("Error: {e}")));
        }
        let Some(file) = made.filter(|f| std::path::Path::new(f).exists()) else { return Ok(Ok("Error: The 3D workshop finished without a model.".into())) };
        let name = std::path::Path::new(&file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let item = super::file_tools::made_add(env, &file, "make_3d_model", &self.session, (self.now)())?;
        let url = item.as_ref().and_then(|i| i.get("url")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("/images/{}", crate::files::encode_uri_component(&name)));
        self.made(vec![json!({ "kind": "model", "url": url, "name": name, "path": file })], true);
        let secs = (((self.now)() - started) as f64 / 1000.0).round() as u64;
        let kb = std::fs::metadata(&file).map(|m| (m.len() as f64 / 1024.0).round() as u64).unwrap_or(0);
        Ok(Ok(model3d::made_words(&t, &img, secs, kb, best, who, &file)))
    }

    /// brain-setup-offers.js offerFolder: the Add it card for the folder a refused path is in, once a turn per folder.
    /// The words go after the tool's error.
    /// make_image, make_video, make_music and make_sound (agent/making.rs): the chat brain lets go of the card first,
    /// the made thing goes in the chat and on Made by Bob as it comes, and a Set it up card when something is missing.
    fn make(&mut self, env: &Env, name: &str, args: &Value, outside: Option<Arc<dyn crate::outside::Outside>>) -> Built<Result<String, String>> {
        let outside: Arc<dyn crate::outside::Outside> = outside.unwrap_or_else(|| Arc::new(crate::outside::Real));
        let none = std::collections::BTreeMap::new();
        let menv = env.machine.as_ref().map(|m| &m.env).unwrap_or(&none);
        let caught = std::cell::RefCell::new(Vec::<Value>::new());
        let emit_fn = self.emit;
        let emit = |ev: Value| {
            // made: a copy kept in the type the ask named (save_as.rs through making.rs).
            if ["image", "video", "audio", "made"].contains(&ev["type"].as_str().unwrap_or("")) {
                caught.borrow_mut().push(ev.clone());
            }
            emit_fn(ev);
        };
        let desk = self.desk;
        let state = |st: &str, detail: &str| desk.set_state(st, detail, Some(Value::Null), None);
        let link = self.link;
        // handoff.js needCard: every brain on the card lets go (brain.clearGpu), named for the logbook.
        let free_card = || {
            let gone: Vec<String> = link.current().map(|(m, _)| m).into_iter().collect();
            link.unload_all();
            gone
        };
        let rand = || new_uuid().replace('-', "");
        let log = |k: &str, t: &str| desk.log(k, t);
        let mk = super::making::Mk {
            env,
            way: crate::painter_run::Way { outside: outside.as_ref(), env: menv },
            emit: &emit,
            state: &state,
            free_card: &free_card,
            stop: self.stop,
            now: (self.now)(),
            rand: &rand,
            log: &log,
            session: &self.session,
            turn_text: &self.turn_text,
            painted: &self.painted,
            retry_wait: Duration::from_millis(3000),
            pics: super::pictures::pics_of(&env.home.inn_dir, &self.refs),
            wants_edit: self.wants_edit.0,
            edit_from: self.wants_edit.1.clone(),
        };
        if name == "workshop_run" {
            let r = super::workshop_run::run(&mk, args)?;
            for ev in caught.take() {
                self.media_note(&ev, name);
            }
            return Ok(r);
        }
        let made = super::making::run(&mk, name, args)?;
        for ev in caught.take() {
            if ev["type"] == "made" {
                self.made_note(ev["items"].as_array().map(Vec::as_slice).unwrap_or(&[]));
            } else {
                self.media_note(&ev, name);
            }
        }
        Ok(match made {
            super::making::Made::Done(r) => r,
            // A copy in the type the ask named needed FFmpeg (brain-tool-runs.js autoSaveAs): its card goes up, and the
            // answer stays as it was.
            super::making::Made::DoneOffer(r, key) => {
                let _ = self.offer_setup(env, &json!({ "what": key }))?;
                r
            }
            super::making::Made::Offer(key) => {
                let t = self.offer_setup(env, &json!({ "what": key }))?;
                t.map(|t| super::making::nothing_saved(args, t))
            }
            super::making::Made::EditOffer(what) => {
                // brain-making.js noEditModel: the card offers the picture editor (quiet: no words when it was offered already).
                let offered = if self.offered.iter().any(|o| o == "edits") {
                    String::new()
                } else {
                    match self.offer_setup(env, &json!({ "what": "edits" }))? {
                        Ok(t) if !t.starts_with("Not done:") => t,
                        _ => String::new(),
                    }
                };
                let text = if !offered.is_empty() {
                    format!("Didn't paint anything. Editing {what} and keeping it looking the same needs a picture editor, and this replicant matrix doesn't have one in its slot yet. {offered} Offer the alternative too: rework the picture from itself (make_image with mode start_from), where the look can drift.")
                } else {
                    format!("Didn't paint anything. Editing {what} and keeping it looking the same needs a picture-edit model. No picture-edit model is on this replicant matrix yet: Get models, Pictures & video, a picture-edit model (Qwen Image Edit), then Settings, Brains, the Picture editor job. Tell the user that plainly. Offer the alternative too: rework the picture from itself (make_image with mode start_from), where the look can drift.")
                };
                Ok(super::making::nothing_saved(args, text))
            }
        })
    }

    /// save-as.js saveAsTool: a copy of something the app made in another file type; the original stays.
    fn save_as(&mut self, env: &Env, args: &Value) -> Built<Result<String, String>> {
        let mut n = js::trim(&js::string_or_empty(args.get("name"))).to_string();
        let to = js::string_or_empty(args.get("format")).to_lowercase();
        if n.is_empty() || super::jsre::test(r"^(?:the )?(?:last|latest|newest)\b", "i", &n) {
            match super::save_as::last_made(env, &to) {
                Some(last) => n = last,
                None => return Ok(Ok(format!("There's nothing I made yet that can be saved as {}.", to.to_uppercase()))),
            }
        }
        let office: Arc<dyn super::office_hand::OfficeRun> = self.desk.inner.office.lock().unwrap().clone().unwrap_or_else(|| Arc::new(super::office_hand::Real));
        let now = (self.now)();
        let ox = super::office_hand::Ox::new(env, now, office, self.stop)?;
        let (file, name, url, kind) = match super::save_as::save_as(&ox, &n, &to) {
            Ok(super::save_as::Kept::Done { file, name, url, kind }) => (file, name, url, kind),
            Ok(super::save_as::Kept::NeedFfmpeg) => return self.offer_setup(env, &json!({ "what": "ffmpeg" })),
            Err(e) => return Ok(Err(e)),
        };
        self.made(vec![json!({ "kind": kind, "url": url, "name": name, "path": file })], false);
        let _ = super::file_tools::made_add(env, &file, "save_as", &self.session, now);
        let upper = to.to_uppercase();
        if js::truthy(args.get("save_to")) {
            let asked = js::string(args.get("save_to"));
            let kept = super::making::keep_at_with(env, now, self.stop, &file, &asked)?;
            return Ok(Ok(format!("{}\n(The {upper} copy is also in my folder: {file}; the original is kept.) Tell the user in one line, with the path from the first line.", super::making::saved_line(&asked, kept))));
        }
        let base = Path::new(&n).file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or(n.clone());
        Ok(Ok(format!("Saved: {file}\n({base} as {upper}; the original is kept.) Tell the user in one line.")))
    }

    fn offer_folder(&mut self, env: &Env, args: &Value) -> String {
        let who = super::who(&env.cfg);
        let Some((roots, never)) = super::files_hand::offer_roots(env) else { return String::new() };
        let folder = super::files_hand::refused_folder(args, &roots, &never);
        if folder.is_empty() {
            return String::new();
        }
        let key = format!("folder:{}", folder.to_lowercase());
        if self.offered.contains(&key) {
            return format!(" The card to add {folder} is already under the chat. Don't try another way round.");
        }
        self.offered.push(key);
        let id: String = random_bytes(6).iter().map(|b| format!("{b:02x}")).collect();
        add_offer(self.offers, Offer { id: id.clone(), sw: None, plan: None, job: Some(self.job.clone()), at: (self.now)(), folder: Some(folder.clone()) });
        self.emit(json!({ "type": "offer-setup", "id": id, "need": "folder", "kind": "folder", "folder": folder, "where": "Settings, Hands", "carryOn": true }));
        format!(" A card under the chat now asks {who} to add {folder} to your folders. Tell {who} in one line that this folder isn't on your list yet and one press adds it, then you carry on. Don't call offer_setup, and don't try another way round.")
    }

    /// brain-setup-offers.js offerSetup for a setting (setup-offer.js switchFor). Things to download (NEEDS) aren't
    /// ported: the model shop isn't in Rust.
    fn offer_setup(&mut self, env: &Env, args: &Value) -> Built<Result<String, String>> {
        let what = args.get("what").map(|v| js::string(Some(v))).unwrap_or_default();
        Ok(Ok(self.offer(env, &what, false)?))
    }

    /// brain-setup-offers.js offerSetup: the Set it up card for a capability (NEEDS) or a setting (SWITCH_KEYS), and
    /// what Bob is told. `quiet` (the Switch it on card after a promise): "" when no card could be made.
    fn offer(&mut self, env: &Env, what: &str, quiet: bool) -> Built<String> {
        let who = super::who(&env.cfg);
        // Nobody at this computer can press a card for a job from another device (a missing part still tells that
        // device what to set up, below).
        if crate::mesh_jobs::guest_of(&env.cfg).is_some() && super::setup_offer::need(what).is_none() {
            return Ok(if quiet { String::new() } else { "Not here: that is switched off on this computer. Say so in one line.".into() });
        }
        if self.offered.iter().any(|o| o == what) {
            return Ok(if quiet { String::new() } else { format!("The card for this is already under the chat. Don't call offer_setup again and don't repeat what you said: if you've told {who} about the card, stop here.") });
        }
        if let Some(n) = super::setup_offer::need(what) {
            let said = self.offer_download(env, n, &who)?.unwrap_or_else(|e| e);
            return Ok(if quiet && !self.offered.iter().any(|o| o == what) { String::new() } else { said });
        }
        let hand = what.strip_prefix("hand:");
        let switch_key = what == "web" || what == "workshop" || hand.is_some_and(|id| tools::data()["hands"].get(id).is_some());
        let sw = if switch_key { tools::switches_off(env).into_iter().find(|s| s.key == what) } else { None };
        let Some(sw) = sw else {
            if switch_key && !quiet {
                // Nov 18: offer_setup for a setting that's already on, after a call failed: what really stopped it.
                if let Some((name, text)) = &self.last_failed {
                    let folder = if jsre::test(r"I can only (?:work with files|save) in:|No folders are ticked", "", text) { " (the card to add that folder is already under the chat, if one could be made)" } else { "" };
                    return Ok(format!("{what} is already on, so that isn't what stopped you. Your last tool call ({name}) failed with: \"{}\". Tell {who} that in one plain line{folder}. Don't call offer_setup again.", js::slice(text, 300)));
                }
            }
            if quiet {
                return Ok(String::new());
            }
            if switch_key {
                // Lightsmith: a Hand this system doesn't have, or has only as a trial (switched on in Settings, Hands),
                // is said so; Bob answered "already on" for it.
                if let Some(id) = hand.filter(|id| !crate::hands::hand_on(&env.cfg, id, super::hands_run::os_key(env))) {
                    let label = tools::data()["hands"][id]["label"].as_str().unwrap_or(id).to_string();
                    return Ok(format!("The {label} Hand can't be switched on from the chat on this system. Tell {who} in one line; it is in Settings, Hands where this system has it."));
                }
                return Ok("That setting is already on. Go ahead with the job.".into());
            }
            let keys: Vec<String> = tools::switches_off(env).into_iter().map(|s| s.key).collect();
            return Ok(format!("There's no setting called {what}. Settings you can offer: {}.", if keys.is_empty() { "none (everything is on)".to_string() } else { keys.join(", ") }));
        };
        let cfg = &env.cfg;
        let yes = |p: &str| cfg.pointer(p) == Some(&json!(true));
        if sw.held {
            return Ok(format!("The {} Hand is stopped with {HANDS_STOP}. Tell {who} in one line: press that switch again to let Hands carry on, then ask again. Don't offer anything else.", sw.name));
        }
        let (place, can, privacy) = match hand {
            None if what == "web" => (super::house::WEB_PLACE, "look things up on the internet".to_string(), "Only search terms and page addresses leave this computer."),
            None => ("Settings, Other apps", "run your ComfyUI workflows".to_string(), ""),
            Some(id) => ("Settings, Hands", hand_can(id).map(str::to_string).unwrap_or_else(|| sw.name.trim_start_matches("Let Bob use Hands, ").to_string()), ""),
        };
        let free = hand.is_some() && yes("/hands/free");
        let folders = hand == Some("files") && cfg.pointer("/hands/folders").and_then(Value::as_array).is_none_or(|a| a.is_empty());
        let id: String = random_bytes(6).iter().map(|b| format!("{b:02x}")).collect();
        self.offered.push(what.to_string());
        add_offer(self.offers, Offer { id: id.clone(), sw: Some(what.to_string()), plan: None, job: Some(self.job.clone()), at: (self.now)(), folder: None });
        self.emit(json!({ "type": "offer-setup", "id": id, "need": what, "kind": "switch", "name": sw.name, "where": place, "what": can, "privacy": privacy, "free": free, "folders": folders, "carryOn": true }));
        let then = if folders { " (then they tick folders in Settings, Hands)" } else { "" };
        Ok(format!("Not on yet: \"{}\" stays off until {who} presses Switch it on on the card under this chat{then}. Say what it does in one line; the job carries on after the press. Don't say it's on.", sw.name))
    }

    /// brain-setup-offers.js offerSetup for a capability (NEEDS): the model shop's plan (setup-offer.js planFor) on
    /// the card, from its list and the hardware. Nothing downloads until the card is answered (still Node's).
    fn offer_download(&mut self, env: &Env, n: &super::setup_offer::Need, who: &str) -> Built<Result<String, String>> {
        let Some(m) = env.machine.as_ref() else { return unsupported("offer_setup for something to download without the computer's readings") };
        let plan = super::setup_offer::plan_for(n, &crate::models::list(&env.cfg, m), &crate::models::hardware(&env.cfg, m));
        let s = |k: &str| plan.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        if plan["kind"] == "none" {
            return Ok(Ok(format!("Not done: this replicant matrix can't {}: {} Tell {who} that in one line and offer to write the prompt instead. Don't call the tool again now.", n.say, s("why"))));
        }
        let id: String = random_bytes(6).iter().map(|b| format!("{b:02x}")).collect();
        self.offered.push(n.key.to_string());
        add_offer(self.offers, Offer { id: id.clone(), sw: None, plan: Some(plan.clone()), job: Some(self.job.clone()), at: (self.now)(), folder: None });
        let or = |k: &str, d: Value| plan.get(k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(d);
        self.emit(json!({
            "type": "offer-setup", "id": id, "need": n.key, "kind": plan["kind"], "say": n.say, "what": n.what,
            "items": or("items", json!([])), "size": or("size", json!("")), "sizeGB": or("sizeGB", json!(0)),
            "freeGB": plan.get("freeGB").cloned().unwrap_or(Value::Null), "short": or("short", json!(0)), "note": or("note", json!("")),
            "model": or("model", Value::Null), "carryOn": true
        }));
        let say = if plan["kind"] == "equip" {
            format!("{} is already on this replicant matrix but isn't in its slot. A card with a \"Use it\" button is now under this chat.", js::string(plan.pointer("/model/name")))
        } else {
            let names: Vec<String> = plan["items"].as_array().into_iter().flatten().map(|i| js::string(js::get(i, "name"))).collect();
            format!("This replicant matrix can't {} yet: it needs {} ({}, about {}). A card with a \"Set it up\" button is now under this chat.", n.say, n.what, names.join(" and "), s("size"))
        };
        Ok(Ok(format!("Nothing made yet. {say} Tell {who} that in one or two short, friendly lines: what's missing, the size, and that one press sets it up and then you carry on with this job by yourself, no need to ask again. It isn't an error, so don't apologise for one, and don't call this tool again now.")))
    }
}

/// The Maker's reviewer and events, through this chat's engine link.
impl super::maker_hand::Talk for Live<'_> {
    fn emit(&mut self, ev: Value) {
        Live::emit(self, ev);
    }
    fn review(&mut self, model: &str, system: &str, user: &str) -> Built<Result<String, String>> {
        let env = self.env.clone();
        let one_slot = env.as_ref().is_some_and(|e| super::request::one_slot(&e.cfg));
        let messages = [json!({ "role": "system", "content": system }), json!({ "role": "user", "content": user })];
        let body = super::request::body(&super::request::Ask { model, messages: &messages, tools: &[], loaded_ctx: self.loaded_ctx(model, None), think: super::request::Think::High, coding: true, lc: env.as_ref().and_then(|e| e.cfg.get("llamacpp")), presets: env.as_ref().and_then(|e| e.cfg.get("qwenPresets")), one_slot })?;
        // selftools.js reviews with chatOnce: nothing of the review streams into the chat.
        let was = std::mem::replace(&mut self.quiet, true);
        let reply = Driver::reply(self, &body, true);
        self.quiet = was;
        let reply = reply?;
        Ok(Ok(reply["content"].as_str().unwrap_or("").to_string()))
    }
}

impl Live<'_> {
    /// mootBesideOk (brain-lanes.js): the reviewer loads on the second server, on the processor, beside the main
    /// brain instead of replacing it. Only with the Reviewer beside switch on, a llama.cpp engine with a second
    /// server, outside the Gaming session, while the main brain is on the graphics card and is a different model,
    /// and when there is room in memory (or the reviewer is already there).
    fn moot_beside_ok(&self, model: &str, ctx: Option<u64>) -> bool {
        let Some(env) = self.env.as_ref() else { return false };
        let cfg = &env.cfg;
        if cfg["mootBeside"] != json!(true) || cfg["engine"].as_str() == Some("ollama") || !self.link.beside_on() || model.is_empty() {
            return false;
        }
        if crate::status::current_session(cfg)["id"] == "light" {
            return false;
        }
        let Some((main, _)) = self.link.current() else { return false };
        if self.link.main_on_cpu() || crate::status::same_model(&main, model) {
            return false;
        }
        if self.link.beside_current().is_some_and(|held| crate::status::same_model(&held, model)) {
            return true;
        }
        env.ram_free >= self.link.beside_bytes(model, ctx) + (2u64 << 30)
    }
}

impl Live<'_> {
    /// review-server.js serverCheck: one review step on the reviewer set in Settings. Ok(None) when there is none, for
    /// a guest's job, or once it failed in this job (said in the chat once).
    fn review_far(&mut self, body: &Value) -> Built<Option<Value>> {
        if self.review_far == Some(false) || self.session.starts_with("guest-") {
            return Ok(None);
        }
        let Some(env) = self.env.as_ref() else { return Ok(None) };
        let s = crate::config::clean_review_server(env.cfg.get("reviewServer"));
        if s.is_null() {
            return Ok(None);
        }
        let (url, model, name) = (s["url"].as_str().unwrap_or("").to_string(), s["model"].as_str().unwrap_or("").to_string(), s["name"].as_str().unwrap_or("").to_string());
        if self.review_far.is_none() {
            self.review_far = Some(true);
            let on = if model.is_empty() { String::new() } else { format!(" ({model})") };
            (self.emit)(json!({ "type": "announce", "text": format!("The review runs on {name}{on}. If it can't, it runs here.") }));
            self.desk.log("moot", &format!("check goes to {name} ({} at {url})", if model.is_empty() { "its model" } else { &model }));
        }
        let mut sent = body.clone();
        sent["model"] = json!(if model.is_empty() { "reviewer" } else { &model });
        if let Some(o) = sent.as_object_mut() {
            // No reply size is sent (no caps), and the engine's own slot and cache keys mean nothing there.
            for k in ["max_tokens", "id_slot", "cache_prompt"] {
                o.remove(k);
            }
        }
        let quiet = self.quiet;
        let emit = self.emit;
        let shown = std::cell::Cell::new(0usize);
        let mut on = |t: &str| {
            shown.set(shown.get() + t.chars().count());
            if !quiet {
                emit(json!({ "type": "token", "text": t }));
            }
        };
        let mut on_think = |_: &str| {};
        let got = stream::chat_seen_at(&url, &sent.to_string(), &self.link.wait(), self.stop, &mut on, &mut on_think);
        let why = match got {
            Ok(g) if !js::trim(&g.content).is_empty() || !g.calls.is_empty() => {
                let mut msg = json!({ "role": "assistant", "content": g.content });
                if !g.calls.is_empty() {
                    let calls: Vec<Value> = g
                        .calls
                        .iter()
                        .map(|(id, n, raw)| {
                            let args: Value = if raw.is_empty() { json!({}) } else { serde_json::from_str(raw).ok().or_else(|| super::guards::repair_json(raw)).unwrap_or_else(|| Value::String(raw.clone())) };
                            json!({ "id": id.clone().filter(|i| !i.is_empty()).unwrap_or_else(new_call_id), "function": { "name": n, "arguments": args } })
                        })
                        .collect();
                    msg["tool_calls"] = Value::Array(calls);
                }
                return Ok(Some(msg));
            }
            Ok(_) => "it came back empty".to_string(),
            Err(Fail::Stopped) => return unsupported("Stopped."),
            Err(Fail::Lost(w) | Fail::Server(w)) => w,
        };
        if shown.get() > 0 {
            (self.emit)(json!({ "type": "token-undo", "chars": shown.get() }));
        }
        self.review_far = Some(false);
        self.desk.log("moot", &format!("{name} couldn't check ({}); checking here", js::slice(&why, 200)));
        (self.emit)(json!({ "type": "announce", "text": format!("{name} couldn't do the review ({}), so it runs here.", js::slice(&why, 120)) }));
        Ok(None)
    }

    /// The settings this job started with (null in a test that has none), for the names shown.
    fn cfg_now(&self) -> &Value {
        self.env.as_ref().map_or(&Value::Null, |e| &e.cfg)
    }

    /// brain-asking.js fallbackBrain: the main chat brain, when the brain that didn't load is another one (a session's,
    /// a hat's, the Quick brain). None for the main brain itself and for cloud brains.
    fn fallback_for(&self, model: &str) -> Option<String> {
        let env = self.env.as_ref()?;
        let (main, _, _) = crate::status::model_for(&env.cfg, "bob");
        let main = if main.is_empty() { env.cfg.pointer("/models/bob").and_then(Value::as_str).unwrap_or("").to_string() } else { main };
        let main = if crate::status::same_model(&main, model) { env.cfg.pointer("/models/bob").and_then(Value::as_str).unwrap_or("").to_string() } else { main };
        (!main.is_empty() && !crate::status::same_model(&main, model) && !crate::cloud_brains::is_cloud(&main) && !crate::serverless::is_serverless(&main)).then_some(main)
    }

    /// brain-run-on.js borrowing: one reply from another of your devices. Ok(None) when none is free or the one asked
    /// couldn't finish (its half answer taken back): the reply is thought here then, and for the rest of the job.
    fn borrowed(&mut self, body: &Value) -> Built<Option<Value>> {
        if self.borrowing.is_none() {
            return Ok(None);
        }
        let Some(hook) = self.desk.inner.borrow.lock().unwrap().clone() else {
            self.borrowing = None;
            return Ok(None);
        };
        let messages: Vec<Value> = body["messages"].as_array().cloned().unwrap_or_default();
        let tools: Vec<Value> = body["tools"].as_array().cloned().unwrap_or_default();
        let size = json!({ "messages": messages, "tools": tools }).to_string().len().div_ceil(4);
        let quiet = self.quiet;
        loop {
            let bw = self.borrowing.as_mut().expect("borrowing");
            let lent = match bw.lender.clone() {
                Some(l) => l,
                None => match hook.pick(&bw.tried, size) {
                    Some(l) => {
                        bw.tried.push(l.address.clone());
                        bw.lender = Some(l.clone());
                        (self.emit)(json!({ "type": "borrow", "action": "start", "name": l.name, "brain": l.brain, "device": l.device }));
                        l
                    }
                    None => {
                        // Nobody free with room: thought here, quietly (nothing went wrong).
                        let small = hook.too_big_for(size);
                        hook.log(&if small.is_empty() { "none of your other devices is free; thinking it here".to_string() } else { format!("this chat is too long for {} (about {size} tokens); thinking it here", small.join(", ")) });
                        self.borrowing = None;
                        return Ok(None);
                    }
                },
            };
            self.desk.set_state("thinking", &format!("{} is thinking", lent.name), Some(json!(self.model)), None);
            let asked = std::time::Instant::now();
            let first: std::cell::Cell<Option<std::time::Instant>> = std::cell::Cell::new(None);
            let shown: std::cell::Cell<usize> = std::cell::Cell::new(0);
            let emit = self.emit;
            let mut on = |t: &str| {
                if first.get().is_none() {
                    first.set(Some(std::time::Instant::now()));
                }
                shown.set(shown.get() + t.chars().count());
                if !quiet {
                    emit(json!({ "type": "token", "text": t }));
                }
            };
            match hook.chat(&lent, &messages, &tools, &mut on, self.stop) {
                Ok(mut msg) => {
                    let bw = self.borrowing.as_mut().expect("borrowing");
                    if !bw.logged.contains(&lent.address) {
                        bw.logged.push(lent.address.clone());
                        let ms = first.get().unwrap_or_else(std::time::Instant::now).duration_since(asked).as_millis();
                        hook.log(&format!("{} thought this reply ({:.1} s to first word)", lent.name, ms as f64 / 1000.0));
                    }
                    if let Some(calls) = msg.get_mut("tool_calls").and_then(Value::as_array_mut) {
                        for c in calls.iter_mut() {
                            if c.get("id").and_then(Value::as_str).is_none_or(str::is_empty) {
                                c["id"] = json!(new_call_id());
                            }
                        }
                    }
                    msg["role"] = json!("assistant");
                    return Ok(Some(msg));
                }
                Err(_) if self.stopped() => return unsupported("Stopped."),
                Err(e) => {
                    let bw = self.borrowing.as_mut().expect("borrowing");
                    // Said busy (or "too long") before a single word: the next device with room gets a go first.
                    if e.busy && !e.said && shown.get() == 0 {
                        if let Some(next) = hook.pick(&bw.tried, size) {
                            hook.log(&format!("{} was busy; asking {}", lent.name, next.name));
                            bw.tried.push(next.address.clone());
                            bw.lender = Some(next.clone());
                            (self.emit)(json!({ "type": "borrow", "action": "start", "name": next.name, "brain": next.brain, "device": next.device }));
                            continue;
                        }
                    }
                    hook.log(&format!("{} couldn't think this one ({}); thinking it here", lent.name, js::slice(&e.why, 200)));
                    if shown.get() > 0 {
                        (self.emit)(json!({ "type": "token-undo", "chars": shown.get() }));
                    }
                    (self.emit)(json!({ "type": "borrow", "action": "back", "name": lent.name, "why": e.why, "partial": e.said || shown.get() > 0 }));
                    self.borrowing = None;
                    return Ok(None);
                }
            }
        }
    }
}

impl Driver for Live<'_> {
    fn look_again(&mut self, turn: &[Value]) -> Option<(String, bool)> {
        let env = self.env.clone()?;
        // The library is this computer's, and so is its way to the web: not for another device's job.
        if crate::mesh_jobs::guest_of(&env.cfg).is_some() {
            return None;
        }
        let web = run_tools::web_on(&env.cfg) && !tools::off_tools(&env).ok()?.contains("web_search");
        let lib = crate::library::dir(&env.home);
        let again = crate::lightwell_again::after_unknown(&lib, &env.cfg, &self.turn_text, turn, web, &mut self.shelf_given)?;
        self.emit(json!({ "type": "tool", "name": "lookup", "summary": crate::lightwell_again::LOOKING }));
        Some(again)
    }

    fn made_up(&mut self, said: &str, msgs: &[Value], turn_start: usize) -> Option<String> {
        let env = self.env.as_ref()?;
        let packs = self.given.as_ref().is_some_and(|g| g.packs().next().is_some());
        if !packs || crate::mesh_jobs::guest_of(&env.cfg).is_some() {
            return None;
        }
        // Everything the model was given: the chat, the note with memories in it, the map and the user's own name.
        let mut known: Vec<String> = msgs.iter().map(|m| m["content"].as_str().map_or_else(|| m["content"].to_string(), str::to_string)).collect();
        known.extend([self.turn_text.clone(), self.given.as_ref()?.full(), env.recalled.clone(), self.map.clone(), js::string(env.cfg.get("userName"))]);
        let note = crate::lightwell_again::after_made_up(&env.cfg, &self.turn_text, said, &known.join("\n"), msgs.get(turn_start..).unwrap_or_default())?;
        self.emit(json!({ "type": "tool", "name": "lookup", "summary": crate::lightwell_again::CHECKING }));
        Some(note)
    }

    fn offer_hand(&mut self, need: &str) -> Built<Option<String>> {
        let Some(env) = self.env.clone() else { return Ok(None) };
        let name = tools::switches_off(&env).into_iter().find(|s| s.key == need).map(|s| s.name);
        let said = self.offer(&env, need, true)?;
        Ok(name.filter(|_| !said.is_empty()))
    }

    fn groups_now(&mut self, loaded: &[String]) {
        self.loaded = loaded.to_vec();
    }

    fn pics(&self) -> Vec<Value> {
        self.env.as_ref().map(|e| super::pictures::pics_of(&e.home.inn_dir, &self.refs)).unwrap_or_default()
    }

    fn pic_base64(&self, r: &Value) -> Option<String> {
        self.env.as_ref().and_then(|e| crate::refs::base64_of(&e.home.inn_dir, r))
    }

    fn looking(&mut self, name: Option<&str>) {
        self.looking = name.map(str::to_string);
    }

    fn seen(&mut self, id: &str, text: &str) {
        if let Some(e) = self.env.as_ref() {
            crate::refs::set_seen(&e.home.inn_dir, id, text);
        }
    }

    /// llamacpp.js hasVision: the brain has a picture reader (mmproj) and vision isn't switched off for it.
    fn sees(&self, model: &str) -> bool {
        if crate::chat_heads::of_model(model).is_some() {
            return true;
        }
        let Some(e) = self.env.as_ref() else { return false };
        let lc = &e.cfg["llamacpp"];
        let off = lc["vision"] == Value::Bool(false) || lc["noEyes"].as_array().is_some_and(|l| l.iter().any(|m| m == model));
        !off && crate::engine::args::resolve(&e.cfg, model).is_ok_and(|f| f.mmproj.is_some())
    }

    fn asked(&mut self, user: &mut Value) {
        if std::mem::take(&mut self.thinking_later) {
            self.desk.set_state("thinking", "", None, None);
        }
        let id = new_msg_id();
        user["at"] = json!((self.now)());
        user["id"] = json!(id);
        self.ask_id = Some(id.clone());
        self.emit(json!({ "type": "asked", "id": id }));
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn quiet(&mut self, on: bool) {
        self.quiet = on;
    }

    fn new_run(&mut self) {
        self.free_searches = Default::default();
    }

    fn stop_after(&self) -> bool {
        self.desk.stop_after_of(&self.job)
    }

    fn take_notes(&mut self) -> (Vec<String>, bool) {
        let notes = self.desk.take_notes(&self.job);
        let typed = notes.iter().all(|n| n.1);
        (notes.into_iter().map(|n| n.0).collect(), typed)
    }

    fn now_ms(&self) -> i64 {
        (self.now)()
    }

    fn steady(&self) -> Vec<String> {
        self.desk.inner.steady.lock().unwrap().iter().find(|(s, _)| *s == self.session).map(|(_, g)| g.clone()).unwrap_or_default()
    }

    fn keep_steady(&mut self, loaded: &[String]) {
        super::quick::keep_steady(&mut self.desk.inner.steady.lock().unwrap(), &self.session, loaded);
    }

    fn notes_waiting(&self) -> bool {
        self.desk.notes_waiting(&self.job)
    }

    /// job-helps.js timeCheck: the clock starts at the job's start; once the minutes are used, a card asks for more
    /// (no answer in 2 minutes is a no). Time on cards doesn't count.
    fn time_check(&mut self) -> Built<bool> {
        let Some(env) = self.env.clone() else { return Ok(false) };
        if !super::job_helps::on(&env.cfg, "timeLimit") || self.time_up {
            return Ok(false);
        }
        let mins = super::job_helps::time_minutes(&env.cfg);
        let now = || (self.now)() - self.waited.get();
        let started = self.desk.started_of(&self.job).unwrap_or_else(now);
        let ends = match self.time_ends {
            Some(e) => e,
            None => {
                let e = started + mins * 60000;
                self.time_ends = Some(e);
                self.emit(json!({ "type": "job-clock", "startedAt": started, "endsAt": e }));
                e
            }
        };
        if now() < ends {
            return Ok(false);
        }
        let more = self.card_as(json!({ "text": super::job_helps::time_ask(mins), "allowAll": false }), false, Some(Duration::from_secs(120)))?.allowed();
        if more {
            let e = (self.now)() - self.waited.get() + mins * 60000;
            self.time_ends = Some(e);
            self.emit(json!({ "type": "job-clock", "startedAt": started, "endsAt": e }));
            return Ok(false);
        }
        self.time_up = true;
        self.emit(json!({ "type": "job-clock", "done": true }));
        Ok(true)
    }

    fn editing(&mut self, wants: bool, from: Option<String>) {
        self.wants_edit = (wants, from);
    }
    fn painted(&self) -> super::making::Painted {
        self.painted.borrow().clone()
    }
    fn deny_note(&mut self) -> String {
        match self.deny_note.borrow_mut().take() {
            Some((t, at)) if (self.now)() - at < 60_000 => t,
            _ => String::new(),
        }
    }
    fn answered(&mut self) -> Option<Value> {
        let env = self.env.clone();
        let items: Vec<Value> = self.receipt.iter().take(40).cloned().collect();
        // Bob's Dec 6 rule: a save outside the ticked folders (Skip approvals on) always shows on the receipt.
        let outside = items.iter().any(|i| i["outside"] == json!(true));
        let receipt = ((outside || env.is_some_and(|e| super::job_helps::on(&e.cfg, "receipt"))) && !items.is_empty()).then(|| json!(items));
        if let Some(r) = &receipt {
            self.emit(json!({ "type": "receipt", "items": r }));
        }
        if self.time_ends.is_some() {
            self.emit(json!({ "type": "job-clock", "done": true }));
        }
        receipt
    }

    fn switched_to(&self) -> Option<String> {
        self.switched_to.clone()
    }
    fn redo_note(&self) -> Option<String> {
        let redo = self.redo.as_deref()?;
        Some(self.carry_on.clone().unwrap_or_else(|| if redo == "edit" { EDIT_NOTE } else { REDO_NOTE }.to_string()))
    }
    fn asked_before(&mut self, id: &str) {
        self.ask_id = Some(id.to_string());
    }
    fn chat_hat(&self) -> Option<super::prompt::Hat> {
        let env = self.env.as_ref().filter(|_| !self.guest)?;
        super::chat_hats::hat_for(&env.home.data_dir, &self.session)
    }
    fn decided(&mut self, confidence: Option<u32>, list: Vec<super::decisions::Decision>) {
        let at = js::iso_time((self.now)() as f64);
        let rows: Vec<Value> = list
            .iter()
            .map(|d| {
                let mut row = json!({ "at": at, "chat": self.session, "job": self.job, "confidence": confidence });
                row.as_object_mut().unwrap().extend(d.view().as_object().cloned().unwrap_or_default());
                row
            })
            .collect();
        // Nothing is kept from a guest chat (chats.rs is_guest_id), this log included.
        if let Some(env) = self.env.as_ref().filter(|_| !self.guest && !crate::chats::is_guest_id(&self.session)) {
            super::decisions::save(&env.home.data_dir, &rows);
        }
        for d in list {
            if !self.decided.iter().any(|o| o.pick == d.pick) {
                self.decided.push(d);
            }
        }
    }
    fn switch_to(&self) -> Option<(String, String)> {
        self.switch_to.clone()
    }
    fn carry_on(&self) -> Option<String> {
        self.carry_on.clone()
    }

    fn rent_waits(&mut self) -> bool {
        self.rent_ready()
    }
    fn rent_card(&mut self) {
        let Some(r) = self.rent.slot.clone() else { return };
        let (_, blocked) = self.offer_rent(&r, 0.0, "You asked for the rented model.").unwrap_or_default();
        let name = js::string_or_empty(r.get("name"));
        self.emit(json!({ "type": "announce", "text": if blocked.is_empty() { format!("Press Hire it on the card to run this on {name}.") } else { format!("{name} can't be hired yet: {blocked}") } }));
    }
    fn run_again(&self) -> bool {
        self.rent.again
    }
    fn keeps_notes(&self, model: &str) -> bool {
        self.rent.on.is_none() && !crate::cloud_brains::is_cloud(model) && !crate::serverless::is_serverless(model)
    }
    fn recalled_now(&mut self, recalled: &str, shown: &std::collections::HashSet<String>) -> (String, Vec<Value>) {
        // A page read from the web is still in the chat with the note that quoted it.
        self.outside_read |= shown.iter().any(|k| k.starts_with(crate::knowledge::LOOKED_UP));
        self.kept_for.extend(shown.iter().filter_map(|k| k.strip_prefix(crate::knowledge::LOOKED_UP)?.rsplit_once('/')).map(|(id, _)| id.to_string()));
        let (mut out, mut shows) = (recalled.to_string(), Vec::new());
        if let Some(g) = &self.given {
            let (note, new) = g.note(shown);
            out = out.replacen(&g.full(), &note, 1);
            shows = new;
        }
        // The map is shown again only when it has changed or its note is gone.
        if !self.map.is_empty() {
            use std::hash::{Hash, Hasher};
            let mut sum = std::collections::hash_map::DefaultHasher::new();
            self.map.hash(&mut sum);
            let key = format!("map/{:x}", sum.finish());
            if shown.contains(&key) {
                out = js::trim(&out.replacen(&self.map, "", 1)).to_string();
            } else {
                shows.push(json!([key, "Knowledge map"]));
            }
        }
        (out, shows)
    }
    fn rent_ctx(&self) -> Option<u64> {
        self.rent.on.as_ref().and_then(crate::rental_run::Rentals::ctx_of)
    }
    fn rent_big(&mut self, tokens: usize, memory: usize) {
        self.rent.tokens = tokens;
        if self.rent.want || self.rent.guest || self.rent.offered || tokens * 10 <= memory * 9 {
            return;
        }
        let Some(env) = self.env.clone() else { return };
        let Ok(Some(r)) = crate::rent::current_rental(&env.cfg) else { return };
        // A card that can't be pressed yet would only be in the way of a job that carries on here.
        if self.desk.rentals().can_start(self.desk, &r, crate::rental_run::estimate(&r, tokens as f64, 3000.0, 10.0)).is_err() {
            return;
        }
        let k = |n: usize| js::num_text(js::round(n as f64 / 1000.0));
        self.offer_rent(&r, tokens as f64, &format!("This chat and its files come to about {}K tokens, and the model here holds {}K.", k(tokens), k(memory)));
        self.emit(json!({ "type": "announce", "text": "This chat is close to the memory of the model here. The job goes on; the card below hires a larger one for it." }));
    }

    fn trimmed(&mut self, from: usize) {
        self.cut = from;
    }

    fn loaded_ctx(&self, model: &str, asked: Option<u64>) -> Option<u64> {
        if crate::chat_heads::of_model(model).is_some() {
            return Some(crate::chat_heads::CTX);
        }
        // llamacpp.js post: max_tokens is the memory the engine holds this brain with (currentCtx). A step that asks
        // for none uses the brain as it is loaded (isLoaded); one that asks for another size loads it again first.
        match self.link.current() {
            Some((m, c)) if m == model && (asked.is_none() || c == asked || self.link.sizes_itself()) => c,
            _ => asked,
        }
    }

    fn load_secs(&self, model: &str) -> Option<u64> {
        self.link.estimate(model)
    }
    fn holds(&self, model: &str) -> bool {
        if crate::chat_heads::of_model(model).is_some() {
            return true;
        }
        self.link.current().is_some_and(|(m, _)| m == model) || self.link.beside_current().is_some_and(|m| m == model)
    }

    fn sticky(&self) -> Vec<String> {
        self.desk.inner.sticky.lock().unwrap().iter().find(|(s, _)| *s == self.session).map(|(_, g)| g.groups()).unwrap_or_default()
    }

    fn keep_groups(&mut self, used: &[String], turns: u32) {
        let mut all = self.desk.inner.sticky.lock().unwrap();
        let mut mine = all.iter().position(|(s, _)| *s == self.session).map(|i| all.remove(i).1).unwrap_or_default();
        mine.keep(used, turns);
        all.push((self.session.clone(), mine));
        if all.len() > 50 {
            all.remove(0);
        }
    }

    fn before(&self) -> Vec<Value> {
        self.before.clone()
    }

    fn borrow(&mut self) -> bool {
        if self.desk.inner.borrow.lock().unwrap().is_none() {
            return false;
        }
        if self.borrowing.is_none() {
            self.borrowing = Some(Borrowing::default());
        }
        true
    }

    fn event(&mut self, ev: Value) {
        if ev["type"] == "hat" {
            self.copy = ev["copy"].as_str().unwrap_or("").to_string();
            self.hat = Some((ev["hat"].as_str().unwrap_or("reviewer").to_string(), ev["label"].as_str().unwrap_or("Review").to_string()));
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
        let (hat, label) = self.hat.clone().unwrap_or_else(|| ("reviewer".into(), "Review".into()));
        let step = json!({ "hat": hat, "label": label, "copy": self.copy, "task": js::slice(task, 140), "state": "in progress", "at": (self.now)() });
        self.desk.hat_step(&self.job, Some(step), None);
        // The "on it" status comes once its brain is in (wearHat: ensureModel, then setState busy), in `reply`.
    }

    fn hat_end(&mut self, ok: bool) {
        let state = if ok { "completed" } else if self.stopped() { "cancelled" } else { "failed" };
        self.desk.hat_step(&self.job, None, Some(state));
        self.hat = None;
    }

    fn own_tool_start(&mut self, call: &Value) -> Built<()> {
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        let summary = run_tools::summary(&name, &args)?;
        self.emit(json!({ "type": "tool", "name": name, "summary": summary }));
        self.desk.note_step(&self.job, &summary);
        self.desk.watch_step(&self.job, &summary, 0);
        self.own_started = Some((Instant::now(), summary));
        // brain-tool-runs.js inChangeTurn: what the copy's run saves is part of this turn (Undo takes it back).
        if let (Some(env), Some(ask)) = (&self.env, &self.ask_id) {
            let scope = turn_changes::Scope::new(&env.home.data_dir, &self.session, ask, &self.job, &name, (self.now)());
            self.own_scope = Some(turn_changes::enter(scope));
        }
        // handoff.js: a step that changes something is on the job's record (queue.json) before it runs, and after.
        self.ledger.begin(&name, &args, (self.now)());
        if handoff::side_effect(&name) {
            self.desk.save_queue_now();
        }
        Ok(())
    }

    fn own_tool_end(&mut self, call: &Value, text: &str, ok: bool) {
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
        let (started, summary) = self.own_started.take().unwrap_or_else(|| (Instant::now(), name.to_string()));
        self.desk.watch_result(&self.job, text);
        let mut step = json!({ "tool": name, "what": js::slice(&summary, 160), "ok": ok, "ms": started.elapsed().as_millis() as u64, "chars": js::len16(text) });
        let shown = self.desk.inner.status.lock().unwrap()["model"].as_str().unwrap_or("").to_string();
        if !shown.is_empty() {
            step["brain"] = json!(js::slice(&brain_label(self.cfg_now(), &shown), 80));
        }
        self.trace.push(step);
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        self.ledger.action(name, &args, ok, text, (self.now)());
        if handoff::side_effect(name) {
            self.desk.save_queue_now();
        }
        let changed = self.own_scope.take().map(turn_changes::leave).unwrap_or(0);
        if changed > 0 {
            if let Some(a) = &self.ask_id {
                self.emit(json!({ "type": "turn-changed", "askId": a }));
            }
        }
    }

    fn pending(&self) -> Vec<String> {
        let now = (self.now)();
        self.offers.lock().unwrap().iter().filter(|o| now - o.at < 7_200_000).filter_map(|o| o.sw.clone()).collect()
    }

    fn reply(&mut self, body: &Value, review: bool) -> Built<Value> {
        if self.stopped() {
            return unsupported("Stopped.");
        }
        let model = body["model"].as_str().unwrap_or("").to_string();
        let ctx = body.get("max_tokens").and_then(Value::as_u64);
        // The rented model (rental_run.rs): the job's own replies go there; copies, reviews and picture looks stay here.
        let rented = if review || self.looking.is_some() { None } else { self.rent.on.clone() };
        let (model, rent_at) = match &rented {
            None => (model, None),
            Some(r) => match self.rent_remote(r) {
                Ok((m, remote)) => (m, Some(remote)),
                Err(_) if self.stopped() => return unsupported("Stopped."),
                Err(why) => return Ok(self.rent_back(r, &why)),
            },
        };
        // A cloud brain (cloud_brains.rs): nothing loads here; the request goes to its service (remote.rs).
        let cloud = if rent_at.is_some() { rent_at } else if crate::cloud_brains::is_cloud(&model) || crate::serverless::is_serverless(&model) { Some(self.cloud_remote(&model, review)?) } else { None };
        // A reviewer on another computer (Settings, Models, Review on another computer): the review's thinking runs
        // there and its file reading here; the main brain stays loaded. If it can't, the check runs here.
        if review && cloud.is_none() && self.hat.as_ref().is_none_or(|h| h.0 == "reviewer") {
            if let Some(msg) = self.review_far(body)? {
                return Ok(msg);
            }
        }
        // Borrow a brain: another of your devices thinks this reply when one is free; else it is thought here.
        if !review && cloud.is_none() && self.looking.is_none() {
            if let Some(msg) = self.borrowed(body)? {
                return Ok(msg);
            }
        }
        if !review {
            self.model = model.clone();
        }
        let desk = self.desk;
        let looking = self.looking.is_some();
        let hat_id = if review { Some(self.hat.as_ref().map(|h| h.0.clone()).unwrap_or_else(|| "reviewer".into())) } else { None };
        // brain-hats.js: a review brain that still has to load has its own load line (the hat line went out quiet).
        let mut said = |secs: u64, from: Option<String>| {
            let line = match hat_id.as_deref() {
                Some("reviewer") => review_load_line(self.cfg_now(), &model, from.as_deref(), secs),
                Some(h) if review => load_line_as(self.cfg_now(), &model, h, from.as_deref(), secs),
                _ => load_line(self.cfg_now(), &model, from.as_deref(), secs, looking),
            };
            (self.emit)(json!({ "type": "announce", "text": line, "seconds": secs }));
            // brain-loading.js ensureModel: loading, and how (into an empty engine, or a swap).
            desk.set_state("loading", &line, Some(json!(model)), Some(json!({ "mode": if from.is_some() { "swap" } else { "load" }, "from": from.clone().unwrap_or_default() })));
        };
        // sessions.js modelFor: the session's chat brain may run on the processor (Art, Gaming, Quick answers on CPU).
        let cpu = !review && self.env.as_ref().is_some_and(|e| {
            let (m, cpu, _) = crate::status::model_for(&e.cfg, "bob");
            cpu && m == model
        });
        let mut loaded_now = false;
        // brain-hats.js runHat: the review brain sits beside the main one on the processor, instead of swapping it
        // out, with "Reviewer beside main brain" on and room for it (brain-lanes.js mootBesideOk).
        let beside = cloud.is_none() && hat_id.as_deref() == Some("reviewer") && self.moot_beside_ok(&model, ctx);
        if beside {
            let link = self.link;
            let mut said_beside = |secs: u64, from: Option<String>| {
                loaded_now = true;
                let line = review_beside_line(self.cfg_now(), &model, secs);
                (self.emit)(json!({ "type": "announce", "text": line, "seconds": secs }));
                desk.set_state("loading", &line, Some(json!(model)), Some(json!({ "mode": "add", "from": from.clone().unwrap_or_default(), "beside": true })));
            };
            if let Err(e) = link.ensure_beside(&model, ctx, &mut said_beside) {
                return super::stop_plainly(format!("The brain {} didn't load beside the main brain: {}", crate::engine::args::shown_name(self.cfg_now(), &model), js::trim(&e)));
            }
            if loaded_now {
                // brain.js onBeside: the chat page hears a second brain join.
                let label = self.env.as_ref().map(|e| bob_label(&e.cfg, &model)).unwrap_or_else(|| brain_label(&Value::Null, &model));
                self.desk.inner.bus.send(json!({ "type": "second-brain", "action": "join", "model": model, "where": "processor", "label": label }));
                self.desk.inner.bus.send(json!({ "type": "brain" }));
            }
        } else if cloud.is_none() {
            let mut said = |secs: u64, from: Option<String>| {
                loaded_now = true;
                said(secs, from)
            };
            // handoff.js needBrain: a failed load is tried again after 2 s, then 5 s (a little random), the brain let go
            // first; errors another try won't fix go straight on.
            let mut tries = 0;
            let failed = loop {
                match self.link.ensure_on(&model, ctx, cpu, &mut said) {
                    Ok(()) => break None,
                    Err(e) if tries >= LOAD_RETRY_MS.len() || no_retry(&e) || self.stopped() => break Some(e),
                    Err(e) => {
                        self.desk.log("handoff", &format!("loading {model} again (try {}): {}", tries + 2, js::slice(js::trim(&e), 200)));
                        self.link.unload_all();
                        if !pause_ms(jitter_ms(LOAD_RETRY_MS[tries]), self.stop) {
                            break Some(e);
                        }
                        tries += 1;
                    }
                }
            };
            if let Some(e) = failed {
                if self.stopped() {
                    return unsupported("Stopped.");
                }
                // Another brain won't load: the main chat brain does the job instead, and says so (handoff.js fallback).
                if let Some(main) = self.fallback_for(&model) {
                    self.desk.log("handoff", &format!("{model} wouldn't load ({}); using {main} instead", js::slice(js::trim(&e), 200)));
                    let (from, to) = match self.env.as_ref() {
                        Some(env) => (bob_label(&env.cfg, &model), bob_label(&env.cfg, &main)),
                        None => (brain_label(&Value::Null, &model), brain_label(&Value::Null, &main)),
                    };
                    (self.emit)(json!({ "type": "announce", "text": format!("The {from} didn't load, so the {to} answers instead.") }));
                    let mut again = body.clone();
                    again["model"] = json!(main);
                    return self.reply(&again, review);
                }
                // The launcher's own reason goes to the chat, so a failed load says why.
                return super::stop_plainly(format!("The brain {} didn't load: {}", crate::engine::args::shown_name(self.cfg_now(), &model), js::trim(&e)));
            }
            for note in self.link.engine_notes() {
                (self.emit)(json!({ "type": "announce", "text": note }));
            }
        }
        if let Some(r) = &rented {
            self.desk.set_state("thinking", &format!("{} (rented) is thinking", js::string_or_empty(r.get("name"))), None, None);
        } else if !review {
            self.desk.set_state("thinking", "", Some(json!(model)), None);
        } else {
            // brain-loading.js ensureModel ends a load on "thinking"; then wearHat says the copy is on it.
            if loaded_now {
                self.desk.set_state("thinking", "", Some(json!(model)), None);
            }
            // A quiet review (the Maker's, selftools.js chatOnce) wears no hat, so there is no "on it" line.
            if !self.quiet {
                let label = self.hat.as_ref().map(|h| h.1.clone()).unwrap_or_else(|| "Review".into());
                self.desk.set_state("busy", &format!("{} is on it ({label})", self.copy), Some(json!(model)), None);
            }
        }
        if let Some(n) = &self.looking {
            self.desk.set_state("thinking", &format!("Looking at {n}"), Some(json!(model)), None);
        }
        let offered: Vec<String> = body.get("tools").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.pointer("/function/name").and_then(Value::as_str).map(str::to_string)).collect();
        let tools_on = !offered.is_empty();
        let mut content = String::new();
        let mut held: Option<bool> = None;
        let quiet = self.quiet;
        let emit = |ev: Value| {
            if !quiet {
                (self.emit)(ev)
            }
        };
        // When the first words arrived, for a reply's speed when the engine gives no times (speed.rs).
        let first_seen: std::cell::Cell<Option<std::time::Instant>> = std::cell::Cell::new(None);
        // How many characters are on screen from this reply, so a retry can take them back (token-undo).
        let shown: std::cell::Cell<usize> = std::cell::Cell::new(0);
        let show = |t: &str| {
            shown.set(shown.get() + t.chars().count());
            emit(json!({ "type": "token", "text": t }));
        };
        let mut on = |d: &str| {
            if first_seen.get().is_none() {
                first_seen.set(Some(std::time::Instant::now()));
            }
            content.push_str(d);
            if !tools_on {
                show(d);
            } else {
                match held {
                    None => {
                        if !js::trim(&content).is_empty() {
                            // Bob PR 489's looksLikeTextCall: also a short sentence followed by a call.
                            if super::text_calls::looks_like_text_call(&content) {
                                held = Some(true);
                            } else {
                                held = Some(false);
                                show(&content);
                            }
                        }
                    }
                    Some(false) => show(d),
                    Some(true) => {}
                }
            }
        };
        // The model's reasoning (Bob's thinking bubble, Dec 6 2026): a think-start once per reply, then each piece as a
        // think event, which the chat's reasoning panel shows as it grows. It is never part of the answer.
        let mut thought = false;
        let who = match hat_id.as_deref() {
            Some(h) => h.to_string(),
            None => "main".to_string(),
        };
        let who = who.as_str();
        let newest = self.thought.clone();
        newest.lock().unwrap().clear();
        let mut on_think = |r: &str| {
            {
                let mut n = newest.lock().unwrap();
                n.push_str(r);
                if n.len() > 16_000 {
                    *n = crate::runner::tail(&n, 2000);
                }
            }
            if !thought {
                thought = true;
                emit(json!({ "type": "think-start", "who": who, "model": model }));
            }
            emit(json!({ "type": "think", "who": who, "text": r }));
        };
        // The turn note goes inside the newest message, so the engine keeps what it read before it. The cloud services
        // keep Bob's order.
        let noted;
        let body = if cloud.is_none() {
            let mut b = body.clone();
            if let Some(m) = b.get_mut("messages").and_then(Value::as_array_mut) {
                super::request::note_in_message(m);
            }
            noted = b;
            &noted
        } else {
            body
        };
        // system-notes.js foldSystem: a brain whose template takes a system message only first gets the later notes
        // as user notes.
        let folded = |b: &Value| -> String {
            let mut b = b.clone();
            if let Some(m) = b.get("messages").and_then(Value::as_array) {
                b["messages"] = Value::Array(super::request::fold_system(m));
            }
            serde_json::to_string(&b).unwrap_or_default()
        };
        let fold = cloud.is_none() && self.desk.inner.no_mid_system.lock().unwrap().contains(&model);
        let text = if fold { folded(body) } else { serde_json::to_string(body).unwrap_or_default() };
        let asked_at = std::time::Instant::now();
        let head = crate::chat_heads::of_model(&model);
        let mut got = match &cloud {
            Some((_, fetch)) if head.is_some() => self.head_send(fetch.as_ref(), head.unwrap(), body, &mut on, &mut on_think),
            Some((r, fetch)) => super::remote::chat_seen(fetch.as_ref(), r, body, self.stop, &mut on, &mut on_think),
            None => stream::chat_seen(if beside { self.link.beside_port() } else { self.link.port() }, &text, &self.link.wait(), self.stop, &mut on, &mut on_think),
        };
        // llamacpp.js: the template refused a system note mid-chat, so the notes are folded in from now on and the
        // request is sent once more.
        let mut fold = fold;
        if let (None, false, Err(Fail::Server(why))) = (&cloud, fold, &got) {
            if super::request::mid_system_refused(why) {
                self.desk.inner.no_mid_system.lock().unwrap().insert(model.clone());
                fold = true;
                got = stream::chat_seen(if beside { self.link.beside_port() } else { self.link.port() }, &folded(body), &self.link.wait(), self.stop, &mut on, &mut on_think);
            }
        }
        if cloud.is_none() {
            let resend = |on: &mut dyn FnMut(&str), on_think: &mut dyn FnMut(&str)| {
                let text = if fold { folded(body) } else { serde_json::to_string(body).unwrap_or_default() };
                stream::chat_seen(self.link.port(), &text, &self.link.wait(), self.stop, on, on_think)
            };
            // brain-asking.js chatRetry: a busy engine (503, 429, still loading) is asked again twice, 1.5 s then 3 s apart.
            let mut busy = 0;
            while busy < 2 {
                let Err(Fail::Server(why)) = &got else { break };
                if fail_kind(why) != Some(FailKind::Busy) || !pause_ms(1500 << busy, self.stop) {
                    break;
                }
                busy += 1;
                got = resend(&mut on, &mut on_think);
            }
            // A reply that stopped before its end mark, an engine lost mid-reply, or one out of memory or out of step:
            // the brain is loaded again (from fresh for memory and out of step) and asked once more. What was already
            // on screen is taken back first, so nothing shows twice.
            let kind = match &got {
                Ok(g) if !g.done && g.finish.is_empty() => Some(FailKind::Dropped),
                Err(Fail::Lost(_)) => Some(FailKind::Dropped),
                Err(Fail::Server(why)) => fail_kind(why).filter(|k| *k != FailKind::Busy),
                _ => None,
            };
            if let Some(kind) = kind {
                emit(json!({ "type": "retry-note", "text": "The model stopped mid-reply. Loading it again and continuing." }));
                if shown.get() > 0 {
                    emit(json!({ "type": "token-undo", "chars": shown.get() }));
                    shown.set(0);
                }
                if kind != FailKind::Dropped {
                    self.link.unload_all();
                }
                if let Err(e) = self.link.ensure_on(&model, ctx, cpu, &mut said) {
                    return super::stop_plainly(format!("The brain {} didn't load: {}", crate::engine::args::shown_name(self.cfg_now(), &model), js::trim(&e)));
                }
                got = resend(&mut on, &mut on_think);
                if let Ok(g) = &got {
                    if !g.done && g.finish.is_empty() {
                        return super::stop_plainly(format!("The brain {model} stopped mid-reply twice. Try again, or pick another brain."));
                    }
                }
            }
        }
        let ended = std::time::Instant::now();
        // A serverless endpoint bills while it works: each request's time goes in the ledger as an estimate.
        if crate::serverless::is_serverless(&model) {
            if let Some(env) = self.env.clone() {
                let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
                if let Ok((_, t)) = crate::serverless::remote_for(&env.cfg, &model, &|k| key(k)) {
                    crate::serverless::record_chat(&env.cfg, &t, asked_at.elapsed().as_millis() as f64, false);
                }
            }
        }
        if let Some(r) = &rented {
            // Item 205: it falls back once. The half answer is taken back and the rest of the job runs here.
            let why = match &got {
                Err(Fail::Stopped) => None,
                Err(Fail::Lost(w) | Fail::Server(w)) => Some(w.clone()),
                Ok(g) if !g.done && g.finish.is_empty() => Some("it stopped in the middle of its reply".to_string()),
                Ok(_) => None,
            };
            if let Some(why) = why {
                if shown.get() > 0 {
                    emit(json!({ "type": "token-undo", "chars": shown.get() }));
                }
                return Ok(self.rent_back(r, &why));
            }
            if let (Ok(g), false) = (&got, crate::serverless::is_serverless(&model)) {
                let out = g.content.len() + g.reasoning.len() + g.calls.iter().map(|c| c.1.len() + c.2.len()).sum::<usize>();
                self.desk.rentals().used(self.desk, r, g.usage.as_ref(), (body["messages"].to_string().len(), out), &self.job, &|ev| (self.emit)(ev));
            }
        }
        let got = match got {
            Ok(g) => g,
            // A cloud brain's failure is something the person can act on (a key, the service's limits): said as it is.
            Err(Fail::Lost(why) | Fail::Server(why)) if head.is_some() => return super::stop_plainly(why),
            Err(Fail::Lost(why) | Fail::Server(why)) if cloud.is_some() => return super::stop_plainly(format!("The cloud brain didn't answer: {why}")),
            Err(Fail::Stopped) => return unsupported("Stopped."),
            Err(Fail::Lost(why)) => return super::stop_plainly(format!("The brain {model} stopped answering: {why}")),
            Err(Fail::Server(why)) => return super::stop_plainly(format!("The engine refused the request: {why}")),
        };
        // llamacpp.js chatOnce (Bob's Nov 24 no-caps rule): thinking that went round in circles, with no answer and no
        // call, is asked once more with thinking off and a note to answer now. No thinking budget cuts it short first.
        let got = if got.looped && cloud.is_none() && js::trim(&got.content).is_empty() && got.calls.is_empty() && !got.reasoning.is_empty() {
            let mut again = super::request::think_off(body);
            if let Some(m) = again.get_mut("messages").and_then(Value::as_array_mut) {
                m.push(json!({ "role": "system", "content": super::guards::THINK_LOOP_NOTE }));
            }
            let text = if fold { folded(&again) } else { serde_json::to_string(&again).unwrap_or_default() };
            match stream::chat_seen(self.link.port(), &text, &self.link.wait(), self.stop, &mut on, &mut on_think) {
                Ok(g) => g,
                Err(Fail::Stopped) => return unsupported("Stopped."),
                Err(Fail::Lost(why)) => return super::stop_plainly(format!("The brain {model} stopped answering: {why}")),
                Err(Fail::Server(why)) => return super::stop_plainly(format!("The engine refused the request: {why}")),
            }
        } else {
            got
        };
        // A call written as text (llamacpp.js textCalls, as Bob PR 489 hardened it): run it as a real call. A held reply
        // that holds none is shown now.
        let mut got = got;
        if got.calls.is_empty() && tools_on {
            let names: std::collections::HashSet<String> = offered.iter().cloned().collect();
            if let Some((calls, kept)) = super::text_calls::text_calls(&got.content, &names) {
                got.calls = calls.into_iter().enumerate().map(|(i, (name, args))| (Some(format!("call_text_{i}")), name, args.to_string())).collect();
                got.content = kept;
            } else if held == Some(true) {
                if got.content.contains("<|") {
                    got.content = super::text_calls::clean_harmony(&got.content);
                }
                emit(json!({ "type": "token", "text": got.content }));
            }
        } else if held == Some(true) && !got.content.is_empty() {
            emit(json!({ "type": "token", "text": got.content }));
        }
        if !got.done && got.finish.is_empty() {
            return super::stop_plainly(format!("The brain {model} stopped mid-reply. Try again, or pick another brain."));
        }
        // The request's speed, from what the engine already sent and the two clocks above: costs nothing extra.
        let seen_ms = first_seen.get().map(|f| f.duration_since(asked_at).as_secs_f64() * 1000.0);
        // The reply's speed is this computer's: a rented model's requests aren't in it.
        if rented.is_none() {
            self.speeds.push(super::speed::Request::read(&model, got.timings.as_ref(), ended.duration_since(asked_at).as_secs_f64() * 1000.0, seen_ms));
        }
        if let Some(t) = got.timings.as_ref().filter(|_| rented.is_none()) {
            let n = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
            let used = n("prompt_n") + n("cache_n") + n("predicted_n");
            if used > 0 {
                self.stats = Some((used, self.link.ctx()));
            }
        }
        // A service's own count fills the chat's memory line (the engine's is above).
        if let (Some(_), Some(u)) = (head, &got.usage) {
            let (_, sent, wrote) = crate::chat_heads::cost("", u);
            self.stats = Some(((sent + wrote) as u64, crate::chat_heads::CTX));
        }
        let mut msg = json!({ "role": "assistant", "content": got.content });
        if !got.calls.is_empty() {
            let mut calls = Vec::new();
            for (id, name, raw) in &got.calls {
                // loop-help.js repairJson: broken JSON is mended where that's sure; what can't be read goes to the
                // call check as written, which sends it back with what's wrong.
                let args: Value = if raw.is_empty() {
                    json!({})
                } else {
                    match serde_json::from_str(raw) {
                        Ok(v) => v,
                        Err(_) => super::guards::repair_json(raw).unwrap_or_else(|| Value::String(raw.clone())),
                    }
                };
                // tool-kinds.js giveIds: a call the engine sent with no id gets one.
                let id = id.clone().filter(|i| !i.is_empty()).unwrap_or_else(new_call_id);
                let mut c = json!({ "id": id, "function": { "name": name, "arguments": args } });
                // Gemini wants its signature back with the call (remote.rs signed_calls).
                if let Some((_, x)) = got.beside.iter().find(|(at, _)| *at == calls.len()).filter(|_| cloud.is_some()) {
                    c["extra_content"] = x.clone();
                }
                // Item 210: a call cut off at the length limit never runs (the call check sends it back).
                if got.finish == "length" {
                    c["cut"] = json!(true);
                }
                calls.push(c);
            }
            msg["tool_calls"] = Value::Array(calls);
        }
        // brain-prompting.js cutNote: the person is told the answer stopped at the length limit, or (said whether or
        // not it held calls) that it kept repeating itself and was stopped.
        let note = if got.looped { Some(super::guards::REPEAT_REPLY_NOTE) } else if got.finish == "length" && got.calls.is_empty() { Some(super::guards::CUT_REPLY_NOTE) } else { None };
        if let Some(note) = note {
            emit(json!({ "type": "correction", "text": note }));
            msg["correction"] = json!(note);
        }
        Ok(msg)
    }

    /// brain-run-on.js askTogether: two or more calls in one reply that each need an OK go on one card first.
    /// plan.js planGate: before a reply's calls run. A big job without a plan waits: Bob is asked for one first, and if
    /// he still starts without one, the calls go on a plan card the system puts together. Some(text) = hold them all.
    fn plan_gate(&mut self, calls: &[Value]) -> Built<Option<String>> {
        let Some(env) = self.env.clone() else { return Ok(None) };
        if !super::is_true(&env.cfg, "/planFirst") || self.plan.shown || calls.is_empty() {
            return Ok(None);
        }
        let names: Vec<String> = calls.iter().map(|c| c.pointer("/function/name").map(|v| js::string(Some(v))).unwrap_or_default()).collect();
        if names.iter().any(|n| n == "show_plan") {
            return Ok(None);
        }
        let off = tools::off_tools(&env)?;
        let usable = |n: &str| tools::raw_schema(n).is_some() && !off.contains(n);
        let changing = names.iter().filter(|n| has_ok_check(n) && usable(n)).count();
        let big = names.iter().any(|n| PLAN_BIG_TOOLS.contains(&n.as_str()) && usable(n)) || self.plan.steps + changing >= 3;
        if !big {
            self.plan.steps += changing;
            return Ok(None);
        }
        let who = super::who(&env.cfg);
        if self.plan.declined {
            return Ok(Some(format!("(Not done: {who} said not now to this job's plan. Don't do it; ask what they'd like instead.)")));
        }
        if !self.plan.nudged {
            self.plan.nudged = true;
            return Ok(Some(format!("(Not done yet: \"Plan before big jobs\" is on and this is a big job. Call show_plan first with every step of the job, in order, then do them once {who} says go ahead.)")));
        }
        let steps: Vec<(String, Value, String)> = calls
            .iter()
            .filter_map(|c| {
                let name = c.pointer("/function/name").map(|v| js::string(Some(v))).unwrap_or_default();
                if tools::raw_schema(&name).is_none() || name == "ask_together" {
                    return None;
                }
                let args = match c.pointer("/function/arguments").cloned().unwrap_or(Value::Null) {
                    Value::String(t) => serde_json::from_str(&t).unwrap_or(json!({})),
                    Value::Null => json!({}),
                    v => v,
                };
                let sum = run_tools::summary(&name, &args).unwrap_or_else(|_| name.clone());
                let mut ch = sum.chars();
                let say = ch.next().map(|f| f.to_uppercase().collect::<String>() + ch.as_str()).unwrap_or_default();
                Some((name, args, say))
            })
            .collect();
        Ok(self.show_plan(&env, "", "", &steps, true)?.map(|said| format!("(Not done: {said})")))
    }

    /// solo-effort.js card through plan.js showPlan: Max's checked plan, one line a step, on the plan card.
    fn solo_plan_card(&mut self, steps: &[String]) -> Built<flow::PlanPick> {
        let Some(env) = self.env.clone() else { return Ok(flow::PlanPick::Go) };
        // Skip approvals on: no card at all (docs/default-on.md, unhobble rule 3), so the checked plan just goes ahead.
        // A deliberate difference from Bob, whose plan card still waits then.
        if free_on(&env.cfg) {
            self.plan.shown = true;
            return Ok(flow::PlanPick::Go);
        }
        self.plan.shown = false;
        self.plan.declined = false;
        self.plan.change.clear();
        let steps: Vec<(String, Value, String)> = steps.iter().map(|s| (String::new(), Value::Null, s.clone())).collect();
        self.show_plan(&env, "", "", &steps, false)?;
        Ok(if self.plan.shown {
            flow::PlanPick::Go
        } else if !self.plan.change.is_empty() {
            flow::PlanPick::Change(self.plan.change.clone())
        } else {
            flow::PlanPick::No
        })
    }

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
        if steps.iter().filter(|s| has_ok_check(&s.0)).count() < 2 {
            return Ok(());
        }
        let usable = Self::usable_checks(&env)?;
        let items = self.gather(&env, &steps, &usable)?;
        if items.len() < 2 {
            return Ok(());
        }
        self.ask_once(&items)?;
        Ok(())
    }

    /// brain-tool-runs.js runTool: every save the tool makes is tied to this turn (Undo takes the whole turn back), and
    /// the window hears the turn changed something.
    fn tool(&mut self, call: &Value, msgs: &[Value]) -> Built<Ran> {
        let mut call = call.clone();
        if let (Some(env), Some(a)) = (&self.env, call.pointer_mut("/function/arguments")) {
            crate::mesh_jobs::trim_args(&env.cfg, a);
        }
        let call = &call;
        // mail-guard.js mailInChat: e-mail anywhere in the chat's tool results locks it.
        if !self.mail_read && msgs.iter().any(|m| m["role"] == "tool" && m["content"].as_str().is_some_and(super::mail_safe::holds_mail)) {
            self.mail_read = true;
        }
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
        // Quarantine (quarantine.js gate): before the call runs, an action by someone in quarantine is refused, and a
        // watch that has tripped asks on its card first.
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        // A job from another device: only its own tools.
        if let Some(env) = self.env.as_ref().filter(|e| !crate::mesh_jobs::may_use(&e.cfg, &name)) {
            return Ok(Ran { text: crate::mesh_jobs::not_here(&env.cfg), hinted: true, ..Default::default() });
        }
        let who = self.actor();
        if let Some(env) = self.env.clone() {
            let data = env.home.data_dir.clone();
            let held = match self.q.gate(&env.cfg, &data, &name, &args, &who) {
                super::quarantine::Gate::Go => None,
                super::quarantine::Gate::Refuse(text) => Some(text),
                super::quarantine::Gate::Ask => {
                    let outcome = self.quarantine_ask(&env)?;
                    super::quarantine::after_card(&env.cfg, &data, outcome, &who)
                }
            };
            if let Some(text) = held {
                self.q.after(&env.cfg, &data, &name, &args, &text, &who, free_on(&env.cfg), (self.now)());
                return Ok(Ran { text, ..Default::default() });
            }
        }
        let scope = match (&self.env, &self.ask_id) {
            (Some(env), Some(ask)) => Some(turn_changes::Scope::new(&env.home.data_dir, &self.session, ask, &self.job, &name, (self.now)())),
            _ => None,
        };
        let ran = match scope {
            None => self.tool_now(call),
            Some(scope) => {
                let (ran, changed) = turn_changes::in_turn(scope, || self.tool_now(call));
                if changed > 0 {
                    if let Some(a) = &self.ask_id {
                        self.emit(json!({ "type": "turn-changed", "askId": a }));
                    }
                }
                ran
            }
        };
        if let Ok(r) = &ran {
            self.desk.watch_result(&self.job, &r.text);
            self.keep_record(&name, &args, &r.text);
        }
        // brain-tool-runs.js: the last call that failed, for offer_setup to name what really stopped it.
        if let Ok(r) = &ran {
            if name != "offer_setup" && (r.ok == Some(false) || r.text.starts_with("Error:")) {
                self.last_failed = Some((name.clone(), js::slice(&r.text, 400)));
            }
            // quarantine.js after: what came back, counted.
            if let Some(env) = self.env.clone() {
                self.q.after(&env.cfg, &env.home.data_dir, &name, &args, &r.text, &who, free_on(&env.cfg), (self.now)());
            }
        }
        ran
    }

    fn strike(&mut self, detail: &str) {
        if let Some(env) = self.env.clone() {
            let who = self.actor();
            self.q.note_strike(&env.cfg, &env.home.data_dir, detail, &who, (self.now)());
        }
    }

    fn maybe_ask(&mut self) -> Built<bool> {
        let Some(env) = self.env.clone() else { return Ok(false) };
        if self.q.tripped.is_none() {
            return Ok(false);
        }
        Ok(self.quarantine_ask(&env)? == super::quarantine::Outcome::Quarantined)
    }

    fn review_flag(&mut self, review: &str) -> Built<bool> {
        let Some(env) = self.env.clone() else { return Ok(false) };
        if !self.q.flag_from_reviewer(&env.cfg, &env.home.data_dir, review) {
            return Ok(false);
        }
        self.maybe_ask()
    }

    fn copy_held(&self, hat: &str) -> Option<String> {
        let env = self.env.as_ref()?;
        let held = super::quarantine::copy_held(&env.cfg, &env.home.data_dir, hat)?;
        crate::logbook::log(&env.cfg, "quarantine", &format!("didn't send {hat}: in quarantine"));
        Some(held)
    }
}

impl Live<'_> {
    /// brain-run-on.js, the start of a job for the rented model: whether it still waits for its Hire it card. An
    /// approved one runs there from the first reply; with nothing in the slot it runs here and says so.
    fn rent_ready(&mut self) -> bool {
        if !self.rent.want || self.rent.guest {
            return false;
        }
        let Some(env) = self.env.clone() else { return false };
        let Ok(Some(r)) = crate::rent::current_rental(&env.cfg) else {
            self.emit(json!({ "type": "announce", "text": "No rental is picked (Settings, Rented GPUs), so this runs here." }));
            return false;
        };
        if self.rent.ok || self.desk.rentals().approved(self.desk, &r) {
            self.rent.on = Some(r);
            return false;
        }
        self.rent.slot = Some(r);
        true
    }

    /// brain-setup-offers.js offerRent: the Hire it card, once a turn. (its estimate, why it can't be hired yet)
    fn offer_rent(&mut self, r: &Value, tokens: f64, why: &str) -> Option<(String, String)> {
        if std::mem::replace(&mut self.rent.offered, true) {
            return None;
        }
        let (ev, est, blocked) = self.desk.rentals().offer(self.desk, r, &self.job, tokens, why);
        self.emit(ev);
        Some((est, blocked))
    }

    /// tools.js hire_brain: shows the card; nothing is spent until it is pressed.
    fn hire_brain(&mut self, env: &Env, args: &Value) -> String {
        let Ok(Some(r)) = crate::rent::current_rental(&env.cfg) else { return "There is no rented brain in its slot (Settings, Rented GPUs). Say so in one line and carry on here.".into() };
        if self.rent.on.is_some() {
            return "This job is running on the rented brain already. Carry on.".into();
        }
        let why = js::slice(&js::string_or_empty(args.get("why")), 200);
        match self.offer_rent(&r, self.rent.tokens as f64, &why) {
            None => "The card is already on screen. Say so in one line and stop there.".into(),
            Some((_, blocked)) if !blocked.is_empty() => format!("The rented brain can't be hired yet: {blocked} Say that in one line and carry on here."),
            Some((est, _)) => format!("A card with a \"Hire it\" button is now under this chat ({est}). Tell {} in one line why this job needs the rented brain and that one press runs it there; stop after that and don't do the job here.", super::who(&env.cfg)),
        }
    }

    /// Where the rented model answers, started if it has to be, and the name its replies go under.
    #[allow(clippy::type_complexity)]
    fn rent_remote(&mut self, r: &Value) -> Result<(String, (super::remote::Remote, Arc<dyn crate::outside::Fetch>)), String> {
        let desk = self.desk;
        let fetch = desk.rent_fetch().ok_or("this copy of the app has no connection to the internet set up")?;
        if !std::mem::replace(&mut self.rent.said, true) {
            let service = crate::rent::service_of(r.get("service")).map(|s| s["name"].clone()).unwrap_or(Value::Null);
            self.emit(json!({ "type": "rent", "action": "thinking", "rental": r["name"], "service": service }));
        }
        if r["service"] == "runpod-serverless" {
            desk.rentals().can_start(desk, r, 0.0)?;
            // Lightsmith's own endpoints, with Lamplight on them (serverless.rs): woken, asked and counted as in chat.
            let model = format!("{}{}", crate::serverless::PREFIX, js::string_or_empty(r.get("id")));
            let at = self.cloud_remote(&model, false).map_err(|e| e.to_string())?;
            return Ok((model, at));
        }
        let remote = desk.rentals().remote(desk, r, &self.job, self.stop, &|ev| (self.emit)(ev))?;
        Ok((js::string_or_empty(r.get("model")), (remote, fetch)))
    }

    /// The rented model couldn't answer: said in the chat, and the rest of the job runs here.
    fn rent_back(&mut self, r: &Value, why: &str) -> Value {
        let name = js::string_or_empty(r.get("name"));
        self.desk.rent_log(&format!("{name} couldn't take it ({}); the rest of the job runs here", js::slice(why, 200)));
        self.emit(json!({ "type": "rent", "action": "back", "rental": name, "why": js::slice(why, 400) }));
        self.rent.on = None;
        self.rent.fell = true;
        json!({ "rentBack": true })
    }

    /// Where a cloud brain answers and the way to the web to reach it, or why it can't be used (said plainly). The
    /// first request of a turn on a cloud brain says where the chat is going (cloud_brains.rs where_line).
    fn cloud_remote(&mut self, model: &str, review: bool) -> Built<(super::remote::Remote, Arc<dyn crate::outside::Fetch>)> {
        // The app's desk always has both (Desk::for_brain); a desk built without them says so plainly instead of
        // stopping the turn as unported.
        let Some(env) = self.env.clone() else { return super::stop_plainly("The cloud brain can't be used: the settings weren't read for this job.") };
        let Some((fetch, _)) = self.desk.inner.web.lock().unwrap().clone() else { return super::stop_plainly("The cloud brain can't be used: this copy of the app has no connection to the internet set up.") };
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        if crate::serverless::is_serverless(model) {
            // A rented Lamplight endpoint (serverless.rs): woken before the first request of the turn, which can take
            // minutes while a worker starts and loads the model.
            let (r, t) = match crate::serverless::remote_for(&env.cfg, model, &|k| key(k)) {
                Ok(x) => x,
                Err(why) => return super::stop_plainly(why),
            };
            if !self.cloud_said {
                self.cloud_said = true;
                if !review {
                    (self.emit)(json!({ "type": "announce", "text": crate::serverless::waking_line(&t) }));
                }
                let started = std::time::Instant::now();
                let stop = self.stop;
                let woke = crate::serverless::wake_with(
                    &mut || if stop.load(std::sync::atomic::Ordering::SeqCst) { crate::serverless::Health::Refused("Stopped.".into()) } else { crate::serverless::ping_via(fetch.as_ref(), &t.base, &t.key) },
                    crate::serverless::WAKE_LIMIT,
                    &|d| std::thread::sleep(d),
                    &mut |_, _| {},
                );
                crate::serverless::record_chat(&env.cfg, &t, started.elapsed().as_millis() as f64, true);
                if let crate::serverless::Woke::NotReady { why, .. } = woke {
                    return super::stop_plainly(format!("{} did not start: {why}", t.name));
                }
            }
            return Ok((r, fetch));
        }
        if let Some(h) = crate::chat_heads::of_model(model) {
            // Checked, sent and counted by chat_heads.rs `send`; this only says that the request goes out.
            let s = h.service();
            return Ok((super::remote::Remote { name: s.name.into(), base: s.base.into(), key: String::new(), model: h.model(&env.cfg), style: s.style, extra: Default::default() }, fetch));
        }
        let r = match crate::cloud_brains::remote(&env.cfg, model, &|k| key(k)) {
            Ok(r) => r,
            Err(why) => return super::stop_plainly(why),
        };
        if !self.cloud_said && !review {
            self.cloud_said = true;
            if let Some((b, s)) = crate::cloud_brains::find(model) {
                (self.emit)(json!({ "type": "announce", "text": crate::cloud_brains::where_line(b, s) }));
            }
        }
        Ok((r, fetch))
    }

    /// What read_email and manage_email need: the settings, the app password from the locked store (read only when a
    /// mail server is reached), and the way to the server.
    fn mail(&self, env: &Env) -> super::mail_read::Mail {
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        let connect = self.desk.inner.mail.lock().unwrap().clone().unwrap_or_else(super::mail_read::real_connect);
        super::mail_read::Mail { cfg: env.cfg.clone(), password: Arc::new(move || key("BOB_EMAIL_PASSWORD")), connect, now: (self.now)(), data_dir: env.home.data_dir.clone() }
    }

    /// The tool call log's entry for one call (tool_record.rs). Another person's job is never kept.
    fn keep_record(&self, name: &str, args: &Value, text: &str) {
        let Some(env) = &self.env else { return };
        let guest = self.desk.inner.st.lock().unwrap().queue.iter().any(|j| j.id == self.job && j.extra.contains_key("guest"));
        if guest {
            return;
        }
        let thought = self.thought.lock().unwrap().clone();
        let turn = self.ask_id.clone().unwrap_or_default();
        let call = super::tool_record::Call { job: &self.job, turn: &turn, ask: &self.turn_text, thought: &thought, now: (self.now)() };
        super::tool_record::keep(&env.cfg, &env.home.data_dir, env.machine.as_ref(), name, args, text, &call);
    }

    /// Runs something that takes a `Cut`, with Stop cutting it.
    fn with_cut<T>(&self, run: impl FnOnce(&Arc<crate::outside::Cut>) -> T) -> T {
        let (cut, done, stop) = (crate::outside::Cut::new(), AtomicBool::new(false), self.stop);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if stop.load(Ordering::SeqCst) {
                        cut.cut();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            let out = run(&cut);
            done.store(true, Ordering::SeqCst);
            out
        })
    }

    fn call_api(&self, env: &Env, args: &Value, on: bool) -> Result<String, String> {
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        let fetch: Arc<dyn crate::outside::Fetch> = self.desk.inner.web.lock().unwrap().as_ref().map(|w| w.0.clone()).unwrap_or_else(|| Arc::new(crate::outside::Curl));
        self.with_cut(|cut| super::api_call::run(env, args, on, &|k| key(k), fetch.as_ref(), cut))
    }

    /// read_calendar: files on this computer, and calendar links through the desk's way to the web (Stop cuts a read
    /// under way).
    fn calendar(&self, env: &Env, args: &Value) -> Built<Result<String, String>> {
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        let fetch = self.desk.inner.web.lock().unwrap().clone().map(|(f, _)| f);
        let off = |z: &str, ms: i64| super::calendar::zone_off(env, z, ms);
        let cut = crate::outside::Cut::new();
        let k = |n: &str| key(n);
        let cx = super::calendar::Cal { cfg: &env.cfg, on: super::self_help::tool_on(&env.cfg, "calendar"), now: (self.now)(), zone: env.zone(), off: &off, key: &k, fetch: fetch.as_deref(), cut: cut.clone() };
        let stop: &AtomicBool = self.stop;
        let done = AtomicBool::new(false);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if stop.load(Ordering::SeqCst) {
                        cut.cut();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            let r = super::calendar::run(&cx, args);
            done.store(true, Ordering::SeqCst);
            r
        })
    }

    /// web_search and fetch_page, with what was looked up before (looked_up.rs): it answers a search it has everything
    /// for, once, and stands in when the web can't be reached. What is read is kept for the turn's end.
    fn look_up(&mut self, env: &Env, name: &str, args: &Value) -> Built<Result<String, String>> {
        let lib = crate::library::dir(&env.home);
        let today = run_tools::ymd((self.now)());
        let q = js::string_or_empty(args.get("query"));
        // "Only the past week" is answered by what was read in the past week.
        let days = match js::string_or_empty(args.get("when")).as_str() {
            "day" => Some(1),
            "week" => Some(7),
            "month" => Some(31),
            "year" => Some(366),
            _ => None,
        };
        let since = days.map(|d| run_tools::ymd((self.now)() - d * 86_400_000)).unwrap_or_default();
        if name == "web_search" {
            if let Some(kept) = crate::looked_up::instead_of_web(&lib, &env.cfg, &q, &since, &today, &mut self.kept_for) {
                return Ok(Ok(kept));
            }
        }
        let r = self.web(env, name, args)?;
        Ok(match r {
            Ok(t) => {
                let mut more = String::new();
                if name == "web_search" {
                    // The web had nothing: what was read before stands in, whatever its age. Else what is kept on the
                    // same thing goes under the results.
                    let none = ["No results", "The search pages are blocking"].iter().any(|n| t.starts_with(n));
                    more = if none { crate::looked_up::offline(&lib, &env.cfg, name, args, &self.turn_text, &today) } else { crate::looked_up::beside_web(&lib, &env.cfg, &q, &t, &since, &today, &mut self.kept_for) };
                    // A web search is a lookup too: what the packs have on its words goes with it.
                    if crate::mesh_jobs::guest_of(&env.cfg).is_none() {
                        more.push_str(&crate::lightwell_again::beside_search(&lib, &env.cfg, &q, none, &mut self.shelf_given));
                    }
                    self.looked.asks.push(q);
                    self.looked.results.push(t.clone());
                } else if js::truthy(args.get("find")) {
                    self.looked.asks.push(js::string(args.get("find")));
                }
                Ok(beside(name, &t, &more, &env.cfg))
            }
            Err(m) => match crate::looked_up::offline(&lib, &env.cfg, name, args, &self.turn_text, &today) {
                s if s.is_empty() || self.stop.load(Ordering::SeqCst) => Err(m),
                s => Ok(beside(name, &format!("The web gave an error: {m}"), &s, &env.cfg)),
            },
        })
    }

    /// The turn has its answer: what it looked up is saved, unless the chat isn't kept, it holds e-mail, or saving is
    /// off or held (looked_up.rs).
    fn keep_looked_up(&mut self, answer: &str) {
        let looked = std::mem::take(&mut self.looked);
        let pages = std::mem::take(&mut *self.pages.lock().unwrap());
        let Some(env) = &self.env else { return };
        let cfg = &env.cfg;
        let own = !self.guest && !crate::chats::is_guest_id(&self.session) && !crate::mesh_jobs::hushed(cfg) && crate::mesh_jobs::guest_of(cfg).is_none();
        if (pages.is_empty() && looked.results.is_empty()) || !own || self.mail_read || js::trim(answer).is_empty() || !crate::looked_up::on(cfg) || crate::looked_up::held(cfg, &env.home.data_dir).is_some() {
            return;
        }
        let mut asks = vec![self.turn_text.clone()];
        asks.extend(looked.asks);
        let web = self.desk.inner.web.lock().unwrap().clone().filter(|_| run_tools::web_on(cfg)).map(|(fetch, state)| {
            let mut w = super::web::Web::real(fetch, crate::outside::Cut::new(), &self.job, None);
            w.state = state;
            w
        });
        let looked = crate::looked_up::Looked { asks, answer: answer.to_string(), pages, results: looked.results };
        crate::looked_up::after_answer(crate::library::dir(&env.home), cfg.clone(), looked, web, (self.now)());
    }

    /// fetch_page and web_search through the desk's way to the web, with Stop cutting a request under way.
    fn web(&self, env: &Env, name: &str, args: &Value) -> Built<Result<String, String>> {
        let Some((fetch, state)) = self.desk.inner.web.lock().unwrap().clone() else { return unsupported(format!("running the {name} tool without a way to the web")) };
        let cut = crate::outside::Cut::new();
        let mut w = super::web::Web::real(fetch, cut.clone(), &self.job, Some(self.free_searches.clone()));
        w.state = state;
        w.seen = Some(self.pages.clone());
        if let Some(k) = self.desk.inner.web_keys.lock().unwrap().clone() {
            w.key = k;
        }
        let stop: &AtomicBool = self.stop;
        let done = AtomicBool::new(false);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if stop.load(Ordering::SeqCst) {
                        cut.cut();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            let r = if name == "watch_page" { Ok(crate::page_watch::tool(w.fetch.as_ref(), &env.cfg, args, (self.now)() as f64, &|| w.cut.is_cut())) } else { super::web::run(&w, &env.cfg, name, args) };
            done.store(true, Ordering::SeqCst);
            r
        })
    }

    /// howtos.js save_howto: the person asked to keep the steps; a card shows them, and only its Save keeps them.
    /// auto-session.js pickSessionTool's run: the answer, and the session the turn switches to (ctx.switchTo). The
    /// card is read only when leaving Gaming. One job runs at a time here, so nothing else holds another lane.
    fn pick_session(&mut self, env: &Env, args: &Value) -> String {
        let case = super::auto_session::PickCase { job_text: self.turn_text.clone(), refs: self.job_refs, switched_already: self.switched_to.is_some(), others_running: false, card_busy: None };
        let out = self.desk.inner.outside.lock().unwrap().clone();
        let game_on = self.desk.game_on();
        let card = move || if game_on { Some(true) } else { out.as_deref().and_then(|o| super::auto_session::card_busy(super::auto_session::read_card(o))) };
        let pick = super::auto_session::decide_pick(&env.cfg, args, &case, &card);
        if pick.switch_to.is_some() {
            self.switch_to = pick.switch_to.clone();
        }
        pick.text
    }

    fn save_howto(&mut self, args: &Value) -> String {
        let text = self.turn_text.clone();
        let last = super::howtos::last_job(&self.session);
        match super::howtos::save_tool(&self.howto_trail, last.as_ref(), &text) {
            Ok((when, steps)) => {
                let name = js::string_or_empty(args.get("name"));
                let o = super::howtos::offer(new_uuid(), &self.session, &when, steps, &name, (self.now)());
                self.howto_offered = true;
                self.emit(super::howtos::card(&o));
                super::howtos::SAVE_SAID.to_string()
            }
            Err(why) => why,
        }
    }

    /// brain-turns.js howtoAfter: after a job went well, one card to keep its steps, when the same kind of job went well
    /// before (howtos.rs). Not for a job from another Bob, nor when a how-to was used or offered this turn, nor when
    /// one already covers it.
    fn howto_after(&mut self, session: &str, text: &str, guest: bool) {
        let Some(env) = self.env.clone() else { return };
        if !super::howtos::on(&env.cfg) || guest {
            return;
        }
        let now = (self.now)();
        let data = &env.home.data_dir;
        if let Some(h) = self.howto_used.take() {
            let ran: Vec<String> = self.howto_trail.iter().filter(|s| !s.failed).map(|s| s.tool.clone()).collect();
            super::howtos::after_use(data, &js::string_or_empty(h.get("id")), &ran, now);
            return;
        }
        let Some(steps) = super::howtos::worth_offering(&self.howto_trail) else { return };
        let when = super::howtos::general(text);
        super::howtos::keep_last(session, &when, &steps);
        if self.howto_offered || super::howtos::covered(data, text, now) || !super::howtos::seen_before(data, &when, &steps, now) {
            return;
        }
        let o = super::howtos::offer(new_uuid(), session, &when, steps, "", now);
        self.emit(super::howtos::card(&o));
    }

    /// brain-tool-runs.js runToolNow: one tool call run, inside the turn's change record.
    /// hands-apps.js onEvent "stopped": the user took back the mouse during this job, so the chat says so and the
    /// job's "Allow the rest" for apps ends (apps_hand.rs refuses the rest of the job itself).
    fn apps_took_back(&mut self) {
        if let Some(why) = super::apps_hand::took_back(&self.job) {
            self.answers.all.retain(|g| !g.starts_with("apps-"));
            self.emit(json!({ "type": "apps-stopped", "why": why }));
        }
    }

    /// eyes.js eyesCheck's model call: the vision model picked for "Seeing pictures" answers one question about a
    /// picture of the screen. Its words go into the tool result (eyes.rs), not into the chat.
    fn eyes_look(&mut self, question: &str, b64: &str) -> Result<String, String> {
        let Some(env) = self.env.as_ref() else { return Err("no settings".into()) };
        let model = super::eyes::model(&env.cfg);
        let one_slot = super::request::one_slot(&env.cfg);
        let messages = [json!({ "role": "user", "content": question, "images": [b64] })];
        let ask = super::request::Ask { model: &model, messages: &messages, tools: &[], loaded_ctx: None, think: super::request::Think::Own, coding: false, one_slot, lc: env.cfg.get("llamacpp"), presets: env.cfg.get("qwenPresets") };
        let body = super::request::body(&ask).map_err(|e| format!("{e:?}"))?;
        let chat_model = self.model.clone();
        self.quiet = true;
        self.looking = Some("the screen".into());
        let r = self.reply(&body, false);
        self.quiet = false;
        self.looking = None;
        self.model = chat_model;
        match r {
            Ok(v) => Ok(v["content"].as_str().unwrap_or("").to_string()),
            Err(e) => Err(format!("{e:?}")),
        }
    }

    fn tool_now(&mut self, call: &Value) -> Built<Ran> {
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        let Some(env) = self.env.clone() else { return unsupported("a tool with no settings") };
        if self.desk.inner.only_tools.lock().unwrap().as_ref().is_some_and(|o| !o.contains(&name)) {
            return Ok(Ran { text: format!("Error: the {name} tool isn't available here."), ok: Some(false), ..Default::default() });
        }
        // A guest chat keeps nothing.
        if GUEST_BLOCKED.contains(&name.as_str()) && crate::chats::is_guest_id(&self.session) {
            return Ok(Ran { text: GUEST_NO_MEMORY.into(), ok: None, hinted: true, ..Default::default() });
        }
        let mut summary = run_tools::summary(&name, &args)?;
        let who = super::who(&env.cfg);
        // Item 200: a tool that failed five times in a row in this job isn't run again (before its line in the chat).
        if self.strikes.blocked(&name) {
            return Ok(Ran { text: guards::struck_out(&name, &who, &self.strikes.last_error(&name)), ok: None, hinted: true, ..Default::default() });
        }
        // The same step already went unanswered in this job: no second wait for it.
        if self.is_left(&together::step_key(&name, &args)) {
            return Ok(Ran { text: self.leave_step(together::step_key(&name, &args), "", &who), ok: None, hinted: true, action: Some(guards::Action::new(&name, &args, true, "declined")), ..Default::default() });
        }
        // Jobs, Reuse look-ups (job-helps.js cachedLook): the same search or page within the hour is the saved answer.
        let look_kept = matches!(name.as_str(), "web_search" | "fetch_page") && super::job_helps::on(&env.cfg, "lookupCache");
        let look_hit = if look_kept { self.desk.inner.look_cache.lock().unwrap().get(&name, &args, (self.now)()) } else { None };
        if let Some((_, at)) = &look_hit {
            summary = format!("{summary} (from {})", super::job_helps::ago((self.now)() - at));
        }
        self.emit(json!({ "type": "tool", "name": name, "summary": summary }));
        self.desk.note_step(&self.job, &summary);
        // Quick brain sees the job: the step goes in the job's record (still going), with show_plan's step count.
        let planned = if name == "show_plan" { args.get("steps").and_then(Value::as_array).map_or(0, Vec::len) } else { 0 };
        self.desk.watch_step(&self.job, &run_tools::summary(&name, &args).unwrap_or_else(|_| name.clone()), planned);
        // handoff.js: a step that changes something saves the job's record (queue.json) at once, inside the turn, so the
        // queue file is one of the turn's changes (see MAP.md).
        let changes_things = handoff::side_effect(&name) || handoff::wait_if_cut(&name);
        let declined = |me: &mut Self, text: &str| {
            me.ledger.action(&name, &args, true, "declined", (me.now)());
            if changes_things {
                me.desk.save_queue_now();
            }
            Ok(Ran { text: text.into(), ok: None, action: Some(guards::Action::new(&name, &args, true, "declined")), ..Default::default() })
        };
        // The mail lock (mail-guard.js): in a chat that holds e-mail, only the safe tools run, and the ones that change
        // something always show a card first, with the reason, whatever else is set.
        let mail_card = match self.mail_read.then(|| super::mail_safe::mail_gate(&name, run_tools::is_look(&name))).flatten() {
            Some(Err(refused)) => return Ok(Ran { text: refused, ok: None, hinted: true, ..Default::default() }),
            Some(Ok(())) => true,
            None => false,
        };
        // Organize email: every change shows its card (alwaysAsk); the sort plan is a card of its own (ownCard).
        let email_change = name == "manage_email" && args.get("action").and_then(Value::as_str) != Some("sort");
        let email_sort = name == "manage_email" && !email_change;
        // Keep order on Discord (discord-mod.js modTool): a kick, a ban or deleting a flagged message always asks.
        let keep_order = if name == "discord_mod" { self.desk.inner.keep_order.lock().unwrap().clone() } else { None };
        let mod_card = keep_order.as_ref().and_then(|k| k.card(&args));
        let mail_way = matches!(name.as_str(), "read_email" | "manage_email").then(|| self.mail(&env));
        let email_on = super::self_help::tool_on(&env.cfg, "email");
        let tidy_on = email_on && super::self_help::tool_on(&env.cfg, "emailTidy");
        // The tool's own card (its check), or the card anything that keeps something shows after outside text.
        // The Run Hand's tools ask on a card of their own too, with the exact command and folder on it (hands_run.rs).
        let run_hand = matches!(name.as_str(), "run_command" | "run_recipe");
        let files_hand = matches!(name.as_str(), "file_hands" | "undo_files" | "sort_files");
        let office_hand = matches!(name.as_str(), "convert_file" | "office_make" | "office_edit");
        let schedules_hand = matches!(name.as_str(), "schedule_job" | "change_schedule");
        let mcp_hand = name == "mcp_use";
        let browser_hand = matches!(name.as_str(), "browser_open" | "browser_act");
        let security_hand = matches!(name.as_str(), "defender_scan" | "strip_metadata");
        let apps_hand = super::apps_hand::TOOLS.contains(&name.as_str());
                // The Security Hand's cleaning plan, made by its check and done as it was shown (ctx.stripPlan).
        let mut security_plan: Option<super::security_hand::Plan> = None;
        // What the Apps Hand's check found, for its run (hands-apps.js ctx.appsOpen, appsWindow, appsTarget...).
        let mut apps_pick: Option<super::apps_hand::Picked> = None;
        // The connected app's tool mcp_use's check matched (mcp.js ctx.mcpTool).
        let mut mcp_pick: Option<String> = None;
        let cloud = name == "ask_cloud";
        let routines_way = if name == "routines" { self.desk.inner.routines.lock().unwrap().clone() } else { None };
        let maker = matches!(name.as_str(), "make_tool" | "use_my_tool" | "my_tools");
        // The Tool packs Hand: use_pack_tool asks every time (toolpacks.js alwaysAsk); the other two only read.
        let packs = matches!(name.as_str(), "pack_tools" | "use_pack_tool" | "pack_job");
        let door = self.desk.inner.door.lock().unwrap().clone();
        let api_on = super::self_help::tool_on(&env.cfg, "webApi");
        let checked = matches!(name.as_str(), "call_api" | "forget_topic") || file_tools::has_check(&name) || run_hand || files_hand || office_hand || schedules_hand || mcp_hand || security_hand || apps_hand || browser_hand || name == "routines" || maker || name == "use_pack_tool" || cloud;
        let maker_machine = if maker || packs { Some(env.machine.clone().map_or_else(|| unsupported(if maker { "the Maker Hand without the computer's details" } else { "the Tool packs Hand without the computer's details" }), Ok)?) } else { None };
        let stop_ref: &AtomicBool = self.stop;
        let mx = maker_machine.as_ref().map(|m| super::maker_hand::Mx { env: &env, m, stop: stop_ref, now: (self.now)() });
        // make_tool's checked draft, added after the OK (selftools.js ctx.toolDraft).
        let mut maker_draft: Option<super::maker_hand::Draft> = None;
        let outside_way = self.desk.inner.outside.lock().unwrap().clone();
        let fx = super::files_hand::Fx::new(&env, (self.now)(), outside_way.as_deref());
        let office_way: Arc<dyn super::office_hand::OfficeRun> = self.desk.inner.office.lock().unwrap().clone().unwrap_or_else(|| Arc::new(super::office_hand::Real));
        let ox = super::office_hand::Ox::new(&env, (self.now)(), office_way, self.stop);
        // The Files Hand's plan, made by its check and done as it was shown (hands.js ctx.handsPlan).
        let mut hands_plan: Option<super::files_hand::Plan> = None;
        // The Office Hand's plan, the same way (hands-office.js ctx.officePlan, officeMake, officeEdit).
        let mut office_plan: Option<super::office_hand::Plan> = None;
        let after_outside = self.outside_read;
        let mut extra = Value::Null;
        if checked || email_change || mod_card.is_some() || (mail_card && !email_sort) || (after_outside && KEEPS_FOR_LATER.contains(&name.as_str())) {
            let found = if email_change {
                super::mail_manage::check(mail_way.as_ref().unwrap(), &args, tidy_on).map(|t| t.map(|text| file_tools::Need { text, diff: None }))
            } else if let Some(text) = &mod_card {
                Ok(Some(file_tools::Need { text: text.clone(), diff: None }))
            } else if !checked {
                Ok(None)
            } else if mcp_hand {
                super::mcp_hand::check(&env, &args, self.stop)?.map(|c| {
                    mcp_pick = Some(c.tool);
                    extra = c.extra;
                    Some(file_tools::Need { text: c.text, diff: None })
                })
            } else if security_hand {
                let ways = super::security_hand::Ways { sys: &super::security_system::Real, net: &super::security_web::Real, stop: self.stop, now: (self.now)(), status: &|_| {} };
                super::security_hand::check(&env, ox.as_ref().map_err(|e| e.clone())?, &ways, &name, &args).map(|(p, text, x)| {
                    security_plan = p;
                    extra = x;
                    Some(file_tools::Need { text, diff: None })
                })
            } else if apps_hand {
                let turn_text = self.desk.inner.st.lock().unwrap().queue.iter().find(|j| j.id == self.job).map(|j| j.text.clone()).unwrap_or_default();
                let r = super::apps_hand::check(&env, &name, &args, self.stop, &self.job, &turn_text, (self.now)())?.map(|c| {
                    apps_pick = Some(c.picked);
                    extra = c.extra;
                    Some(file_tools::Need { text: c.text, diff: None })
                });
                self.apps_took_back();
                r
            } else if browser_hand {
                super::browser_hand::check(&env, &name, &args, self.stop, (self.now)())?.map(|c| {
                    extra = c.extra;
                    Some(file_tools::Need { text: c.text, diff: None })
                })
            } else if schedules_hand {
                super::schedules_hand::check(&env, &name, &args, (self.now)()).map(|t| t.map(|text| file_tools::Need { text, diff: None }))
            } else if name == "call_api" {
                Ok(super::api_call::check(&env, &args, api_on).map(|text| file_tools::Need { text, diff: None }))
            } else if name == "forget_topic" {
                super::forget_topic::check(door.as_deref(), &args).map(|t| t.map(|text| file_tools::Need { text, diff: None }))
            } else if cloud {
                super::cloud_helpers::check(&super::cloud_helpers::helpers(&env), &args).map(|text| Some(file_tools::Need { text, diff: None }))
            } else if name == "make_tool" {
                match super::maker_hand::make_check(mx.as_ref().expect("maker"), &args, self)? {
                    Ok((d, text, x)) => {
                        maker_draft = Some(d);
                        extra = x;
                        Ok(Some(file_tools::Need { text, diff: None }))
                    }
                    Err(e) => Err(e),
                }
            } else if name == "use_my_tool" {
                super::maker_hand::use_check(&env, &args).map(|c| {
                    c.map(|(text, x)| {
                        extra = x;
                        file_tools::Need { text, diff: None }
                    })
                })
            } else if name == "use_pack_tool" {
                super::packs_hand::use_check(&env, maker_machine.as_ref().expect("packs"), &args).map(|(text, x)| {
                    extra = x;
                    Some(file_tools::Need { text, diff: None })
                })
            } else if name == "my_tools" {
                super::maker_hand::mine_check(&env, &args).map(|c| c.map(|text| file_tools::Need { text, diff: None }))
            } else if name == "routines" {
                super::routines_hand::check(routines_way.as_deref(), &env, &args)?.map(|c| c.map(|text| file_tools::Need { text, diff: None }))
            } else {
                step_check(&env, &fx, &ox, &name, &args, &mut hands_plan, &mut office_plan)?.map(|c| {
                    c.map(|(n, x)| {
                        extra = x;
                        n
                    })
                })
            };
            let mut need = match found {
                Ok(n) => n,
                // A check that refuses throws in Node: the call ends there, with no step in "How I got here" and
                // nothing saved, so the turn isn't marked changed.
                Err(why) => {
                    let mut text = format!("Error: {why}");
                    if super::files_hand::folder_refused(&why) {
                        text.push_str(&self.offer_folder(&env, &args));
                    }
                    return Ok(Ran { text, ok: Some(false), ..Default::default() });
                }
            };
            if after_outside {
                need = match need {
                    Some(n) => Some(file_tools::Need { text: format!("{}{OUTSIDE_CARD_NOTE}", n.text), diff: n.diff }),
                    None if KEEPS_FOR_LATER.contains(&name.as_str()) => Some(file_tools::Need { text: format!("{summary}{OUTSIDE_CARD_NOTE}"), diff: None }),
                    None => None,
                };
            }
            if mail_card {
                need = Some(match need {
                    Some(n) => file_tools::Need { text: format!("{}{}", n.text, super::mail_safe::MAIL_CARD_NOTE), diff: n.diff },
                    None => file_tools::Need { text: format!("{summary}{}", super::mail_safe::MAIL_CARD_NOTE), diff: None },
                });
            }
            // A card nothing skips: mail changes, anything in a chat that holds e-mail, and a web service call that sends
            // or changes something (it can cost money).
            let always = mail_card || email_change || name == "call_api" || mod_card.is_some();
            let group: Option<String> = match name.as_str() {
                "schedule_job" | "change_schedule" => Some("schedules".to_string()),
                "mcp_use" => super::mcp_hand::approval_group(&env.cfg, &args),
                "defender_scan" | "strip_metadata" => Some("security".to_string()),
                "call_api" => Some("call_api".to_string()),
                n if apps_hand => Some(super::apps_hand::approval_group(n, &args)),
                "browser_open" | "browser_act" => Some(super::browser_hand::approval_group(&name, &args)),
                "use_my_tool" => Some(super::maker_hand::use_group(&args)),
                "use_pack_tool" => super::packs_hand::use_group(&env, maker_machine.as_ref().expect("packs"), &args),
                _ => group_of(&name, &args),
            };
            // Skip approvals: the tool's own check still refuses what it must (above), but nothing asks.
            // Node says so on the events (brain-tool-runs.js: auto-approved, with the command and the rows that go).
            // A cloud helper costs money and sends the text out: its card shows even then (Bob's alwaysAsk), as
            // use_pack_tool's does.
            if free_on(&env.cfg) && name != "use_pack_tool" && !cloud && !always {
                if let Some(n) = need.take() {
                    let rows = extra.get("plan").and_then(Value::as_array).map_or(Value::Null, |p| json!(p.iter().filter(|r| !js::truthy(r.get("blocked"))).count()));
                    self.emit(json!({ "type": "auto-approved", "text": n.text, "command": extra.get("command").cloned().unwrap_or(json!("")), "rows": rows }));
                }
            }
            // Item 12: this exact command in this folder was allowed for today on an earlier card.
            let today_key = extra.get("command").filter(|c| js::truthy(Some(c))).map(|c| format!("{}\n{}", js::string(extra.get("cwd")), js::string(Some(c))));
            let today_on = today_on(&env.cfg);
            let today_now = !after_outside && today_on && today_key.as_ref().is_some_and(|k| self.desk.inner.today_ok.lock().unwrap().get(k).is_some_and(|until| *until > (self.now)()));
            if today_now {
                if let Some(n) = need.take() {
                    self.emit(json!({ "type": "allowed-earlier", "text": format!("{} (allowed here for today)", n.text) }));
                }
            }
            if let Some(need) = need {
                let all = group.as_deref().is_some_and(|g| self.answers.all.iter().any(|a| a == g)) && !after_outside && !mail_card;
                if !all {
                    let earlier = if self.answers.any() && !mail_card { self.answers.take(&name, &args, &need, &extra) } else { None };
                    match earlier {
                        Some(together::Earlier::No) => return declined(self, "The user said no to this on the card. Do not try again; say it is fine and ask what to do instead."),
                        Some(together::Earlier::Ok(rows)) => {
                            self.emit(json!({ "type": "allowed-earlier", "text": need.text }));
                            if extra.get("plan").is_some_and(Value::is_array) {
                                *self.rows.borrow_mut() = rows;
                            }
                        }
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
                            for (k, v) in extra.as_object().cloned().unwrap_or_default() {
                                let cwd = k == "cwd";
                                card[k] = v;
                                // brain-asking.js: a command card offers "Allow this here for today" when that is on.
                                if cwd && today_on {
                                    card["today"] = json!(true);
                                }
                            }
                            let answer = self.card(card)?;
                            if self.timed_out.take() {
                                let said = self.leave_step(together::step_key(&name, &args), &need.text, &who);
                                return declined(self, &said).map(|r| Ran { hinted: true, ..r });
                            }
                            if !answer.allowed() {
                                return declined(self, SAID_NO);
                            }
                            if let (Answer::All, Some(g)) = (answer, group) {
                                self.answers.all.push(g);
                            }
                            if let (Answer::Today, Some(k)) = (answer, today_key) {
                                let off = env.machine.as_ref().map_or(0, |m| (m.local_offset)((self.now)()));
                                self.desk.inner.today_ok.lock().unwrap().insert(k, end_of_day((self.now)(), off));
                            }
                        }
                    }
                }
            }
        }
        let started = Instant::now();
        // 1.5.38: so a restart (or Resume after a pause) knows this step was cut off.
        self.ledger.begin(&name, &args, (self.now)());
        if changes_things {
            self.desk.save_queue_now();
        }
        let today = env.day((self.now)())?;
        let before = if name == "edit_file" { file_tools::file_before(&args) } else { None };
        // Jobs, the job receipt: what a file held, for its Undo.
        let receipt_before = super::job_helps::receipt_before(&env.cfg, &env.home_dir, &name, &args);
        // The tool's own events (make_chart's diagram), caught to be kept with the answer and then sent on.
        let caught = std::cell::RefCell::new(Vec::<Value>::new());
        let catch = |ev: Value| caught.borrow_mut().push(ev);
        let notes_project = self.desk.inner.notes_project.lock().unwrap().clone();
        let ctx = run_tools::Ctx { env: &env, today, now: (self.now)(), web: None, emit: Some(&catch), notes_project, session: self.session.clone(), trail: Some(&self.trail) };
        // Bob PR 489 (Milestone 10): the same read of a file that hasn't changed since answers a short note. Lightsmith
        // keys it on everything that picks the piece (line, part, find), where Bob's key left part and find out and so
        // answered the note for the next part of the same file.
        let read_key = (name == "read_file").then(|| read_key(&env, &args)).flatten();
        let read_again = read_key.as_ref().is_some_and(|(k, t)| self.reads.get(k) == Some(t));
        let ran = match name.as_str() {
            "read_file" if read_again => Ok(READ_AGAIN.to_string()),
            "ask_user" => self.ask_user(&args, &who),
            "discord_mod" if keep_order.is_some() => Ok(keep_order.as_ref().expect("keep order").run(&args).replace("{{USER}}", &who)),
            super::walk::TOOL => self.walk_me_through(&args, &who),
            "ask_together" => self.ask_together(&env, &args)?,
            "show_plan" => Ok(self.show_plan_tool(&env, &args)?),
            "show_made" => {
                let (text, items) = file_tools::show_made(&env, &args, (self.now)())?;
                if !items.is_empty() {
                    self.made(items, true);
                }
                Ok(text)
            }
            "offer_setup" => self.offer_setup(&env, &args)?,
            "save_howto" => Ok(self.save_howto(&args)),
            "pick_session" => Ok(self.pick_session(&env, &args)),
            "my_howtos" => Ok(super::howtos::list_text(&env.home.data_dir, (self.now)())),
            "make_3d_part" => self.make_3d_part(&env, &args, &who)?,
            "make_3d_model" => self.make_3d_model(&env, &args, &who)?,
            "spending_sheet" => {
                let locked = self.desk.inner.locked.lock().unwrap().clone();
                let bx = locked.map(|f| f()).unwrap_or_else(|| Arc::new(crate::secret_box::LockedBox::closed("", false)));
                super::receipts::run(&env, &args, (self.now)() as f64, &bx)?
            }
            "ask_cloud" => self.ask_cloud(&env, &args),
            "ask_head" => self.ask_head(&env, &args),
            "hire_brain" => Ok(self.hire_brain(&env, &args)),
            "run_command" => self.held_run(|stop| super::hands_run::run(&env, &args, &|ev| self.emit(ev), stop))?,
            "file_hands" => {
                let fx = fx.as_ref().map_err(|e| e.clone())?;
                let plan = match hands_plan.take() {
                    Some(p) => Ok(p),
                    None => super::files_hand::plan(fx, &args)?,
                };
                let picked = self.rows.borrow_mut().take();
                let mut made = Vec::new();
                let r = plan.and_then(|p| super::files_hand::run(fx, &p, picked.as_deref(), &|ev| self.emit(ev), &mut made));
                self.made_now = made;
                r
            }
            "sort_files" => {
                let fx = fx.as_ref().map_err(|e| e.clone())?;
                let kept = hands_plan.take().map(|p| (p, SORT_FOUND.lock().unwrap().take().unwrap_or_default()));
                let planned = match kept {
                    Some(k) => Ok(k),
                    None => super::files_hand::hand_off(&env, "sort").and_then(|_| super::sort_hand::plan_sort(fx, &args)),
                };
                let picked = self.rows.borrow_mut().take();
                planned.and_then(|(p, x)| super::sort_hand::run(fx, &p, &x, picked.as_deref(), &|ev| self.emit(ev)))
            }
            "undo_files" => super::files_hand::undo_run(fx.as_ref().map_err(|e| e.clone())?, &args),
            "convert_file" | "office_make" | "office_edit" | "office_read" => {
                let ox = ox.as_ref().map_err(|e| e.clone())?;
                let mut made = Vec::new();
                let r = match name.as_str() {
                    "office_read" => super::office_hand::run_read(ox, &args),
                    n => {
                        let plan = match office_plan.take() {
                            Some(p) => Ok(p),
                            None => match n {
                                "convert_file" => super::office_hand::plan_convert(ox, &args),
                                "office_make" => super::office_hand::plan_make(ox, &args),
                                _ => super::office_hand::plan_edit(ox, &args),
                            },
                        };
                        let picked = self.rows.borrow_mut().take();
                        plan.and_then(|p| match n {
                            "convert_file" => super::office_hand::run_convert(ox, &p, &args, picked.as_deref(), &mut made),
                            "office_make" => super::office_hand::run_make(ox, &p, &mut made),
                            _ => super::office_hand::run_edit(ox, &p, &mut made),
                        })
                    }
                };
                self.made_now = made;
                r
            }
            "run_recipe" => self.held_run(|stop| super::hands_run::recipe_run(&env, &args, &|ev| self.emit(ev), stop))?,
            "read_email" => super::mail_read::run(mail_way.as_ref().unwrap(), &args, email_on),
            "manage_email" if email_sort => {
                if !tidy_on {
                    Ok(super::mail_manage::OFF.to_string())
                } else {
                    let m = mail_way.as_ref().unwrap();
                    super::mail_manage::sort_plan(m, &args, &who, &mut |card| {
                        let answer = self.card_as(card, true, None).map_err(|e| e.0)?;
                        Ok(super::mail_manage::SortAnswer { allow: answer.allowed(), note: self.said.borrow().clone(), picked: self.rows.borrow_mut().take() })
                    })
                }
            }
            "manage_email" => super::mail_manage::run(mail_way.as_ref().unwrap(), &args, tidy_on),
            "read_calendar" => self.calendar(&env, &args)?,
            n if super::schedules_hand::TOOLS.contains(&n) => super::schedules_hand::run(&env, n, &args, (self.now)()),
            n if super::mcp_hand::TOOLS.contains(&n) => super::mcp_hand::run(&env, n, &args, self.stop, mcp_pick.take(), (self.now)())?.map(|(text, saved)| {
                self.made_now = saved;
                text
            }),
            n if super::security_hand::TOOLS.contains(&n) => {
                let ox = ox.as_ref().map_err(|e| e.clone())?;
                let status = |t: &str| self.emit(json!({ "type": "status", "text": t }));
                let ways = super::security_hand::Ways { sys: &super::security_system::Real, net: &super::security_web::Real, stop: self.stop, now: (self.now)(), status: &status };
                let picked = self.rows.borrow_mut().take();
                let mut made = Vec::new();
                let r = super::security_hand::run(&env, ox, &ways, n, &args, security_plan.take(), picked.as_deref(), &mut made);
                self.made_now = made;
                r
            }
            n if apps_hand => {
                let streak = self.answers.all.contains(&super::apps_hand::approval_group("app_act", &args));
                let (stop, job, now) = (self.stop, self.job.clone(), (self.now)());
                let r = {
                    let me = std::cell::RefCell::new(&mut *self);
                    let look = |q: &str, b: &str| me.borrow_mut().eyes_look(q, b);
                    super::apps_hand::run(&env, n, &args, stop, &job, apps_pick.take(), streak, now, Some(&look))?
                };
                let r = r.map(|(text, events)| {
                    for ev in events {
                        self.emit(ev);
                    }
                    text
                });
                self.apps_took_back();
                r
            }
            // The Browser Hand: a picture of the page goes out as the chat's image event (caught like the others).
            n if super::browser_hand::TOOLS.contains(&n) => {
                let (stop, now) = (self.stop, (self.now)());
                let me = std::cell::RefCell::new(&mut *self);
                let look = |q: &str, b: &str| me.borrow_mut().eyes_look(q, b);
                super::browser_hand::run(&env, n, &args, stop, now, &catch, Some(&look))?
            }
            "call_api" => self.call_api(&env, &args, api_on),
            "forget_topic" => super::forget_topic::run(door.as_deref(), &env, &args),
            "git_look" => super::code_look::git_tool(&env, outside_way.as_deref().unwrap_or(&crate::outside::Real), &args)?,
            "make_diagram" => super::diagram::run(&env, &args, (self.now)(), &self.turn_text, Some(&catch))?,
            "run_in_sandbox" => super::sandbox_tool::run(&env, &args, self.stop),
            "tool_record" => Ok(super::tool_record::run(&env.cfg, &env.home.data_dir, env.machine.as_ref(), &args, &self.job)),
            "read_picture_text" => {
                let on = super::self_help::tool_on(&env.cfg, "pictureText");
                self.with_cut(|cut| super::picture_text::run(door.as_deref(), &env, &args, on, &|ev| self.emit(ev), cut))?
            }
            "meeting_notes" => {
                let on = super::self_help::tool_on(&env.cfg, "meetingNotes");
                let outside = outside_way.as_deref().unwrap_or(&crate::outside::Real);
                let r = self.with_cut(|cut| {
                    let ways = super::meeting::Ways { door: door.as_deref(), outside, emit: &|ev| self.emit(ev), cut, now: (self.now)() };
                    super::meeting::run(&ways, &env, &args, on)
                })?;
                r.map(|(text, file)| {
                    self.made_now = file.into_iter().collect();
                    text
                })
            }
            "routines" => super::routines_hand::run(routines_way.as_deref(), &env, &args),
            "make_tool" => {
                let fetch: Arc<dyn crate::outside::Fetch> = self.desk.inner.web.lock().unwrap().as_ref().map(|w| w.0.clone()).unwrap_or_else(|| Arc::new(crate::outside::Curl));
                let mut caught = Vec::new();
                let r = super::maker_hand::make_run(mx.as_ref().expect("maker"), maker_draft.take(), fetch.as_ref(), outside_way.as_deref(), &mut |ev| caught.push(ev));
                for ev in caught {
                    self.emit(ev);
                }
                r
            }
            "use_my_tool" => super::maker_hand::use_run(mx.as_ref().expect("maker"), &args),
            "my_tools" => super::maker_hand::mine_run(mx.as_ref().expect("maker"), &args),
            "pack_tools" => super::packs_hand::tools_run(&env, &args),
            "use_pack_tool" => super::packs_hand::use_run(&env, maker_machine.as_ref().expect("packs"), self.stop, (self.now)(), &args),
            "pack_job" => super::packs_hand::job_run(&env, &args),
            n if super::making::MAKE_TOOLS.contains(&n) || n == "workshop_run" => self.make(&env, n, &args, outside_way.clone())?,
            "save_as" => self.save_as(&env, &args)?,
            "use_tools" => Ok(super::tools::use_tools(&env, args.get("group"), &self.loaded)?),
            "web_search" | "fetch_page" => match &look_hit {
                Some((text, at)) => Ok(format!("(From the same look-up {}.)\n{text}", super::job_helps::ago((self.now)() - at))),
                None => self.look_up(&env, &name, &args)?,
            },
            "watch_page" => self.web(&env, &name, &args)?,
            // Lightsmith's Lab tools, only offered with "Lab tools in chat" on; a call to one that isn't offered is
            // refused, as the model may name a tool it saw in lessons.
            n if super::lab_tools::is_lab_tool(n) => {
                let door = self.desk.inner.lab.lock().unwrap().clone();
                match door {
                    _ if !super::is_true(&env.cfg, "/labChat") => Err("The Lab tools are off. The owner turns them on in Settings, Lab tools in chat.".to_string()),
                    Some(d) => super::lab_tools::run(d.as_ref(), n, &args),
                    None => Err("The Lab isn't reachable from this chat.".to_string()),
                }
            }
            _ => run_tools::run(&ctx, &name, &args)?,
        };
        // Per-project memories (brain-chats.js noteWhereWorking): a tool that worked on a file in one project's folder
        // makes that the chat's project, so its memory bank comes back on the next message.
        if super::recall::where_on(&env.cfg) && !self.session.is_empty() {
            let p = super::recall::project_of_call(&env.cfg, &args);
            if !p.is_empty() {
                self.desk.inner.mem_project.lock().unwrap().insert(self.session.clone(), p);
            }
        }
        for ev in caught.take() {
            self.media_event(ev, &name);
        }
        let mut text = match ran {
            Ok(t) => t,
            // Nov 18: a path outside the ticked folders puts the Add it card under the chat.
            Err(m) if super::files_hand::folder_refused(&m) => format!("Error: {m}{}", self.offer_folder(&env, &args)),
            Err(m) => format!("Error: {m}"),
        };
        if self.timed_out.take() {
            text = self.leave_step(together::step_key(&name, &args), &summary, &who);
        }
        // verify.js afterTool: a saved file is read back.
        let (ok_checked, replaced) = file_tools::after_tool(&name, &args, &text, before.as_ref())?;
        if let Some(t) = replaced {
            text = t;
        }
        let ok = ok_checked && !text.starts_with("Error:");
        if let (Some((k, t)), true, false) = (read_key, ok, read_again) {
            self.reads.insert(k, t);
        }
        if super::mail_safe::holds_mail(&text) {
            self.mail_read = true;
        }
        let declined_now = text.starts_with("The user said no ") || text.starts_with("The user said no.") || text.starts_with("Not done: nobody answered the card");
        // Items 186-188: the turn's results in full, for the answer's checks.
        let seen = (!text.starts_with("Error:")).then(|| js::slice(&text, 100_000));
        // brain-tool-runs.js: outside text is marked unless the loop helpers are off (plainLoop).
        if run_tools::is_outside(&name) && !text.starts_with("Error:") && !super::loop_help::plain(&env.cfg) {
            // A kept look-up holds its marks already (job-helps.js keepLook keeps the marked text).
            if look_hit.is_none() {
                text = run_tools::mark_outside(&name, &text);
            }
            self.outside_read = true;
        }
        // Pages read before come back inside their marks, in an answer that is otherwise the library's.
        if name == "lookup" && text.contains(run_tools::OUTSIDE_START) {
            self.outside_read = true;
        }
        if look_kept && look_hit.is_none() && ok {
            self.desk.inner.look_cache.lock().unwrap().put(&name, &args, &text, (self.now)());
        }
        super::job_helps::receipt_after(&env.cfg, &env.home.data_dir, &name, &args, &summary, &text, receipt_before.as_ref(), &mut self.receipt, (self.now)(), &new_uuid);
        let action = guards::Action::new(&name, &args, ok || declined_now, &text);
        self.ledger.action(&name, &args, ok || declined_now, &text, (self.now)());
        super::tool_learn::record_call(&env.cfg, &env.home.data_dir, &name, &args, &text, &mut self.tool_fails, (self.now)());
        if super::howtos::on(&env.cfg) {
            if let Some(st) = super::howtos::trail_step(&name, &summary, &text) {
                self.howto_trail.push(st);
            }
        }
        if changes_things {
            self.desk.save_queue_now();
        }
        let mut hinted = false;
        if !declined_now && (ok || !guards::bad_address(&text)) && self.strikes.record(&name, ok, &text) == guards::STRIKES {
            text.push_str(&guards::strike_note(&name, &who));
            hinted = true;
        }
        let ms = started.elapsed().as_millis() as u64;
        // traceStep's brain: the model on the status line (brain.state.model), none before any brain was loaded.
        let mut step = json!({ "tool": name, "what": js::slice(&summary, 160), "ok": ok, "ms": ms, "chars": js::len16(&text) });
        let shown = self.desk.inner.status.lock().unwrap()["model"].as_str().unwrap_or("").to_string();
        if !shown.is_empty() {
            step["brain"] = json!(js::slice(&brain_label(self.cfg_now(), &shown), 80));
        }
        // A kept look-up is no step in "How I got here" (Node's traceStep is in runToolNow, which it skips).
        if look_hit.is_none() {
            self.trace.push(step);
        }
        // Files the tool saved: on the Made by Bob list, and a card in the chat.
        let mut paths = std::mem::take(&mut self.made_now);
        if ok {
            let mut items = Vec::new();
            for p in file_tools::made_paths(&name, &text) {
                if !paths.contains(&p) {
                    paths.push(p);
                }
            }
            paths.truncate(6);
            for p in paths {
                if let Some(it) = file_tools::made_add(&env, &p, &name, &self.session, (self.now)())? {
                    items.push(it);
                }
            }
            if !items.is_empty() {
                self.made(items, false);
            }
        }
        // A kept look-up's result carries no ok, as Node's cachedLook answer has none.
        // ask_cloud's answer was shown already and ends the turn (endsTurn), unless it failed (thrown in Node).
        let ends_turn = cloud && ok;
        Ok(Ran { text, ok: look_hit.is_none().then_some(ok), hinted, whole: false, action: Some(action), seen, ends_turn })
    }

    /// tools.js ask_cloud run: the job goes to the helper, its answer into the chat under a line naming it.
    /// One request to a chat head (chat_heads.rs `send`), and the window hears its new cost.
    fn head_send(&self, fetch: &dyn crate::outside::Fetch, h: &crate::chat_heads::Head, body: &Value, on: &mut dyn FnMut(&str), on_think: &mut dyn FnMut(&str)) -> Result<stream::Streamed, Fail> {
        let Some(env) = self.env.as_ref() else { return Err(Fail::Server("The settings weren't read for this job.".into())) };
        let Some(m) = env.machine.as_ref() else { return Err(Fail::Server("This computer's details weren't read for this job.".into())) };
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        let w = crate::chat_heads::Way { cfg: &env.cfg, m, fetch, key: &|k| key(k), now: (self.now)(), job: &self.job };
        let got = crate::chat_heads::send(&w, h, body, self.stop, on, on_think);
        self.desk.broadcast(json!({ "type": "chat-heads" }));
        got
    }

    /// head-talk.js askHead: another head's answer, also kept in that head's own chat.
    fn ask_head(&mut self, env: &Env, args: &Value) -> Result<String, String> {
        let Some((fetch, _)) = self.desk.inner.web.lock().unwrap().clone() else { return Err("this copy of the app has no connection to the internet set up.".into()) };
        let Some(m) = env.machine.as_ref() else { return Err("This computer's details weren't read for this job.".into()) };
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        let w = crate::chat_heads::Way { cfg: &env.cfg, m, fetch: fetch.as_ref(), key: &|k| key(k), now: (self.now)(), job: &self.job };
        let got = crate::chat_heads::ask(&w, args, self.stop, &|h| self.emit(json!({ "type": "announce", "text": format!("Asking {}...", h.name) })));
        self.desk.broadcast(json!({ "type": "chat-heads" }));
        let (h, q, said, whole) = got?;
        let (from, at) = (crate::chat_heads::asker(&env.cfg), (self.now)());
        let session = h.session();
        let file = self.desk.file_of(&session);
        // The other chat is only written to while no job runs in it: one job runs at a time, and this is it.
        let mut msgs: Vec<Value> = match std::fs::read(&file) {
            Err(_) => Vec::new(),
            Ok(b) => match crate::vault::unseal_any(&b).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()) {
                Some(m) => m,
                None => return Ok(said),
            },
        };
        msgs.push(json!({ "role": "user", "content": format!("[{from} asks] {q}"), "text": format!("{from} asks: {q}"), "at": at, "id": new_msg_id() }));
        msgs.push(json!({ "role": "assistant", "content": whole, "at": at, "id": new_msg_id() }));
        self.desk.save(&file, &mut msgs, &chats::Fit { keep: chats::history_keep(crate::chat_heads::CTX as i64), ctx: crate::chat_heads::CTX as usize }, 0, &session);
        self.desk.broadcast(json!({ "type": "head-talk", "sessionId": session, "from": from, "to": h.name }));
        Ok(said)
    }

    fn ask_cloud(&mut self, env: &Env, args: &Value) -> Result<String, String> {
        let Some(c) = super::cloud_helpers::pick(&super::cloud_helpers::helpers(env), args) else { return Err("That cloud helper isn't switched on.".into()) };
        let Some((fetch, _)) = self.desk.inner.web.lock().unwrap().clone() else { return Err("this copy of the app has no connection to the internet set up.".into()) };
        let key = self.desk.inner.web_keys.lock().unwrap().clone().unwrap_or_else(super::web::no_keys);
        let task = match args.get("task") {
            Some(Value::String(s)) => s.clone(),
            None | Some(Value::Null) => "undefined".into(),
            Some(v) => v.to_string(),
        };
        let a = super::cloud_helpers::ask(fetch.as_ref(), &c, &task, &key(&c.key), self.stop)?;
        self.emit(json!({ "type": "token", "text": super::cloud_helpers::shown(&c, &a) }));
        Ok(a.text)
    }
}


/// speed-log.js: one more reply in the Speed history (speed-log.json in the data folder), only when Speed history is
/// on. Each local request that wrote at a measured speed counts once; cloud brains are left out (their speed is the
/// service's, not this computer's).
fn keep_speed_history(cfg: &Value, speeds: &[super::speed::Request], now_ms: i64) {
    if cfg["speedLog"] != true {
        return;
    }
    let Some(dir) = cfg["dataDir"].as_str().filter(|d| !d.is_empty()) else { return };
    let path = std::path::Path::new(dir).join("speed-log.json");
    let day = |ms: i64| crate::lab_play::day(ms as f64);
    let (today, oldest) = (day(now_ms), day(now_ms - super::speed::KEEP_DAYS * 86_400_000));
    let mut rows = match crate::js::read_json_strict(&path) {
        Some(Value::Array(rows)) => rows,
        _ => vec![],
    };
    for r in speeds.iter().filter(|r| r.reported() && !crate::cloud_brains::is_cloud(&r.model) && !crate::serverless::is_serverless(&r.model)) {
        let mut t = super::speed::Total::default();
        t.add(r);
        rows = super::speed::log_row(rows, &today, &r.model, "", t.write_tps().unwrap_or(f64::NAN), &oldest);
    }
    let _ = std::fs::write(&path, serde_json::to_string(&rows).unwrap_or_default());
}



/// The line a message gets once when it waits because no brain loads while gaming (sessions.js GAMING_PAUSED_LINE).
pub(crate) const GAMING_PAUSED_LINE: &str = "Paused while you game: no brain loads until you switch the session back. This message is answered then.";

/// What a job waiting for Gaming to end says on Tasks (sessions.js GAMING_TAG and GAMING_HINT).
const GAMING_TAG: &str = "Waiting: Gaming is on";
const GAMING_HINT: &str = "Switch the session to Normal to run it now.";
/// What a reply cut off for a game says (brain-loading.js parkJob).
const ASIDE_LINE: &str = "Put aside for Gaming. It waits in Tasks and carries on when Gaming ends.";

/// A web tool's text with what was read before under it: two quotes, one after the other, since a quote inside a quote
/// would end the outer one early. The web's own part goes unmarked when outside text is (plainLoop).
fn beside(name: &str, web: &str, kept: &str, cfg: &Value) -> String {
    if kept.is_empty() || super::loop_help::plain(cfg) { format!("{web}{kept}") } else { format!("{}{kept}", run_tools::mark_outside(name, web)) }
}

/// A job put aside for a game waits while Gaming is on or locked.
fn held_for_gaming(cfg: &Value) -> bool {
    gaming(cfg) || cfg.get("gamingLock") == Some(&Value::Bool(true))
}

pub(crate) fn gaming(cfg: &Value) -> bool {
    crate::status::current_session(cfg)["id"] == "light"
}

/// sessions.js noGamingBrain: the Gaming slot was taken off by hand ('').
pub(crate) fn no_gaming_brain(cfg: &Value) -> bool {
    crate::status::session_brains(cfg)["gaming"].as_str().unwrap_or("").is_empty()
}

/// sessions.js waitsForGaming: pictures, video, music and Medium effort and up wait while Gaming is on; with no Gaming
/// brain, everything does.
pub(crate) fn waits_for_gaming(cfg: &Value, kind: &str, effort: &str) -> bool {
    if !gaming(cfg) {
        return false;
    }
    no_gaming_brain(cfg) || ["picture", "video", "music"].contains(&kind) || (!effort.is_empty() && effort != "low")
}

/// retry.js engineFailKind: what an engine error means for asking again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailKind {
    /// 503, 429 or still loading: there but not ready, asked again without a reload.
    Busy,
    /// Out of memory: loaded again from fresh.
    Memory,
    /// The connection dropped: loaded again.
    Dropped,
    /// The engine's reading of the chat is out of step: started fresh.
    State,
}

pub(crate) fn fail_kind(why: &str) -> Option<FailKind> {
    use std::sync::LazyLock;
    static BUSY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(?:503|429)\b|service unavailable|too many requests|server (?:is )?busy|no (?:free |available )?slots? (?:is )?(?:available|free)|slot unavailable|loading model|model is (?:still )?loading|still loading").unwrap());
    static MEMORY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)out of memory|\bOOM\b|failed to allocate|cudaMalloc|ErrorOutOfDeviceMemory|OutOfDeviceMemory|insufficient memory|not enough memory|alloc(?:ation)? failed|unable to allocate").unwrap());
    static DROPPED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)ECONNRESET|ECONNREFUSED|EPIPE|socket hang up|fetch failed|terminated|other side closed|stopped mid-answer|UND_ERR_SOCKET|connection (?:was )?(?:reset|closed|lost)").unwrap());
    static STATE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)invalid input batch|compute error").unwrap());
    if BUSY.is_match(why) {
        Some(FailKind::Busy)
    } else if MEMORY.is_match(why) {
        Some(FailKind::Memory)
    } else if DROPPED.is_match(why) {
        Some(FailKind::Dropped)
    } else if STATE.is_match(why) {
        Some(FailKind::State)
    } else {
        None
    }
}

/// handoff.js Gate delays: the waits before the second and third load of a brain that didn't load.
const LOAD_RETRY_MS: [u64; 2] = if cfg!(test) { [20, 50] } else { [2000, 5000] };

/// handoff.js NO_RETRY: load errors a second try won't fix.
fn no_retry(e: &str) -> bool {
    use std::sync::LazyLock;
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)can't find the model files|has no model file|Couldn't start llama-server|Stopped\.").unwrap());
    RE.is_match(e)
}

/// retry.js jitter: a wait of 80 to 120 percent of `ms`, so retries don't line up.
fn jitter_ms(ms: u64) -> u64 {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as u64);
    ms * (80 + n % 41) / 100
}

/// Waits `ms`, or less if Stop is pressed. False when stopped.
fn pause_ms(ms: u64, stop: &std::sync::atomic::AtomicBool) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    true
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

    struct FakeShop(Mutex<Vec<(String, String)>>);
    impl Downloads for FakeShop {
        fn states(&self) -> Vec<(String, String)> {
            self.0.lock().unwrap().clone()
        }
        fn name_of(&self, id: &str) -> String {
            if id == "img" { "Painter".into() } else { id.into() }
        }
    }

    /// waitForDownload and downloadReady: the job waits in line with its note while the download is on its way, and
    /// goes to Tasks as interrupted, with Node's reason, once the download failed.
    #[test]
    fn a_job_waits_for_its_download() {
        let root = std::env::temp_dir().join(format!("ls-wait-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let job = json!({ "id": "j1", "sessionId": "main", "text": "Paint a boat", "refs": [], "state": "done", "at": 1, "kind": "picture", "effort": "low", "startedAt": 2, "steps": [], "doneAt": 3 });
        std::fs::write(root.join("queue.json"), serde_json::to_string(&json!([job])).unwrap()).unwrap();
        let book = root.join("logbook.md");
        let cfg = json!({ "dataDir": root.to_string_lossy(), "logbook": book.to_string_lossy(), "timeZone": "UTC" });
        let c2 = cfg.clone();
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: c2.clone(), home: crate::Home::new(PathBuf::from("/none/config.json"), None, &c2), os: super::super::Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: super::super::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None })),
            link: Arc::new(FixedLink { port: 9, wait: Wait::default() }),
            now: Box::new(|| 1_000),
            zone: "UTC".into(),
            sessions,
        });
        let shop = Arc::new(FakeShop(Mutex::new(vec![("engine:sdcpp".into(), "downloading".into()), ("img".into(), "queued".into())])));
        desk.set_downloads(shop.clone());
        assert!(!desk.wait_for_download("nope", &["img".into()]));
        assert!(desk.wait_for_download("j1", &["engine:sdcpp".into(), "img".into()]));
        let saved = || -> Value { serde_json::from_str(&std::fs::read_to_string(root.join("queue.json")).unwrap()).unwrap() };
        let j = &saved()[0];
        assert_eq!((j["state"].clone(), j["at"].clone(), j.get("doneAt").cloned()), (json!("waiting"), json!(1000), None));
        assert_eq!(j["after"], json!({ "id": "img", "ids": ["engine:sdcpp", "img"], "name": "engine:sdcpp and Painter" }));
        assert_eq!(j["carryOn"], "[Bob note, not from the user: the engine:sdcpp and Painter the user downloaded for this are on the PC now. Do what they asked.]");
        assert!(std::fs::read_to_string(&book).unwrap().ends_with("| queue | waits for the engine:sdcpp and Painter download: a job (12 characters)\n"));
        // Still on its way: the pump leaves it waiting.
        desk.downloads_changed();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(saved()[0]["state"], "waiting");
        *shop.0.lock().unwrap() = vec![("engine:sdcpp".into(), "done".into()), ("img".into(), "failed".into())];
        desk.downloads_changed();
        let t0 = std::time::Instant::now();
        while saved()[0]["state"] != "interrupted" {
            assert!(t0.elapsed() < Duration::from_secs(10), "{}", saved());
            std::thread::sleep(Duration::from_millis(20));
        }
        let j = &saved()[0];
        assert_eq!(j["error"], "The engine:sdcpp and Painter download failed, so this didn't run. Get it again in Downloads, then press Carry on.");
        assert!(j.get("after").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Another device that lends its brain: answers as `reply` says, and records what it was sent.
    struct FakeLender {
        reply: Box<dyn Fn(&mut dyn FnMut(&str)) -> Result<Value, LentFail> + Send + Sync>,
        free: Mutex<Vec<Lent>>,
        logs: Mutex<Vec<String>>,
    }
    impl Borrow for FakeLender {
        fn pick(&self, skip: &[String], _tokens: usize) -> Option<Lent> {
            self.free.lock().unwrap().iter().find(|l| !skip.contains(&l.address)).cloned()
        }
        fn chat(&self, _lent: &Lent, messages: &[Value], _tools: &[Value], on: &mut dyn FnMut(&str), _stop: &AtomicBool) -> Result<Value, LentFail> {
            assert!(messages.iter().any(|m| m["role"] == "user"), "the chat goes along");
            (self.reply)(on)
        }
        fn too_big_for(&self, _tokens: usize) -> Vec<String> {
            Vec::new()
        }
        fn log(&self, text: &str) {
            self.logs.lock().unwrap().push(text.to_string());
        }
    }

    fn borrow_desk(root: &std::path::Path, lender: Arc<FakeLender>) -> Desk {
        let _ = std::fs::remove_dir_all(root);
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let cfg = json!({ "dataDir": root.to_string_lossy(), "timeZone": "UTC", "models": { "bob": "qwen3.6:27b" }, "share": { "borrow": { "on": true, "bobs": [{ "address": "100.64.0.2:7777" }], "when": "always" } } });
        let c2 = cfg.clone();
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: c2.clone(), home: crate::Home::new(PathBuf::from("/none/config.json"), None, &c2), os: super::super::Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: super::super::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None })),
            link: Arc::new(FixedLink { port: 9, wait: Wait::default() }),
            now: Box::new(|| 1_000),
            zone: "UTC".into(),
            sessions,
        });
        desk.set_borrow(lender);
        desk
    }

    fn run_to_done(desk: &Desk) -> Vec<Value> {
        let rx = desk.subscribe();
        let r = desk.chat(&json!({ "text": "Hi", "sessionId": "main", "effort": "low" }));
        assert!(r.status < 300, "{}", r.body);
        let mut seen = Vec::new();
        let t0 = std::time::Instant::now();
        while t0.elapsed() < Duration::from_secs(20) {
            if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
                let done = ev["type"] == "done";
                seen.push(ev);
                if done {
                    break;
                }
            }
        }
        seen
    }

    /// A link whose loads fail for one brain, counting every try.
    struct Refuses {
        model: String,
        tries: Mutex<Vec<String>>,
    }
    impl Link for Refuses {
        fn ensure(&self, model: &str, _ctx: Option<u64>, _loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
            self.tries.lock().unwrap().push(model.to_string());
            if model == self.model {
                Err("out of memory".into())
            } else {
                Ok(())
            }
        }
        fn port(&self) -> u16 {
            9
        }
        fn ctx(&self) -> u64 {
            crate::engine::args::DEFAULT_CTX
        }
        fn wait(&self) -> Wait {
            Wait::default()
        }
    }

    #[test]
    fn a_brain_that_wont_load_is_tried_three_times_then_the_main_brain_answers() {
        let root = std::env::temp_dir().join(format!("ls-load-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let book = root.join("logbook.md");
        let cfg = json!({ "dataDir": root.to_string_lossy(), "logbook": book.to_string_lossy(), "timeZone": "UTC", "session": "coding", "models": { "bob": "qwen3.6:27b" }, "sessionBrains": { "coding": "coder:30b" } });
        let link = Arc::new(Refuses { model: "coder:30b".into(), tries: Mutex::default() });
        let c2 = cfg.clone();
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: c2.clone(), home: crate::Home::new(PathBuf::from("/none/config.json"), None, &c2), os: super::super::Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: super::super::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None })),
            link: link.clone(),
            now: Box::new(|| 1_000),
            zone: "UTC".into(),
            sessions,
        });
        let seen = run_to_done(&desk);
        let tries = link.tries.lock().unwrap().clone();
        assert_eq!(tries.iter().filter(|m| *m == "coder:30b").count(), 3, "{tries:?} {seen:?}");
        assert!(tries.last().is_some_and(|m| m == "qwen3.6:27b"), "{tries:?}");
        assert!(seen.iter().any(|e| e["type"] == "announce" && e["text"].as_str().is_some_and(|t| t.contains("didn't load, so the") && t.ends_with("answers instead."))), "{seen:?}");
        let log = std::fs::read_to_string(&book).unwrap_or_default();
        assert!(log.contains("loading coder:30b again (try 2): out of memory") && log.contains("loading coder:30b again (try 3)"), "{log}");
        assert!(log.contains("coder:30b wouldn't load (out of memory); using qwen3.6:27b instead"), "{log}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_borrowed_reply_is_thought_on_the_other_device() {
        let root = std::env::temp_dir().join(format!("ls-borrow-ok-{}", std::process::id()));
        let den = Lent { address: "100.64.0.2:7777".into(), name: "Den".into(), brain: "Qwen 4B".into(), device: "computer".into() };
        let lender = Arc::new(FakeLender {
            reply: Box::new(|on| {
                on("Hello ");
                on("from the den.");
                Ok(json!({ "role": "assistant", "content": "Hello from the den." }))
            }),
            free: Mutex::new(vec![den]),
            logs: Mutex::default(),
        });
        let desk = borrow_desk(&root, lender.clone());
        let seen = run_to_done(&desk);
        let types: Vec<&str> = seen.iter().filter_map(|e| e["type"].as_str()).collect();
        assert!(seen.iter().any(|e| e["type"] == "borrow" && e["action"] == "start" && e["name"] == "Den" && e["brain"] == "Qwen 4B"), "{types:?}");
        assert!(seen.iter().any(|e| e["type"] == "token" && e["text"] == "from the den."), "{seen:?}");
        assert!(!seen.iter().any(|e| e["type"] == "error" || e["type"] == "announce" && e["text"].as_str().is_some_and(|t| t.contains("Borrow a brain"))), "{seen:?}");
        assert!(lender.logs.lock().unwrap()[0].starts_with("Den thought this reply ("), "{:?}", lender.logs.lock().unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_lender_that_drops_out_mid_answer_has_its_words_taken_back() {
        let root = std::env::temp_dir().join(format!("ls-borrow-back-{}", std::process::id()));
        let den = Lent { address: "100.64.0.2:7777".into(), name: "Den".into(), ..Lent::default() };
        let lender = Arc::new(FakeLender {
            reply: Box::new(|on| {
                on("Half an ");
                Err(LentFail { busy: false, why: "stopped mid-answer".into(), said: true })
            }),
            free: Mutex::new(vec![den]),
            logs: Mutex::default(),
        });
        let desk = borrow_desk(&root, lender.clone());
        let seen = run_to_done(&desk);
        let undo = seen.iter().position(|e| e["type"] == "token-undo" && e["chars"] == 8).expect("the half answer is taken back");
        let back = seen.iter().position(|e| e["type"] == "borrow" && e["action"] == "back" && e["partial"] == true && e["name"] == "Den").expect("and the chat is told");
        assert!(undo < back);
        assert!(lender.logs.lock().unwrap().iter().any(|l| l == "Den couldn't think this one (stopped mid-answer); thinking it here"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_busy_lender_passes_the_reply_to_the_next_one() {
        let root = std::env::temp_dir().join(format!("ls-borrow-next-{}", std::process::id()));
        let n = std::sync::atomic::AtomicUsize::new(0);
        let lender = Arc::new(FakeLender {
            reply: Box::new(move |on| {
                if n.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Err(LentFail { busy: true, why: "busy".into(), said: false });
                }
                on("Done.");
                Ok(json!({ "content": "Done." }))
            }),
            free: Mutex::new(vec![Lent { address: "a:1".into(), name: "Den".into(), ..Lent::default() }, Lent { address: "b:1".into(), name: "Office".into(), ..Lent::default() }]),
            logs: Mutex::default(),
        });
        let desk = borrow_desk(&root, lender.clone());
        let seen = run_to_done(&desk);
        let starts: Vec<&Value> = seen.iter().filter(|e| e["type"] == "borrow" && e["action"] == "start").map(|e| &e["name"]).collect();
        assert_eq!(starts, [&json!("Den"), &json!("Office")]);
        assert!(seen.iter().any(|e| e["type"] == "token" && e["text"] == "Done."));
        assert!(lender.logs.lock().unwrap().iter().any(|l| l == "Den was busy; asking Office"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_message_in_the_running_jobs_chat_steers_it() {
        let root = std::env::temp_dir().join(format!("ls-steer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sessions = root.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let cfg = json!({ "dataDir": root.to_string_lossy(), "timeZone": "UTC", "jobHelps": { "steer": true } });
        let c2 = cfg.clone();
        let desk = Desk::new(Setup {
            env: Box::new(move || Ok(Env { cfg: c2.clone(), home: crate::Home::new(PathBuf::from("/none/config.json"), None, &c2), os: super::super::Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: super::super::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None })),
            link: Arc::new(FixedLink { port: 9, wait: Wait::default() }),
            now: Box::new(|| 1_000),
            zone: "UTC".into(),
            sessions,
        });
        // No job running: a message is a new job as always.
        assert!(desk.steer("main", "keep it short").is_none());
        {
            let mut st = desk.inner.st.lock().unwrap();
            st.queue.push(Job { id: "j1".into(), session: "main".into(), state: "working".into(), ..Job::default() });
            st.running = Some(("j1".into(), Arc::new(AtomicBool::new(false))));
        }
        assert!(desk.steer("other", "keep it short").is_none());
        let r = desk.steer("main", "keep it short").unwrap();
        assert_eq!(r.body["answered"], "Got it. I'll read this before my next step: \"keep it short\"");
        assert!(desk.steer("main", "and in French").is_some() && desk.steer("main", "with a table").is_some());
        // A fourth waits its turn like any message.
        assert!(desk.steer("main", "one more").is_none());
        assert!(desk.notes_waiting("j1"));
        assert_eq!(desk.take_notes("j1").into_iter().map(|n| n.0).collect::<Vec<_>>(), vec!["keep it short", "and in French", "with a table"]);
        assert!(!desk.notes_waiting("j1") && desk.take_notes("j1").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn download_ready_reads_the_list_as_node_does() {
        let mut j = Job { after: Some(json!({ "id": "b", "ids": ["a", "b"], "name": "A and B" })), state: "waiting".into(), ..Job::default() };
        let l = |a: &str, b: &str| vec![("a".to_string(), a.to_string()), ("b".to_string(), b.to_string())];
        assert!(!download_ready(&mut j, &l("done", "paused")));
        assert!(j.after.is_some());
        assert!(download_ready(&mut j, &l("done", "done")));
        assert!(j.after.is_none());
        let mut j = Job { after: Some(json!({ "id": "b", "name": "B" })), state: "waiting".into(), ..Job::default() };
        assert!(!download_ready(&mut j, &l("done", "cancelled")));
        assert_eq!(j.error.as_deref(), Some("The B download was cancelled, so this didn't run. Get it again in Downloads, then press Carry on."));
        let mut j = Job { after: Some(json!({ "id": "c", "name": "C" })), state: "waiting".into(), ..Job::default() };
        assert!(!download_ready(&mut j, &l("queued", "queued")));
        assert_eq!((j.state.as_str(), j.error.as_deref()), ("interrupted", Some("The C download isn't in Downloads any more, so this didn't run. Get it again in Downloads, then press Carry on.")));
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
        assert_eq!(brain_label(&Value::Null, "qwen3.6:27b"), "Brain (qwen3.6:27b)");
        let own = json!({ "ownModels": [{ "id": "own-hf-256x23b", "name": "Small WICK-3", "gguf": if cfg!(windows) { "C:\\m\\s.gguf" } else { "/m/s.gguf" } }] });
        assert_eq!(load_line(&own, "own-hf-256x23b", None, 5, false), "Loading the brain (Small WICK-3). Back in about 5 seconds.");
        assert_eq!(load_line(&Value::Null, "qwen3.6:27b", None, 5, false), "Loading the brain (qwen3.6:27b). Back in about 5 seconds.");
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

    /// Bob's Dec 4 bug (docs/bob-bugs-dec4.md): Skip approvals is one switch; it needs no Hands, and the kill switch wins.
    #[test]
    fn skip_approvals_is_one_switch() {
        assert!(super::free_on(&json!({ "hands": { "free": true } })));
        assert!(super::free_on(&json!({ "hands": { "enabled": true, "free": true } })));
        assert!(!super::free_on(&json!({ "hands": { "free": true, "held": true } })));
        assert!(!super::free_on(&json!({ "hands": { "enabled": true } })));
        assert!(!super::free_on(&json!({})));
    }
}

/// tool-kinds.js newCallId: "call_" plus the time, a count and four random letters or digits, in base 36.
fn new_call_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let b36 = |mut v: u64| {
        let mut s = Vec::new();
        loop {
            s.push(char::from_digit((v % 36) as u32, 36).unwrap());
            v /= 36;
            if v == 0 {
                break;
            }
        }
        s.into_iter().rev().collect::<String>()
    };
    let r: String = random_bytes(4).iter().map(|x| char::from_digit(u32::from(*x) % 36, 36).unwrap_or('0')).collect();
    format!("call_{}{}{r}", b36(ms), b36(n))
}

#[cfg(test)]
mod today_tests {
    use super::end_of_day;

    #[test]
    fn for_today_ends_at_the_computers_midnight() {
        // 2026-12-20 07:00 UTC is 01:00 in Edmonton (UTC-6): today ends at 06:00 UTC on Dec 21.
        let now = 1_797_750_000_000 - (1_797_750_000_000 % 86_400_000) + 7 * 3_600_000;
        assert_eq!(end_of_day(now, -360), now - 7 * 3_600_000 + 86_400_000 + 6 * 3_600_000);
        assert_eq!(end_of_day(now, 0), now - 7 * 3_600_000 + 86_400_000);
    }
}
