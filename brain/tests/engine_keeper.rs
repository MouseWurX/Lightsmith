// The engine keeper (engine_keeper.rs, group "engine-keeper"): llama.cpp moved up to the tested build when Bob is
// free, waiting while he is busy or a brain is loaded on it, the Downloads list followed to the end, the daily check,
// the switch, blocked builds, Brain Engine going with Bob, Settings' view and switch, and the background thread ending
// when the brain stops. GitHub, the downloads and what Bob says are fakes; the home is a temp folder.

use lightsmith_brain::engine_keeper::{Keeper, KeeperDeps, DAY_MS};
use lightsmith_brain::{find, Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PIN_TAG: &str = "brain-engine-46b12359";
const PIN_PRINT: &str = "sha256:pinned";

struct Home_ {
    root: PathBuf,
    brain: Brain,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        self.brain.stop();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A home with Bob's own llama.cpp (marked with `llama`) and, when given, Brain Engine (marked with `be`).
fn home(tag: &str, llama: &str, be: Option<Value>, settings: Value) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-engine-keeper-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let agent = root.join("home");
    std::fs::create_dir_all(agent.join("inn/bob")).unwrap();
    std::fs::create_dir_all(agent.join("llama.cpp")).unwrap();
    std::fs::write(agent.join("llama.cpp/llama-server"), "x").unwrap();
    std::fs::write(agent.join("llama.cpp/bob-llamacpp.json"), json!({ "version": llama }).to_string()).unwrap();
    if let Some(mark) = be {
        std::fs::create_dir_all(agent.join("brain-engine")).unwrap();
        std::fs::write(agent.join("brain-engine/llama-server"), "x").unwrap();
        std::fs::write(agent.join("brain-engine/bob-brainengine.json"), mark.to_string()).unwrap();
    }
    std::fs::write(root.join("config.json"), "{}").unwrap();
    std::fs::write(agent.join("inn/bob/settings.json"), settings.to_string()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(agent.to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    Home_ { brain: Brain::with_machine(h, Machine::test()), root }
}

/// The outside as a test drives it.
#[derive(Default)]
struct Fake {
    clock: AtomicI64,
    busy: Mutex<String>,
    loaded: AtomicUsize,
    latest: Mutex<Option<Result<Value, String>>>,
    checked: Mutex<Vec<String>>,
    queue_error: Mutex<Option<String>>,
    queued: Mutex<Vec<String>>,
    downloads: Mutex<Vec<(String, Value)>>,
    said: Mutex<Vec<String>>,
}

/// The fake as the keeper holds it (the test keeps another handle on it).
struct F(Arc<Fake>);

impl std::ops::Deref for F {
    type Target = Fake;
    fn deref(&self) -> &Fake {
        &self.0
    }
}

impl KeeperDeps for F {
    fn check(&self, id: &str) -> Result<Value, String> {
        self.checked.lock().unwrap().push(id.to_string());
        self.latest.lock().unwrap().clone().unwrap_or(Ok(Value::Null))
    }
    fn loaded(&self) -> usize {
        self.loaded.load(Ordering::SeqCst)
    }
    fn busy(&self, _id: &str) -> String {
        self.busy.lock().unwrap().clone()
    }
    fn queue(&self, id: &str) -> Result<(), String> {
        if let Some(e) = self.queue_error.lock().unwrap().clone() {
            return Err(e);
        }
        self.queued.lock().unwrap().push(id.to_string());
        self.downloads.lock().unwrap().push((id.to_string(), json!({ "id": format!("engine:{id}"), "state": "queued" })));
        Ok(())
    }
    fn download(&self, id: &str) -> Option<Value> {
        self.downloads.lock().unwrap().iter().find(|(k, _)| k == id).map(|(_, v)| v.clone())
    }
    fn say(&self, text: &str) {
        self.said.lock().unwrap().push(text.to_string());
    }
    fn now(&self) -> f64 {
        self.clock.load(Ordering::SeqCst) as f64
    }
}

impl Fake {
    fn set_download(&self, id: &str, v: Value) {
        for (k, d) in self.downloads.lock().unwrap().iter_mut() {
            if k == id {
                *d = v.clone();
            }
        }
    }
    fn said(&self) -> Vec<String> {
        std::mem::take(&mut *self.said.lock().unwrap())
    }
}

const NOW: i64 = 1_796_306_700_000;

fn keeper(h: &Home_, pin: bool) -> (Arc<Keeper>, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    fake.clock.store(NOW, Ordering::SeqCst);
    let mut k = Keeper::new(&h.brain, Box::new(F(fake.clone())));
    k.pin = pin.then(|| (PIN_TAG.to_string(), PIN_PRINT.to_string()));
    k.tested = "b12359".into();
    let k = Arc::new(k);
    assert!(h.brain.engine_keeper.set(k.clone()).is_ok());
    (k, fake)
}

fn file(h: &Home_) -> Value {
    serde_json::from_str(&std::fs::read_to_string(h.root.join("home/engine-updates.json")).unwrap().replace("\r\n", "\n")).unwrap()
}

/// llama.cpp older than the tested build: checked at the first look, put on the Downloads list at once when Bob is
/// free, and said to be up to date once the download is done (with the plain note when that switch is on).
#[test]
fn llama_cpp_moves_up_to_the_tested_build() {
    let h = home("llama", "b12000", None, json!({ "engineNotes": true }));
    let (k, fake) = keeper(&h, true);
    let v = k.tick(true);
    assert_eq!(v, json!({ "auto": true, "lastCheck": "2026-12-03T14:05:00.000Z", "lastError": "", "waiting": [{ "id": "llamacpp", "to": "b12359", "queued": true }] }));
    assert_eq!(*fake.queued.lock().unwrap(), vec!["llamacpp"]);
    assert_eq!(fake.said(), vec!["Updating llama.cpp to b12359. It downloads beside the one you have, and Go back in Settings, Engines puts the old one back."]);
    assert!(fake.checked.lock().unwrap().is_empty(), "llama.cpp needs no question to GitHub");
    assert_eq!(file(&h), json!({ "lastCheck": NOW, "lastError": "" }));
    assert!(std::fs::read_to_string(h.root.join("home/engine-updates.json")).unwrap().contains("\n  \"lastCheck\""));
    // While it downloads, nothing more; a check isn't due again for a day.
    fake.set_download("llamacpp", json!({ "state": "downloading" }));
    fake.clock.fetch_add(3_600_000, Ordering::SeqCst);
    k.tick(false);
    assert!(fake.said().is_empty());
    assert_eq!(file(&h)["lastCheck"], json!(NOW));
    fake.set_download("llamacpp", json!({ "state": "done" }));
    let v = k.tick(false);
    assert_eq!(v["waiting"], json!([]));
    assert_eq!(fake.said(), vec!["llama.cpp is up to date (b12359). I use it the next time a brain loads. If it gives trouble, Go back in Settings, Engines puts the old one back. What it changes for you: Moves to b12359, the llama.cpp build this Bob was tested with: its fixes and speed-ups, nothing for you to change."]);
    // A day later it checks again; the marker still says b12000 (the fake download changed nothing), so it comes back.
    fake.clock.fetch_add(DAY_MS as i64, Ordering::SeqCst);
    k.tick(false);
    assert_eq!(fake.queued.lock().unwrap().len(), 2);
}

/// Busy, or a brain loaded on that engine: Bob says once that he will update it later, then does when he is free. A
/// failed download and a refused one are said too.
#[test]
fn an_update_waits_until_bob_is_free() {
    let h = home("busy", "b100", None, json!({ "llamacpp": { "exe": "" } }));
    let (k, fake) = keeper(&h, true);
    *fake.busy.lock().unwrap() = "a download is running".into();
    k.tick(true);
    k.tick(false);
    assert_eq!(fake.said(), vec!["llama.cpp has a newer build (b12359). I'll update it once I'm free (a download is running)."]);
    assert_eq!(k.view()["waiting"], json!([{ "id": "llamacpp", "to": "b12359", "queued": false }]));
    fake.busy.lock().unwrap().clear();
    fake.loaded.store(1, Ordering::SeqCst);
    k.tick(false);
    assert!(fake.said().is_empty(), "said once only");
    assert!(fake.queued.lock().unwrap().is_empty());
    fake.loaded.store(0, Ordering::SeqCst);
    k.tick(false);
    assert_eq!(fake.queued.lock().unwrap().len(), 1);
    fake.said();
    fake.set_download("llamacpp", json!({ "state": "failed", "error": "the file was damaged" }));
    k.tick(false);
    assert_eq!(fake.said(), vec!["The llama.cpp update didn't work (the file was damaged), so I kept the one you have. I'll try again tomorrow."]);
    // A brain loaded on llama.cpp holds its update back; then a refused download is said.
    let h2 = home("loaded", "b100", None, json!({}));
    let (k2, fake2) = keeper(&h2, true);
    fake2.loaded.store(1, Ordering::SeqCst);
    k2.tick(true);
    assert_eq!(fake2.said(), vec!["llama.cpp has a newer build (b12359). I'll update it once no brain is loaded on it."]);
    *fake2.queue_error.lock().unwrap() = Some("No such engine.".into());
    fake2.loaded.store(0, Ordering::SeqCst);
    k2.tick(false);
    assert_eq!(fake2.said(), vec!["I couldn't start the llama.cpp update: No such engine."]);
    assert_eq!(k2.view()["waiting"], json!([]));
}

/// Switched off: no check, and an update that waits is dropped. A build at or past the tested one, a name that isn't
/// b<number>, a build Bob went back from and one Windows stopped are left alone.
#[test]
fn the_switch_and_the_builds_left_alone() {
    let h = home("off", "b100", None, json!({ "engineUpdates": { "auto": false } }));
    let (k, fake) = keeper(&h, true);
    let v = k.tick(true);
    assert_eq!((v["auto"].clone(), v["lastCheck"].clone(), v["waiting"].clone()), (json!(false), json!(""), json!([])));
    assert!(!h.root.join("home/engine-updates.json").exists());
    assert!(fake.said().is_empty());
    for (tag, llama) in [("newer", "b13000"), ("same", "b12359"), ("named", "brain-engine-1")] {
        let h = home(tag, llama, None, json!({}));
        let (k, _) = keeper(&h, true);
        assert_eq!(k.tick(true)["waiting"], json!([]), "{llama}");
    }
    let h = home("blocked", "b100", None, json!({}));
    std::fs::write(h.root.join("home/engine-blocks.json"), json!({ "llamacpp": { "version": "b12359" } }).to_string()).unwrap();
    let (k, _) = keeper(&h, true);
    assert_eq!(k.tick(true)["waiting"], json!([]));
    let h = home("went-back", "b100", None, json!({}));
    std::fs::write(h.root.join("home/engine-blocked.json"), json!({ "engine": "llamacpp", "version": "b12359" }).to_string()).unwrap();
    let (k, _) = keeper(&h, true);
    assert_eq!(k.tick(true)["waiting"], json!([]));
    // No marker, or no program: not Bob's own copy.
    let h = home("unmarked", "", None, json!({}));
    let (k, _) = keeper(&h, true);
    assert_eq!(k.tick(true)["waiting"], json!([]));
}

/// Brain Engine goes with Bob: a build here that isn't the one this Bob names comes at start, even with the switch
/// off, after GitHub says its file differs. Without a named build it follows GitHub's newest at the daily check.
#[test]
fn brain_engine_goes_with_bob() {
    let h = home("with-bob", "b12359", Some(json!({ "version": "brain-engine-45b12000", "print": "sha256:old" })), json!({ "engineUpdates": { "auto": false } }));
    let (k, fake) = keeper(&h, true);
    *fake.latest.lock().unwrap() = Some(Ok(json!({ "id": "brainengine", "installed": "brain-engine-45b12000", "latest": PIN_TAG, "print": PIN_PRINT, "newer": true, "rebuilt": false })));
    let p = k.with_bob().expect("an update with Bob");
    assert!(p.with_bob && p.queued && !p.rebuilt);
    assert_eq!(p.to, json!(PIN_TAG));
    assert_eq!(fake.said(), vec!["Updating Brain Engine to the build that goes with this Bob. It downloads beside the one you have, and Go back in Settings, Engines puts the old one back."]);
    // The switch being off doesn't drop it, and it isn't asked twice.
    k.tick(false);
    assert_eq!(k.view()["waiting"], json!([{ "id": "brainengine", "to": PIN_TAG, "queued": true }]));
    assert!(k.with_bob().is_none());
    assert_eq!(*fake.checked.lock().unwrap(), vec!["brainengine"]);

    // Already the named build: nothing asked. GitHub's file the same as the one here: nothing fetched.
    let h = home("be-same", "b12359", Some(json!({ "version": PIN_TAG, "print": PIN_PRINT })), json!({}));
    let (k, fake) = keeper(&h, true);
    assert!(k.with_bob().is_none());
    assert!(fake.checked.lock().unwrap().is_empty());
    let h = home("be-rebuilt", "b12359", Some(json!({ "version": PIN_TAG, "print": "sha256:other" })), json!({}));
    let (k, fake) = keeper(&h, true);
    *fake.latest.lock().unwrap() = Some(Ok(json!({ "latest": PIN_TAG, "print": "sha256:other", "newer": false })));
    assert!(k.with_bob().is_none());
    *fake.latest.lock().unwrap() = Some(Ok(json!({ "latest": PIN_TAG, "print": PIN_PRINT, "newer": true, "rebuilt": true })));
    let p = k.with_bob().unwrap();
    assert!(p.rebuilt);
    // GitHub can't be reached: the reason is kept, and nothing else changes.
    let h = home("be-err", "b12359", Some(json!({ "version": "brain-engine-1b1" })), json!({}));
    let (k, fake) = keeper(&h, true);
    *fake.latest.lock().unwrap() = Some(Err("GitHub didn't answer".into()));
    assert!(k.with_bob().is_none());
    assert_eq!(file(&h), json!({ "lastCheck": 0, "lastError": "Brain Engine: GitHub didn't answer" }));
    assert_eq!(k.view()["lastError"], "Brain Engine: GitHub didn't answer");
    // No named build here: the daily check asks GitHub for the newest.
    let h = home("be-daily", "b12359", Some(json!({ "version": "brain-engine-1b1" })), json!({}));
    let (k, fake) = keeper(&h, false);
    assert!(k.with_bob().is_none());
    *fake.latest.lock().unwrap() = Some(Ok(json!({ "installed": "brain-engine-1b1", "latest": "brain-engine-2b2", "newer": true, "rebuilt": false })));
    k.tick(true);
    assert_eq!(fake.said(), vec!["Updating Brain Engine to brain-engine-2b2. It downloads beside the one you have, and Go back in Settings, Engines puts the old one back."]);
    let h2 = home("be-daily-err", "b12359", Some(json!({ "version": "brain-engine-1b1" })), json!({}));
    let (k2, fake2) = keeper(&h2, false);
    *fake2.latest.lock().unwrap() = Some(Err("rate limited".into()));
    assert_eq!(k2.tick(true)["lastError"], "Brain Engine: rate limited");
}

fn settings(b: &Brain) -> Value {
    let r = find(&["settings".to_string()], "GET", "/api/settings").unwrap();
    (r.handle)(b, &Call::get("/api/settings")).body
}

fn save(b: &Brain, body: Value) -> Value {
    let r = find(&["settings-writes".to_string()], "POST", "/api/settings").unwrap();
    let rep = (r.handle)(b, &Call::post("/api/settings", body));
    assert_eq!(rep.status, 200, "{}", rep.body);
    rep.body
}

/// Settings, Engines shows the keeper's view; switching it on checks at once, in the background.
#[test]
fn settings_show_and_switch_the_keeper() {
    let h = home("settings", "b100", None, json!({ "engineUpdates": { "auto": false } }));
    // Without the keeper running here: the file's view, nothing waiting.
    assert_eq!(settings(&h.brain)["engineUpdates"], json!({ "auto": false, "lastCheck": "", "lastError": "", "waiting": [] }));
    let (_k, fake) = keeper(&h, true);
    *fake.busy.lock().unwrap() = "I'm working on something".into();
    let out = save(&h.brain, json!({ "engineUpdates": { "auto": true } }));
    assert_eq!(out["engineUpdates"]["auto"], true);
    let t0 = Instant::now();
    while settings(&h.brain)["engineUpdates"]["waiting"].as_array().is_none_or(|w| w.is_empty()) {
        assert!(t0.elapsed() < Duration::from_secs(10), "the check didn't come");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(settings(&h.brain)["engineUpdates"], json!({ "auto": true, "lastCheck": "2026-12-03T14:05:00.000Z", "lastError": "", "waiting": [{ "id": "llamacpp", "to": "b12359", "queued": false }] }));
    // Already on: saving again doesn't check again.
    fake.clock.fetch_add(1000, Ordering::SeqCst);
    save(&h.brain, json!({ "engineUpdates": { "auto": true } }));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(file(&h)["lastCheck"], json!(NOW));
    // Switched off: the update that waited goes at the next look.
    save(&h.brain, json!({ "engineUpdates": { "auto": false } }));
    assert_eq!(h.brain.engine_keeper().tick(false)["waiting"], json!([]));
}

/// The keeper's thread starts only with its group and ends at once when the brain stops.
#[test]
fn the_keeper_starts_with_its_group_and_stops_with_the_brain() {
    let h = home("loop", "b100", None, json!({}));
    let (_k, fake) = keeper(&h, true);
    h.brain.start_groups(&["routines".to_string()]);
    assert_eq!(h.brain.loops.running(), 0);
    h.brain.start_groups(&["engine-keeper".to_string()]);
    assert_eq!(h.brain.loops.running(), 1);
    let t0 = Instant::now();
    h.brain.stop();
    assert!(t0.elapsed() < Duration::from_secs(3));
    assert_eq!(h.brain.loops.running(), 0);
    assert!(fake.said().is_empty(), "stopped before its first look");
    assert!(lightsmith_brain::groups().contains(&"engine-keeper"));
}
