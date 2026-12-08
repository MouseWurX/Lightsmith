// The engine keeper (engine-keeper.js, group "engine-keeper", off by default): Bob checks his thinking engines when he
// starts and about once a day after that, and updates them by himself. Brain Engine goes with Bob: when the build here
// (its own marker) isn't the one this Bob names, the named build comes at the next start (withBob). His own llama.cpp
// moves only up to the build this Bob was tested with, with no question to GitHub. An update never starts while a
// brain is loaded on that engine, while Bob is working or while a download runs: he waits and tries again. The update
// goes through the Downloads list (shop.rs, `engine:<id>`), the old build is kept for Go back, and Bob says so in the
// logbook and to every open window.
//
// Everything outside (GitHub, the loaded brains, the downloads, what Bob says) comes in through KeeperDeps, so tests
// use fakes. The timers are one background thread (loops.rs) that ends when the brain stops.

use crate::config::Machine;
use crate::engine_install;
use crate::js::{self, get, truthy};
use crate::loops::Loops;
use crate::Brain;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const KEEPER_ENGINES: [&str; 2] = ["brainengine", "llamacpp"];
/// After start, so the window is open and the first brain has loaded.
pub const FIRST_CHECK_MS: u64 = 2 * 60_000;
/// "About daily": a little under a day, so a computer on at the same time each day still checks.
pub const DAY_MS: f64 = 23.0 * 3600e3;
/// How often to look whether a check is due.
pub const TICK_MS: u64 = 60 * 60_000;
/// While an update waits for the engine to be free.
pub const WAIT_MS: u64 = 10 * 60_000;
/// Brain Engine's first look, right after start, before the first brain loads on it.
pub const WITH_BOB_MS: u64 = 5_000;

/// keeperOn: on unless switched off in Settings, Engines.
pub fn keeper_on(cfg: &Value) -> bool {
    js::at(cfg, &["engineUpdates", "auto"]) != Some(&Value::Bool(false))
}

/// buildNumber: llama.cpp release names are b<number>; anything else can't be compared (NaN).
pub fn build_number(tag: &str) -> f64 {
    match tag.strip_prefix('b') {
        Some(n) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => n.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg.get("agentDir").and_then(Value::as_str).unwrap_or("."))
}

fn s(v: &Value, k: &str) -> String {
    js::string(get(v, k))
}

/// The engine's own marker (bob-<id>.json in its folder).
fn marker(cfg: &Value, e: &Value) -> Option<Value> {
    engine_install::installed_marker(e, &agent_dir(cfg).join(s(e, "dir")))
}

/// keeperCandidates: the engines Bob may keep up to date here: his own copy (in his folder, with his marker), with a
/// build for this computer, that can be swapped (so Go back works).
pub fn keeper_candidates(cfg: &Value, m: &Machine) -> Vec<Value> {
    KEEPER_ENGINES
        .iter()
        .filter_map(|id| engine_install::engine(m, id))
        .filter(|e| {
            if truthy(get(e, "unavailable")) || engine_install::shared_dir(m, e) || e["install"] == true {
                return false;
            }
            if cfg.get("agentDir").and_then(Value::as_str).is_none_or(str::is_empty) || !agent_dir(cfg).join(s(e, "dir")).join(s(e, "exe")).exists() {
                return false;
            }
            marker(cfg, e).is_some_and(|mk| truthy(get(&mk, "version")))
        })
        .collect()
}

/// An update that waits, is on the Downloads list, or goes with Bob.
#[derive(Clone, Debug)]
pub struct Pending {
    pub from: String,
    /// The build it goes to (undefined in Node when GitHub gave no name: left out of the view).
    pub to: Value,
    pub rebuilt: bool,
    pub with_bob: bool,
    pub queued: bool,
    pub said_wait: bool,
}

/// dueUpdate: whether a newer build is due for this engine. `check` is latestEngine (GitHub, by checksum) for Brain
/// Engine; llama.cpp only moves up to the tested build, with no question to GitHub.
pub fn due_update(cfg: &Value, e: &Value, check: &dyn Fn(&str) -> Result<Value, String>, tested: &str) -> Result<Option<Pending>, String> {
    let mark = marker(cfg, e);
    let id = s(e, "id");
    if id == "llamacpp" {
        let version = mark.as_ref().map(|m| s(m, "version")).unwrap_or_default();
        let (have, want) = (build_number(&version), build_number(tested));
        return Ok((have.is_finite() && want.is_finite() && have < want).then(|| Pending { from: version, to: json!(tested), rebuilt: false, with_bob: false, queued: false, said_wait: false }));
    }
    let r = check(&id)?;
    if r["newer"] != true {
        return Ok(None);
    }
    let from = [get(&r, "installed"), mark.as_ref().and_then(|m| get(m, "version"))].into_iter().flatten().find(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    Ok(Some(Pending { from, to: r.get("latest").cloned().unwrap_or(Value::Null), rebuilt: truthy(get(&r, "rebuilt")), with_bob: false, queued: false, said_wait: false }))
}

/// engines.js brainEngineStale: Brain Engine here is a different build from the one this Bob names.
pub fn brain_engine_stale(mark: Option<&Value>, pin: Option<&(String, String)>) -> bool {
    let (Some(pin), Some(mark)) = (pin, mark) else { return false };
    if !truthy(get(mark, "version")) {
        return false;
    }
    s(mark, "version") != pin.0 || mark.get("print").and_then(Value::as_str) != Some(pin.1.as_str())
}

/// engines.js brainsEngineNow: the engine Bob's brains run on.
fn brains_engine_now(cfg: &Value) -> &'static str {
    if cfg["engine"] == "ollama" {
        return "ollama";
    }
    let exe = js::at(cfg, &["llamacpp", "exe"]).and_then(Value::as_str).unwrap_or("");
    let be = js::resolve(&agent_dir(cfg).join("brain-engine"));
    let inside = !exe.is_empty() && {
        let e = js::resolve(Path::new(exe));
        e != be && e.starts_with(&be)
    };
    if inside {
        "brainengine"
    } else {
        "llamacpp"
    }
}

/// What the keeper reaches outside itself.
pub trait KeeperDeps: Send + Sync {
    /// latestEngine for this engine (GitHub).
    fn check(&self, id: &str) -> Result<Value, String>;
    /// How many brains are in memory on Bob's engine now.
    fn loaded(&self) -> usize;
    /// '' or why Bob is busy.
    fn busy(&self, id: &str) -> String;
    /// Puts `engine:<id>` on the Downloads list.
    fn queue(&self, id: &str) -> Result<(), String>;
    /// That entry on the Downloads list ({ state, error }), if it is there.
    fn download(&self, id: &str) -> Option<Value>;
    /// A line in the logbook and to every open window.
    fn say(&self, text: &str);
    /// Date.now.
    fn now(&self) -> f64 {
        js::now_ms().floor()
    }
}

struct KState {
    last_check: f64,
    last_error: String,
    /// In the order they came (Node's Map).
    pending: Vec<(String, Pending)>,
}

impl KState {
    fn get(&self, id: &str) -> Option<&Pending> {
        self.pending.iter().find(|(k, _)| k == id).map(|(_, p)| p)
    }
    fn get_mut(&mut self, id: &str) -> Option<&mut Pending> {
        self.pending.iter_mut().find(|(k, _)| k == id).map(|(_, p)| p)
    }
    fn remove(&mut self, id: &str) {
        self.pending.retain(|(k, _)| k != id);
    }
    fn set(&mut self, id: &str, p: Pending) {
        match self.get_mut(id) {
            Some(x) => *x = p,
            None => self.pending.push((id.to_string(), p)),
        }
    }
}

/// EngineKeeper.
pub struct Keeper {
    brain: Brain,
    d: Box<dyn KeeperDeps>,
    /// The Brain Engine build this Bob names here (None where it has none).
    pub pin: Option<(String, String)>,
    /// The llama.cpp build this Bob was tested with.
    pub tested: String,
    st: Mutex<KState>,
    running: AtomicBool,
}

impl Keeper {
    pub fn new(b: &Brain, d: Box<dyn KeeperDeps>) -> Keeper {
        let file = Keeper::file_of(&b.cfg());
        let (last_check, last_error) = match std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            Some(v) => {
                let n = js::number(get(&v, "lastCheck"));
                (if n.is_finite() { n } else { 0.0 }, if truthy(get(&v, "lastError")) { s(&v, "lastError") } else { String::new() })
            }
            None => (0.0, String::new()),
        };
        Keeper { brain: b.twin(), d, pin: crate::releases::brain_engine_pin(&b.machine), tested: crate::releases::tested_llama(), st: Mutex::new(KState { last_check, last_error, pending: vec![] }), running: AtomicBool::new(false) }
    }

    fn file_of(cfg: &Value) -> PathBuf {
        agent_dir(cfg).join("engine-updates.json")
    }

    fn cfg(&self) -> Value {
        self.brain.cfg()
    }

    fn write(&self) {
        let (last_check, last_error) = {
            let st = self.st.lock().unwrap();
            (st.last_check, st.last_error.clone())
        };
        let file = Keeper::file_of(&self.cfg());
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let v = json!({ "lastCheck": js::num(last_check), "lastError": last_error });
        let _ = std::fs::write(file, serde_json::to_string_pretty(&v).unwrap_or_default());
    }

    fn name_of(&self, id: &str) -> String {
        engine_install::engine(&self.brain.machine, id).map(|e| s(&e, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string())
    }

    /// view: what Settings, Engines shows.
    pub fn view(&self) -> Value {
        let st = self.st.lock().unwrap();
        let waiting: Vec<Value> = st
            .pending
            .iter()
            .map(|(id, p)| {
                let mut o = Map::new();
                o.insert("id".into(), json!(id));
                if !p.to.is_null() {
                    o.insert("to".into(), p.to.clone());
                }
                o.insert("queued".into(), json!(p.queued));
                Value::Object(o)
            })
            .collect();
        json!({
            "auto": keeper_on(&self.cfg()),
            "lastCheck": if st.last_check != 0.0 { js::iso_time(st.last_check) } else { String::new() },
            "lastError": st.last_error,
            "waiting": waiting,
        })
    }

    /// The updates waiting, by id and build (for tests and the view).
    pub fn pending(&self) -> Vec<(String, Pending)> {
        self.st.lock().unwrap().pending.clone()
    }

    /// whyWait: why an engine can't be swapped right now ('' = it can).
    fn why_wait(&self, id: &str) -> String {
        let busy = self.d.busy(id);
        if !busy.is_empty() {
            return busy;
        }
        let cfg = self.cfg();
        if cfg["engine"] != "ollama" && brains_engine_now(&cfg) == id && self.d.loaded() > 0 {
            return "a brain is loaded on it".into();
        }
        String::new()
    }

    /// withBob: Brain Engine updates with Bob. When the build here isn't the one this Bob names, the named build comes
    /// along at start, whatever the switch says. GitHub is asked once, only to make sure the file there differs from
    /// the one here.
    pub fn with_bob(&self) -> Option<Pending> {
        let pin = self.pin.clone()?;
        if self.st.lock().unwrap().get("brainengine").is_some() {
            return None;
        }
        let cfg = self.cfg();
        let e = keeper_candidates(&cfg, &self.brain.machine).into_iter().find(|x| x["id"] == "brainengine");
        let mark = e.as_ref().and_then(|e| marker(&cfg, e));
        if !brain_engine_stale(mark.as_ref(), Some(&pin)) {
            return None;
        }
        let mark = mark.unwrap_or(Value::Null);
        // Windows blocked this very build and Bob went back from it: not fetched again (Try again in Settings).
        if let Some(b) = engine_install::engine_blocked(&cfg, Some("brainengine")) {
            if b.get("version").and_then(Value::as_str) == Some(pin.0.as_str()) && (!truthy(get(&b, "print")) || b.get("print").and_then(Value::as_str) == Some(pin.1.as_str())) {
                return None;
            }
        }
        if engine_install::was_blocked(&cfg, "brainengine", &pin.0, &pin.1) {
            return None;
        }
        let r = match self.d.check("brainengine") {
            Ok(r) => r,
            Err(err) => {
                self.st.lock().unwrap().last_error = js::slice(&format!("Brain Engine: {err}"), 300);
                self.write();
                return None;
            }
        };
        if r.is_null() || (truthy(get(&r, "print")) && r.get("print") == mark.get("print") && r.get("latest") == mark.get("version")) {
            return None;
        }
        let to = if truthy(get(&r, "latest")) { r["latest"].clone() } else { json!(pin.0) };
        let rebuilt = r.get("latest") == mark.get("version");
        self.st.lock().unwrap().set("brainengine", Pending { from: s(&mark, "version"), to, rebuilt, with_bob: true, queued: false, said_wait: false });
        self.tick(false);
        self.st.lock().unwrap().get("brainengine").cloned()
    }

    /// tick: a check if one is due (or forced), then any update that waits and is free to go.
    pub fn tick(&self, force: bool) -> Value {
        if self.running.swap(true, Ordering::SeqCst) {
            return self.view();
        }
        self.follow();
        let cfg = self.cfg();
        if !keeper_on(&cfg) {
            // Brain Engine with Bob still goes.
            self.st.lock().unwrap().pending.retain(|(_, p)| p.with_bob);
        } else {
            let due = force || self.d.now() - self.st.lock().unwrap().last_check >= DAY_MS;
            if due {
                self.check();
            }
        }
        let ids: Vec<String> = self.st.lock().unwrap().pending.iter().map(|(k, _)| k.clone()).collect();
        for id in ids {
            let Some(p) = self.st.lock().unwrap().get(&id).cloned() else { continue };
            if p.queued {
                continue;
            }
            let name = self.name_of(&id);
            let to = js::string(Some(&p.to));
            let why = self.why_wait(&id);
            if !why.is_empty() {
                if !p.said_wait {
                    if let Some(x) = self.st.lock().unwrap().get_mut(&id) {
                        x.said_wait = true;
                    }
                    let has = if p.rebuilt { "a rebuilt build".to_string() } else { format!("a newer build ({to})") };
                    let once = if why == "a brain is loaded on it" { "no brain is loaded on it".to_string() } else { format!("I'm free ({why})") };
                    self.d.say(&format!("{name} has {has}. I'll update it once {once}."));
                }
                continue;
            }
            match self.d.queue(&id) {
                Ok(()) => {
                    if let Some(x) = self.st.lock().unwrap().get_mut(&id) {
                        x.queued = true;
                    }
                    let what = if p.with_bob { "the build that goes with this Bob".to_string() } else if p.rebuilt { format!("a rebuilt {to}") } else { to.clone() };
                    self.d.say(&format!("Updating {name} to {what}. It downloads beside the one you have, and Go back in Settings, Engines puts the old one back."));
                }
                Err(err) => {
                    self.st.lock().unwrap().remove(&id);
                    self.d.say(&format!("I couldn't start the {name} update: {err}"));
                }
            }
        }
        let v = self.view();
        self.running.store(false, Ordering::SeqCst);
        v
    }

    /// check: which engines have an update due.
    fn check(&self) {
        {
            let mut st = self.st.lock().unwrap();
            st.last_check = self.d.now();
            st.last_error = String::new();
        }
        let cfg = self.cfg();
        for e in keeper_candidates(&cfg, &self.brain.machine) {
            let id = s(&e, "id");
            if self.st.lock().unwrap().get(&id).is_some() {
                continue;
            }
            // Brain Engine goes with Bob (withBob), not on its own.
            if id == "brainengine" && self.pin.is_some() {
                continue;
            }
            // Went back from a blocked build: Try again first.
            if engine_install::engine_blocked(&cfg, Some(&id)).is_some() {
                continue;
            }
            match due_update(&cfg, &e, &|x| self.d.check(x), &self.tested) {
                Ok(Some(due)) => {
                    if !engine_install::was_blocked(&cfg, &id, &js::string(Some(&due.to)), "") {
                        self.st.lock().unwrap().set(&id, due);
                    }
                }
                Ok(None) => {}
                Err(err) => self.st.lock().unwrap().last_error = js::slice(&format!("{}: {err}", s(&e, "name")), 300),
            }
        }
        self.write();
    }

    /// follow: updates on the Downloads list, said how they went once they finish.
    fn follow(&self) {
        let queued: Vec<(String, Pending)> = self.st.lock().unwrap().pending.iter().filter(|(_, p)| p.queued).cloned().collect();
        for (id, p) in queued {
            let Some(dl) = self.d.download(&id) else { continue };
            let state = s(&dl, "state");
            if state == "queued" || state == "downloading" {
                continue;
            }
            self.st.lock().unwrap().remove(&id);
            let name = self.name_of(&id);
            let to = js::string(Some(&p.to));
            if state == "done" {
                let shown = if p.rebuilt { format!("rebuilt {to}") } else { to.clone() };
                let cfg = self.cfg();
                let note = if cfg.get("engineNotes") == Some(&Value::Bool(true)) { crate::settings::plain_engine_note(&id, &to) } else { String::new() };
                let note = if note.is_empty() { note } else { format!(" What it changes for you: {note}") };
                self.d.say(&format!("{name} is up to date ({shown}). I use it the next time a brain loads. If it gives trouble, Go back in Settings, Engines puts the old one back.{note}"));
            } else if state == "failed" {
                let why = if truthy(get(&dl, "error")) { s(&dl, "error") } else { "no reason given".into() };
                self.d.say(&format!("The {name} update didn't work ({why}), so I kept the one you have. I'll try again tomorrow."));
            }
        }
    }
}

/// The real outside: GitHub through the brain's Outside, the engines Bob runs, the desk and the shop.
struct RealDeps {
    brain: Brain,
}

impl KeeperDeps for RealDeps {
    fn check(&self, id: &str) -> Result<Value, String> {
        let b = &self.brain;
        crate::releases::latest_engine(&b.cfg(), &b.machine, b.outside.as_ref(), id, crate::releases::has_nvidia(&b.machine))
    }
    fn loaded(&self) -> usize {
        let b = &self.brain;
        let desk = b.agent.get().is_some_and(|d| d.link().current().is_some());
        b.engine.main.loaded().len() + usize::from(desk)
    }
    fn busy(&self, _id: &str) -> String {
        let b = &self.brain;
        if b.agent.get().is_some_and(|d| d.busy()) {
            return "I'm working on something".into();
        }
        if b.shop.get().is_some_and(|s| s.running() > 0) {
            return "a download is running".into();
        }
        String::new()
    }
    fn queue(&self, id: &str) -> Result<(), String> {
        self.brain.shop().download(&[format!("engine:{id}")]).map(|_| ()).map_err(|(_, e)| e)
    }
    fn download(&self, id: &str) -> Option<Value> {
        self.brain.shop.get()?.entry_of(&format!("engine:{id}"))
    }
    fn say(&self, text: &str) {
        let b = &self.brain;
        crate::logbook::log(&b.cfg(), "settings", text);
        crate::chat_writes::broadcast(b, json!({ "type": "announce", "text": text }));
    }
}

/// The keeper with the real outside.
pub fn real(b: &Brain) -> Keeper {
    Keeper::new(b, Box::new(RealDeps { brain: b.twin() }))
}

/// EngineKeeper.start: withBob after 5 seconds; the first look 2 minutes after start always checks; then a look every
/// hour (every 10 minutes while an update waits), checking about once a day. One thread, ended by Brain::stop.
pub fn start(b: &Brain) {
    let keeper = b.engine_keeper();
    let loops: Arc<Loops> = b.loops.clone();
    let l = loops.clone();
    loops.spawn("engine-keeper", move || {
        if !l.sleep(Duration::from_millis(WITH_BOB_MS)) {
            return;
        }
        keeper.with_bob();
        if !l.sleep(Duration::from_millis(FIRST_CHECK_MS - WITH_BOB_MS)) {
            return;
        }
        keeper.tick(true);
        loop {
            let wait = if keeper.pending().is_empty() { TICK_MS } else { WAIT_MS };
            if !l.sleep(Duration::from_millis(wait)) {
                return;
            }
            keeper.tick(false);
        }
    });
}

/// Settings turned the keeper on: Node checks at once (engineKeeper.tick({ force: true })), without waiting for it.
pub fn turned_on(b: &Brain) {
    let keeper = b.engine_keeper();
    b.loops.spawn("engine-keeper-now", move || {
        keeper.tick(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_numbers_and_the_switch() {
        assert_eq!(build_number("b12359"), 12359.0);
        assert!(build_number("b").is_nan() && build_number("v1").is_nan() && build_number("").is_nan() && build_number("b12a").is_nan());
        assert!(keeper_on(&json!({})) && keeper_on(&json!({ "engineUpdates": { "auto": null } })));
        assert!(!keeper_on(&json!({ "engineUpdates": { "auto": false } })));
        let pin = ("brain-engine-46b12359".to_string(), "sha256:a".to_string());
        assert!(!brain_engine_stale(Some(&json!({})), Some(&pin)));
        assert!(!brain_engine_stale(Some(&json!({ "version": "brain-engine-46b12359", "print": "sha256:a" })), Some(&pin)));
        assert!(brain_engine_stale(Some(&json!({ "version": "brain-engine-46b12359" })), Some(&pin)));
        assert!(brain_engine_stale(Some(&json!({ "version": "brain-engine-45b12000", "print": "sha256:a" })), Some(&pin)));
        assert!(!brain_engine_stale(Some(&json!({ "version": "x" })), None));
    }
}
