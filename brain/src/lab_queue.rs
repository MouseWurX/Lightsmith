// The Lab's job queue (lab-queue.js) and the check after engine updates (lab-recheck.js): challenges and size ladders
// lined up to run one after another, each the same request the page's own Start button sends, kept in
// <data>/lab/queue.json. One starts only when the Lab is free, Gaming is off and Bob isn't answering anyone; Bob's own
// brain is let go for each one, which the owner agreed to by queueing it. A job that can't start is marked with why,
// and the queue moves on.
//
// POST /api/lab/queue (add, remove, move, pause, clear, or the view), group "lab-jobs", on this computer only. The
// queue is held in the Lab's memory, as Node holds it, read from queue.json on first use (an entry left running then
// marked done, as Node marks it at start). The timer (`start_timer`) looks every 20 seconds and runs the engine-update
// check after each look; it holds the Lab weakly, so it ends when the brain stops.
//
// An fNRI scan ("watch") can be queued, as in Node, but its starter isn't ported: when its turn comes the entry is
// marked failed with "not ported yet: ...", and the queue moves on.

use crate::js::{self, get, truthy};
use crate::lab_jobs::{body, not_local, write_json};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// challenge, ladder and watch are Node's; make (make it smaller) and home (mix, stack, fewer refusals) are Lightsmith's,
/// so the assistant's lab_start can line a job up for when the chat is done (agent/lab_tools.rs).
pub const QUEUE_KINDS: [&str; 6] = ["challenge", "ladder", "watch", "make", "home", "fit"];
pub const QUEUE_MAX: usize = 30;
/// How often the timer looks.
pub const TICK: Duration = Duration::from_secs(20);
/// lab-recheck.js QUIET_MIN: minutes Bob must have been quiet before an entry that waits for quiet runs.
pub const QUIET_MIN: i64 = 10;
const WATCH_NOT_PORTED: &str = "not ported yet: an fNRI scan (watch) from the queue";

/// `String(s ?? '').replace(/[\r\n]+/g, ' ').trim().slice(0, n)`.
fn clip(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let mut out = String::new();
    let mut nl = false;
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !nl {
                out.push(' ');
            }
            nl = true;
        } else {
            out.push(c);
            nl = false;
        }
    }
    js::slice(js::trim(&out), n)
}

fn clip_text(s: &str, n: usize) -> String {
    clip(Some(&json!(s)), n)
}

// ---------------------------------------------------------------- the queue as held

/// The queue in the Lab's memory: its entries (with their bodies) and whether it is paused.
#[derive(Clone, Debug, Default)]
pub struct Held {
    pub items: Vec<Value>,
    pub paused: bool,
}

fn file_of(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir"))).join("lab").join("queue.json")
}

impl Held {
    /// LabQueue's constructor: queue.json, an entry left running marked done.
    pub fn load(cfg: &Value) -> Held {
        let saved = std::fs::read_to_string(file_of(cfg)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(json!({}));
        let mut items = match get(&saved, "items") {
            Some(Value::Array(a)) => a.clone(),
            _ => vec![],
        };
        for x in items.iter_mut() {
            if get(x, "state") == Some(&json!("running")) {
                x["state"] = json!("done");
                x["note"] = json!("Bob closed while it ran; its report says how far it got.");
            }
        }
        Held { items, paused: get(&saved, "paused") == Some(&json!(true)) }
    }

    /// save: the newest 60 entries and the pause, one space, through a .part file.
    pub fn save(&self, cfg: &Value) {
        let kept = &self.items[self.items.len().saturating_sub(QUEUE_MAX * 2)..];
        let _ = write_json(&file_of(cfg), &json!({ "items": kept, "paused": self.paused }));
    }

    /// view: the entries without their bodies.
    pub fn view(&self) -> Value {
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|x| {
                let mut x = x.clone();
                if let Some(o) = x.as_object_mut() {
                    o.shift_remove("body");
                }
                x
            })
            .collect();
        json!({ "paused": self.paused, "items": items })
    }

    fn state_is(x: &Value, s: &str) -> bool {
        get(x, "state") == Some(&json!(s))
    }

    /// add. Err is what Node throws.
    pub fn add(&mut self, kind: &str, body: Option<&Value>, label: &str, idle: bool, now: f64) -> Result<(), String> {
        if !QUEUE_KINDS.contains(&kind) {
            return Err("That kind of job can't go in the queue.".into());
        }
        if self.items.iter().filter(|x| Self::state_is(x, "waiting")).count() >= QUEUE_MAX {
            return Err(format!("The queue holds up to {QUEUE_MAX} jobs. Let some run first."));
        }
        let mut clean = if truthy(body) { body.cloned().unwrap_or(Value::Null) } else { json!({}) };
        if let Some(o) = clean.as_object_mut() {
            o.shift_remove("unload");
        }
        let rand: String = crate::agent::live::random_bytes(4).iter().map(|b| char::from_digit(u32::from(*b % 36), 36).unwrap_or('0')).collect();
        let id = format!("q-{}-{rand}", crate::helpers::base36(now as u64));
        let label = clip_text(label, 120);
        let mut x = Map::new();
        x.insert("id".into(), json!(id));
        x.insert("kind".into(), json!(kind));
        x.insert("label".into(), json!(if label.is_empty() { kind.to_string() } else { label }));
        x.insert("state".into(), json!("waiting"));
        x.insert("at".into(), js::num(now));
        if idle {
            x.insert("idle".into(), json!(true));
        }
        x.insert("body".into(), clean);
        self.items.push(Value::Object(x));
        Ok(())
    }

    /// remove: every entry with this id but a running one.
    pub fn remove(&mut self, id: &str) {
        self.items.retain(|x| get(x, "id") != Some(&json!(id)) || Self::state_is(x, "running"));
    }

    /// clearDone: only the waiting and running entries stay.
    pub fn clear_done(&mut self) {
        self.items.retain(|x| Self::state_is(x, "waiting") || Self::state_is(x, "running"));
    }

    /// move: one place up (by < 0) or down, between two waiting entries. False when nothing moved.
    pub fn move_by(&mut self, id: &str, by: f64) -> bool {
        let Some(i) = self.items.iter().position(|x| get(x, "id") == Some(&json!(id))) else { return false };
        let j = if by < 0.0 { i.checked_sub(1) } else { Some(i + 1) };
        let Some(j) = j.filter(|j| *j < self.items.len()) else { return false };
        if !Self::state_is(&self.items[j], "waiting") || !Self::state_is(&self.items[i], "waiting") {
            return false;
        }
        self.items.swap(i, j);
        true
    }
}

// ---------------------------------------------------------------- the route

/// POST /api/lab/queue { add: { kind, body, label } | remove | move, by | pause | clear }: { queue }. Errors answer 400
/// with Node's words. After an add, the queue looks once; that look runs before the answer goes back (Node starts it
/// and answers without waiting), and the answer is the queue as it was before the look either way.
pub fn queue_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let bd = body(c);
    let lab = &b.lab;
    let add = get(&bd, "add").filter(|a| truthy(Some(a)));
    let out = if let Some(a) = add {
        let kind = if truthy(get(a, "kind")) { js::string(get(a, "kind")) } else { String::new() };
        let label = if truthy(get(a, "label")) { js::string(get(a, "label")) } else { String::new() };
        let now = js::now_ms().floor();
        let done = lab.with_queue(&cfg, |q| {
            q.add(&kind, get(a, "body"), &label, false, now)?;
            q.save(&cfg);
            Ok::<Value, String>(q.view())
        });
        match done {
            Ok(v) => {
                lab.broadcast(b, json!({ "type": "lab-queue", "queue": v }));
                v
            }
            Err(e) => return Reply::err(400, &e),
        }
    } else if truthy(get(&bd, "remove")) {
        let id = js::string(get(&bd, "remove"));
        lab.with_queue(&cfg, |q| {
            q.remove(&id);
            q.save(&cfg);
            q.view()
        })
    } else if truthy(get(&bd, "move")) {
        let id = js::string(get(&bd, "move"));
        let by = js::number(get(&bd, "by"));
        let by = if by == 0.0 || by.is_nan() { 1.0 } else { by };
        lab.with_queue(&cfg, |q| {
            if q.move_by(&id, by) {
                q.save(&cfg);
            }
            q.view()
        })
    } else if let Some(Value::Bool(on)) = get(&bd, "pause") {
        let v = lab.with_queue(&cfg, |q| {
            q.paused = *on;
            q.save(&cfg);
            q.view()
        });
        lab.broadcast(b, json!({ "type": "lab-queue", "queue": v }));
        v
    } else if truthy(get(&bd, "clear")) {
        lab.with_queue(&cfg, |q| {
            q.clear_done();
            q.save(&cfg);
            q.view()
        })
    } else {
        lab.with_queue(&cfg, |q| q.view())
    };
    if add.is_some() {
        let _ = tick(b);
    }
    Reply::ok(json!({ "queue": out }))
}

// ---------------------------------------------------------------- one look

/// Bob is answering someone: a turn running or waiting on the chat desk, or the model shop busy. With the chat desk
/// not running in Rust (the agent group off), Rust can't see Bob's chats, and only the shop counts.
fn busy(b: &Brain) -> bool {
    b.agent.get().is_some_and(|d| d.busy()) || b.shop.get().is_some_and(|s| !s.job().is_null())
}

/// Bob has been quiet QUIET_MIN minutes (brain.lastActivity). Without the chat desk nothing counts the quiet, so an
/// entry that waits for it keeps waiting.
fn idle(b: &Brain) -> bool {
    b.agent.get().is_some_and(|d| d.quiet_for(QUIET_MIN * 60_000))
}

/// The starter for a kind: the same request the page's Start button sends, with `unload`.
fn start(b: &Brain, kind: &str, body: &Value) -> Result<Value, String> {
    let mut x = js::spread(Some(body));
    x.insert("unload".into(), json!(true));
    let x = Value::Object(x);
    let r = match kind {
        "challenge" => crate::lab_challenge::start(b, &Call::post("/api/lab/challenge", x)),
        "ladder" => crate::lab_ladder::start(b, &Call::post("/api/lab/ladder", x)),
        "watch" => Reply::err(501, WATCH_NOT_PORTED),
        "make" => crate::lab_run::start(b, &Call::post("/api/lab/start", x)),
        "home" => crate::lab_home_run::home_start(b, &Call::post("/api/lab/home/start", x)),
        "fit" => crate::lab_fit::start(b, &Call::post("/api/lab/fit", x)),
        _ => return Err("this.starters[next.kind] is not a function".into()),
    };
    if r.status != 200 {
        return Err(js::string_or_empty(get(&r.body, "error")));
    }
    Ok(r.body)
}

/// tick: finish the running entry when its job ended, then start the next one when everything is quiet. Answers
/// what it did: 'running', 'wait', 'empty', or the started entry's state ('running' or 'failed').
pub fn tick(b: &Brain) -> &'static str {
    let lab = &b.lab;
    let _one = lab.queue_ticking();
    let cfg = b.cfg();
    let running = lab.with_queue(&cfg, |q| q.items.iter().find(|x| Held::state_is(x, "running")).map(|x| js::string_or_empty(get(x, "runId"))));
    if let Some(run_id) = running {
        if lab.job().is_some_and(|j| j.id == run_id) {
            return "running";
        }
        let r = lab.runs(&cfg).into_iter().find(|x| get(x, "id") == Some(&json!(run_id)));
        let v = lab.with_queue(&cfg, |q| {
            if let Some(run) = q.items.iter_mut().find(|x| Held::state_is(x, "running")) {
                let done = r.as_ref().is_some_and(|r| get(r, "state") == Some(&json!("done")));
                run["state"] = json!(if done { "done" } else { "failed" });
                if let Some(r) = r.as_ref().filter(|_| !done) {
                    let why = if truthy(get(r, "error")) { get(r, "error") } else { get(r, "state") };
                    run["note"] = json!(clip(why, 200));
                }
            }
            q.save(&cfg);
            q.view()
        });
        lab.broadcast(b, json!({ "type": "lab-queue", "queue": v }));
    }
    let paused = lab.with_queue(&cfg, |q| q.paused);
    if paused || lab.busy() || cfg.get("session") == Some(&json!("light")) || busy(b) {
        return "wait";
    }
    let next = lab.with_queue(&cfg, |q| q.items.iter().position(|x| Held::state_is(x, "waiting")).map(|i| (i, q.items[i].clone())));
    let Some((i, next)) = next else { return "empty" };
    if get(&next, "idle") == Some(&json!(true)) && !idle(b) {
        return "wait";
    }
    let now = js::now_ms().floor();
    lab.with_queue(&cfg, |q| {
        q.items[i]["state"] = json!("running");
        q.items[i]["started"] = js::num(now);
        q.save(&cfg);
    });
    let kind = js::string_or_empty(get(&next, "kind"));
    let out = start(b, &kind, get(&next, "body").unwrap_or(&json!({}))).and_then(|out| {
        let started = get(&out, "started").filter(|s| truthy(Some(s)));
        match started {
            Some(s) => Ok(get(s, "id").cloned().unwrap_or(Value::Null)),
            None => Err(if truthy(get(&out, "error")) { js::string(get(&out, "error")) } else { "It didn't start.".into() }),
        }
    });
    let (state, v) = lab.with_queue(&cfg, |q| {
        // The entry is found again by its id: a remove can't take a running entry, so it is still there.
        let id = get(&next, "id").cloned();
        let x = q.items.iter_mut().find(|x| get(x, "id").cloned() == id && Held::state_is(x, "running"));
        let state = match (x, &out) {
            (Some(x), Ok(run_id)) => {
                x["runId"] = run_id.clone();
                "running"
            }
            (Some(x), Err(e)) => {
                x["state"] = json!("failed");
                x["note"] = json!(clip_text(e, 200));
                "failed"
            }
            (None, _) => "failed",
        };
        q.save(&cfg);
        (state, q.view())
    });
    lab.broadcast(b, json!({ "type": "lab-queue", "queue": v }));
    state
}

// ---------------------------------------------------------------- the check after engine updates (lab-recheck.js)

pub const DROP_POINTS: f64 = 5.0;
pub const DROP_SPEED: f64 = 0.1;

fn recheck_file(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir"))).join("lab").join("recheck.json")
}

/// rowFor: the scoreboard's row for a brain, by its id, or by its name for scores made before ids were kept.
fn row_for<'a>(rows: &'a [Value], brain: &Value) -> Option<&'a Value> {
    rows.iter().find(|r| truthy(get(r, "brainId")) && get(r, "brainId") == get(brain, "id")).or_else(|| rows.iter().find(|r| get(r, "name") == get(brain, "name")))
}

/// quizOf: the quick quiz's score, speed and wobble on a row, unless that score is from before an update.
fn quiz_of(row: Option<&Value>) -> Value {
    let Some(row) = row else { return Value::Null };
    let quiz = js::at(row, &["scores", "quiz"]);
    let old = get(row, "old").and_then(Value::as_array).is_some_and(|o| o.contains(&json!("quiz")));
    if quiz.is_none_or(Value::is_null) || old {
        return Value::Null;
    }
    let or_null = |v: Option<&Value>| v.cloned().unwrap_or(Value::Null);
    json!({ "score": quiz, "tps": or_null(get(row, "tps")), "wobble": or_null(js::at(row, &["wobble", "quiz"])) })
}

/// dropLine: what changed, in words, or '' when nothing dropped by more than luck.
pub fn drop_line(name: &str, before: &Value, after: &Value, engine: &str) -> String {
    if !truthy(Some(before)) || !truthy(Some(after)) {
        return String::new();
    }
    let n = |v: &Value, k: &str| js::number(get(v, k));
    let w = |v: &Value| if truthy(get(v, "wobble")) { n(v, "wobble") } else { 0.0 };
    let luck = DROP_POINTS.max(w(before)).max(w(after));
    let mut out = vec![];
    if n(before, "score") - n(after, "score") > luck {
        out.push(format!("the Lab test went from {} to {}", js::string(get(before, "score")), js::string(get(after, "score"))));
    }
    if truthy(get(before, "tps")) && truthy(get(after, "tps")) && (n(before, "tps") - n(after, "tps")) / n(before, "tps") > DROP_SPEED {
        out.push(format!("speed went from {} to {} words a second", js::string(get(before, "tps")), js::string(get(after, "tps"))));
    }
    if out.is_empty() {
        return String::new();
    }
    let eng = if engine.is_empty() { String::new() } else { format!(" ({engine})") };
    format!("\u{1f9ea} After the engine update{eng}, {name} slipped: {}. Settings, Engines has Go back if you'd rather the old build.", out.join(", and "))
}

/// recheckTick: one look, after each of the queue's. Answers what it did: 'off', 'same', 'baseline', 'queued',
/// 'waiting', 'checked', 'nobrain'.
pub fn recheck_tick(b: &Brain) -> &'static str {
    let cfg = b.cfg();
    if cfg.get("labRecheck") != Some(&json!(true)) {
        return "off";
    }
    let v = crate::lab_view::engine_view(&cfg, &b.machine);
    let version = if truthy(get(&v, "version")) { format!("{} {}", js::string(get(&v, "name")), js::string(get(&v, "version"))) } else { String::new() };
    let engine = version.clone();
    let main_id = js::at(&cfg, &["models", "bob"]).cloned().unwrap_or(Value::Null);
    let rows = crate::lab_view::scoreboard(&cfg);
    let file = recheck_file(&cfg);
    let st = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(json!({}));
    let spread = |extra: &[(&str, Value)]| {
        let mut o = js::spread(Some(&st));
        for (k, x) in extra {
            o.insert((*k).into(), x.clone());
        }
        Value::Object(o)
    };
    if let Some(p) = get(&st, "pending").filter(|p| truthy(Some(p))) {
        let item = b.lab.with_queue(&cfg, |q| q.items.iter().find(|x| get(x, "id") == get(p, "queueId")).cloned());
        if item.as_ref().is_some_and(|x| Held::state_is(x, "waiting") || Held::state_is(x, "running")) {
            return "waiting";
        }
        let brain = crate::lab::lab_brains(&cfg, &b.machine).into_iter().find(|x| get(x, "id") == get(p, "brainId"));
        let after = brain.as_ref().map(|br| quiz_of(row_for(&rows, br))).unwrap_or(Value::Null);
        let ran = item.as_ref().is_some_and(|x| Held::state_is(x, "done")) && truthy(Some(&after));
        let pv = |k: &str| get(p, k).cloned().unwrap_or(Value::Null);
        let line = if ran { drop_line(&js::string(get(p, "name")), &pv("before"), &after, &js::string(get(p, "engine"))) } else { String::new() };
        let mut last = Map::new();
        last.insert("name".into(), pv("name"));
        last.insert("engine".into(), pv("engine"));
        last.insert("before".into(), pv("before"));
        last.insert("after".into(), if ran { after } else { Value::Null });
        last.insert("when".into(), json!(js::iso_time(js::now_ms())[..10]));
        last.insert("warn".into(), json!(line));
        if !ran {
            let note = item.as_ref().and_then(|x| get(x, "note")).filter(|n| truthy(Some(n))).cloned().unwrap_or(json!("The check didn't finish."));
            last.insert("note".into(), note);
        }
        let mut out = Map::new();
        if let Some(ver) = get(&st, "version") {
            out.insert("version".into(), ver.clone());
        }
        out.insert("last".into(), Value::Object(last));
        let _ = write_json(&file, &Value::Object(out));
        if !line.is_empty() {
            b.lab.broadcast(b, json!({ "type": "lab-recheck", "text": line }));
        }
        return "checked";
    }
    if version.is_empty() {
        return "same";
    }
    if !truthy(get(&st, "version")) {
        let _ = write_json(&file, &spread(&[("version", json!(version))]));
        return "baseline";
    }
    if get(&st, "version") == Some(&json!(version)) {
        return "same";
    }
    let Some(brain) = crate::lab::lab_brains(&cfg, &b.machine).into_iter().find(|x| get(x, "id") == Some(&main_id)) else {
        let _ = write_json(&file, &spread(&[("version", json!(version))]));
        return "nobrain";
    };
    let before = quiz_of(row_for(&rows, &brain));
    let name = js::string(get(&brain, "name"));
    let now = js::now_ms().floor();
    let added = b.lab.with_queue(&cfg, |q| {
        let r = q.add("challenge", Some(&json!({ "challenge": { "from": brain["id"], "packs": ["quiz"] } })), &format!("Check {name} after the engine update"), true, now);
        if r.is_ok() {
            q.save(&cfg);
        }
        r.map(|_| (q.view(), q.items.last().and_then(|x| get(x, "id")).cloned()))
    });
    // Node's queue.add throws when the queue is full; the timer's catch swallows it and nothing is written.
    let Ok((v, queue_id)) = added else { return "wait" };
    b.lab.broadcast(b, json!({ "type": "lab-queue", "queue": v }));
    let pending = json!({ "queueId": queue_id.unwrap_or(Value::Null), "brainId": brain["id"], "name": brain["name"], "engine": engine, "before": before });
    let _ = write_json(&file, &spread(&[("version", json!(version)), ("pending", pending)]));
    "queued"
}

// ---------------------------------------------------------------- the timer

static TIMERS: AtomicUsize = AtomicUsize::new(0);

/// How many queue timers run now (tests check that one ends with its brain).
pub fn timers() -> usize {
    TIMERS.load(Ordering::SeqCst)
}

/// server.js lab.queue.start(): a look every 20 seconds, then the engine-update check, while the brain runs. Started
/// once per Lab.
pub fn start_timer(b: &Brain) {
    start_timer_every(b, TICK);
}

/// The timer with its own pace (tests).
pub fn start_timer_every(b: &Brain, every: Duration) {
    if !b.lab.arm_queue_timer() {
        return;
    }
    let weak = b.lab.downgrade();
    // The thread keeps everything of the brain but the Lab, which it holds weakly: a brain that stops ends it.
    let parts = Brain { lab: Default::default(), ..b.twin() };
    TIMERS.fetch_add(1, Ordering::SeqCst);
    struct Count;
    impl Drop for Count {
        fn drop(&mut self) {
            TIMERS.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let spawned = std::thread::Builder::new().name("lab-queue".into()).spawn(move || {
        let _count = Count;
        let mut next = Instant::now() + every;
        loop {
            std::thread::sleep(next.saturating_duration_since(Instant::now()).min(Duration::from_millis(200)));
            let Some(lab) = weak.upgrade() else { return };
            if Instant::now() < next {
                continue;
            }
            let b = Brain { lab, ..parts.twin() };
            // Node's timer swallows whatever a look throws; a panic in one look ends only that look.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                tick(&b);
                recheck_tick(&b);
            }));
            next = Instant::now() + every;
        }
    });
    if spawned.is_err() {
        TIMERS.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_moving_and_clearing() {
        let mut q = Held::default();
        assert_eq!(q.add("bake", None, "", false, 1.0), Err("That kind of job can't go in the queue.".into()));
        q.add("challenge", Some(&json!({ "challenge": { "from": "x" }, "unload": true })), "  First\r\nline ", false, 1000.0).unwrap();
        q.add("ladder", Some(&json!(0)), "", true, 2000.0).unwrap();
        assert_eq!(q.items[0]["label"], json!("First line"));
        assert_eq!(q.items[0]["body"], json!({ "challenge": { "from": "x" } }));
        assert_eq!((q.items[1]["label"].clone(), q.items[1]["body"].clone(), q.items[1]["idle"].clone()), (json!("ladder"), json!({}), json!(true)));
        assert!(q.items[0]["id"].as_str().unwrap().starts_with("q-rs-"));
        let (a, b) = (js::string(q.items[0].get("id")), js::string(q.items[1].get("id")));
        assert!(!q.move_by(&a, -1.0));
        assert!(q.move_by(&a, 1.0));
        assert_eq!(js::string(q.items[0].get("id")), b);
        q.items[0]["state"] = json!("running");
        assert!(!q.move_by(&a, -1.0), "a running entry doesn't move");
        q.remove(&b);
        assert_eq!(q.items.len(), 2, "a running entry isn't removed");
        q.items[1]["state"] = json!("failed");
        q.clear_done();
        assert_eq!(q.items.len(), 1);
        for _ in 0..QUEUE_MAX {
            q.add("challenge", None, "", false, 1.0).unwrap();
        }
        assert_eq!(q.add("challenge", None, "", false, 1.0), Err("The queue holds up to 30 jobs. Let some run first.".into()));
        assert!(q.view()["items"][0].get("body").is_none());
    }

    #[test]
    fn what_a_drop_says() {
        let before = json!({ "score": 80, "tps": 20, "wobble": 2 });
        assert_eq!(drop_line("Bob", &before, &json!({ "score": 77, "tps": 19 }), "x"), "");
        assert_eq!(
            drop_line("Bob", &before, &json!({ "score": 70, "tps": 15, "wobble": null }), "Brain Engine 7"),
            "\u{1f9ea} After the engine update (Brain Engine 7), Bob slipped: the Lab test went from 80 to 70, and speed went from 20 to 15 words a second. Settings, Engines has Go back if you'd rather the old build."
        );
        assert_eq!(drop_line("Bob", &Value::Null, &before, ""), "");
    }
}
