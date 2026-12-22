// Lend and borrow a brain over the Mesh (Bob's share-brains.js: "Lend my brain", "Borrow a brain"). Both halves are
// off unless switched on in Settings, Mesh.
//
// Lend: another of your devices may ask this computer to think one quick reply. Only through the door (Tailscale or this
// home network, the passcode's cookie; core/src/door.rs), and only words in, words and tool calls out: nothing runs
// here, the tools, files and cards stay with the device that asked, and nothing is kept (the lent reply isn't saved or
// logged with its words). A computer that is gaming or busy with its own job says no, and the asker thinks for itself.
// The Quick brain only, never a big one.
//   GET  /api/lend/hello  -> { protocol, lend, busy?, brain, ctx, speed, device, version, takesJobs, jobs, name, ts, home, room? }
//   POST /api/lend/chat { protocol, from, messages, tools } -> server-sent events:
//        { type: loading } ... { type: brain, label } { type: token, text } ... { type: done, reply: { content, tool_calls } }
//        or { type: error, error }; 409 { busy } when it says no, 400 { error } for a bad ask.
//
// Borrow: with Borrow a brain on, a Low effort reply with no pictures (while Gaming, or always, as Settings says) goes
// to the first of your devices that says yes and has room; none free, or one that fails part way, and this computer
// thinks it itself (agent/live.rs reply, through `Borrow`). A device that fails twice is skipped for an hour.
//
// Not here: whole jobs and checks for other devices (share-jobs.js, bob-net-check.js; the job-sharing thread), the
// graphics card (share-card.js). Hellos from those parts read this file's cache.

use crate::agent::live::{Borrow, Lent, LentFail};
use crate::js::{self, get, is_true};
use crate::mesh_link::{self, Device};
use crate::outside::Cut;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PROTOCOL: u32 = 1;
/// share-brains.js REPLY_ROOM: room left for the answer itself.
pub const REPLY_ROOM: usize = 1024;
const WARM_FOR: i64 = 10 * 60_000;
const GOOD_FOR: i64 = 30_000;
const DOWN_FOR: i64 = 60_000;
/// A lender that hasn't started answering by then is dropped for this reply (FIRST_WORD_MS), one that goes quiet
/// mid-answer too (QUIET_MS); "still loading" can't hold a reply past FIRST_WORD_MAX_MS.
pub const FIRST_WORD_MS: i64 = 12_000;
pub const QUIET_MS: i64 = 20_000;
pub const FIRST_WORD_MAX_MS: i64 = 45_000;
/// "still loading" this often until the first word.
pub const LIFE_MS: u64 = 4000;
/// Item 202: two failures in a row and a device is skipped for an hour. Saying busy is a polite no, not a failure.
pub const SKIP_AFTER: u32 = 2;
pub const SKIP_MS: i64 = 60 * 60_000;

/// roughTokens: about four characters a token.
pub fn rough_tokens(v: &Value) -> usize {
    v.to_string().len().div_ceil(4)
}

// ---------------------------------------------------------------- what this computer says when asked

/// lendOn: Lend my brain is on and the door is open.
pub fn lend_on(cfg: &Value, door_open: bool) -> bool {
    is_true(js::at(cfg, &["share", "lend"])) && door_open
}

/// The Quick brain lent out (brain.js lendDeps.quickBrain): the Small slot when its file is here, with up to 32K of
/// chat memory. None when there is none.
pub fn quick_brain(cfg: &Value, machine: &crate::config::Machine) -> Option<(String, u64)> {
    let sb = crate::status::session_brains(cfg);
    let m = js::string_or_empty(sb.get("small"));
    // brain-lanes.js runnable: its file can be found (any brain when the engine isn't Lamplight's).
    let look = crate::place::Look::with_caps(cfg, machine, crate::engine::Caps::default());
    let here = !m.is_empty() && (cfg["engine"] != "llamacpp" || look.gguf_of(&m).is_some());
    if !here {
        return None;
    }
    let (_, _, ctx) = crate::status::model_for(cfg, "bob");
    Some((m, ctx.filter(|c| *c > 0).map_or(32768, |c| (c as u64).min(32768))))
}

/// lendRefusal: why this computer won't lend right now, or "".
pub fn refusal(cfg: &Value, door_open: bool, lending: bool, working: bool, quick: bool) -> &'static str {
    if !lend_on(cfg, door_open) {
        "off"
    } else if crate::status::current_session(cfg)["id"] == "light" {
        "gaming"
    } else if lending || working {
        "busy"
    } else if !quick {
        "no brain"
    } else {
        ""
    }
}

/// What lending is doing now (brain.lending): who it thinks for.
#[derive(Default)]
pub struct Lending(Mutex<Option<String>>);

fn door_open(b: &Brain) -> bool {
    let d = crate::phone::door_conf(b);
    d.on && d.passcode.chars().count() >= 6
}

fn working(b: &Brain) -> bool {
    b.agent.get().is_some_and(|d| d.working_now())
}

/// helloFor: what a hello gets.
pub fn hello_for(b: &Brain) -> Value {
    let cfg = crate::mesh::cfg_with_saved_share(b);
    let open = door_open(b);
    let quick = quick_brain(&cfg, &b.machine);
    let why = refusal(&cfg, open, b.lenders.lending.0.lock().unwrap().is_some(), working(b), quick.is_some());
    let quick = if why.is_empty() { quick } else { None };
    let port = js::number(get(&cfg, "port")).max(0.0) as u64;
    let port = if port == 0 { 7777 } else { port };
    let takes = is_true(js::at(&cfg, &["share", "takeJobs"])) && open;
    let mut o = Map::new();
    o.insert("protocol".into(), json!(PROTOCOL));
    o.insert("lend".into(), json!(why != "off"));
    if !why.is_empty() && why != "off" {
        o.insert("busy".into(), json!(why));
    }
    o.insert("brain".into(), json!(quick.as_ref().map(|(m, _)| crate::agent::live::brain_label(m)).unwrap_or_default()));
    o.insert("ctx".into(), json!(quick.as_ref().map_or(0, |q| q.1)));
    o.insert("speed".into(), json!(0));
    o.insert("device".into(), json!("computer"));
    o.insert("version".into(), json!(crate::catalog::version_label()));
    o.insert("takesJobs".into(), json!(takes));
    o.insert("jobs".into(), json!(if takes { vec!["room", "chat"] } else { vec![] }));
    o.insert("jobsBusy".into(), json!(if takes { guest_refusal(b, &cfg) } else { "" }));
    o.insert("queue".into(), json!(b.agent.get().map_or(0, |d| d.queue_count())));
    o.insert("name".into(), json!(crate::mesh_pair::my_name(b)));
    o.insert("passAlong".into(), json!(is_true(js::at(&cfg, &["share", "passAlong"]))));
    o.insert("lendCard".into(), json!(crate::mesh_card::lend_on(&cfg, &crate::phone::door_conf(b).passcode)));
    o.insert("scut".into(), json!(is_true(js::at(&cfg, &["share", "scut"]))));
    let ts: Vec<String> = if open { crate::phone::tailscale_ips(b).into_iter().take(2).map(|ip| format!("{ip}:{port}")).collect() } else { vec![] };
    o.insert("ts".into(), json!(ts));
    let home: Vec<String> = if crate::mesh::home_on(&cfg) && open { crate::mesh::home_ips(b).into_iter().take(4).map(|m| format!("{}:{port}", m.address)).collect() } else { vec![] };
    o.insert("home".into(), json!(home));
    // Which kinds of link this computer has (Check links), for the other device's own check.
    if let Some(l) = crate::mesh_check::hello(b) {
        o.insert("links".into(), l);
    }
    // 1.5.137: graphics memory and RAM in GB, for the other device's model catalog (server.js myRoom).
    let hw = crate::models::hardware(&cfg, &b.machine);
    let integrated = b.machine.gpu.as_ref().is_some_and(|g| js::truthy(get(g, "integrated")));
    let vram = if integrated { b.machine.gpu.as_ref().map_or(0.0, |g| js::number(get(g, "reservedGraphicsGB"))) } else { js::number(get(&hw, "vramGB")) };
    let ram = js::number(get(&hw, "ramGB"));
    let (vram, ram) = (if vram.is_finite() { vram } else { 0.0 }, if ram.is_finite() { ram } else { 0.0 });
    if vram > 0.0 || ram > 0.0 {
        o.insert("room".into(), json!({ "vramGB": js::num(vram), "ramGB": js::num(ram) }));
    }
    Value::Object(o)
}

/// guestRefusal: why this computer won't take a whole job from another device now, or "".
fn guest_refusal(b: &Brain, cfg: &Value) -> &'static str {
    if crate::status::current_session(cfg)["id"] == "light" {
        return "gaming";
    }
    let (guests, waiting) = b.agent.get().map_or((0, 0), |d| d.guest_counts());
    if guests >= 2 || waiting >= 3 {
        "busy"
    } else {
        ""
    }
}

/// cleanLendRequest: plain chat messages and tool definitions only; pictures never travel.
pub fn clean_lend_request(b: &Value) -> Result<(Vec<Value>, Vec<Value>), &'static str> {
    let id_ok = |s: &str| (1..=80).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c));
    let all: Vec<Value> = js::concat_list(get(b, "messages"));
    let from = all.len().saturating_sub(200);
    let mut messages = Vec::new();
    for m in &all[from..] {
        let role = js::string_or_empty(get(m, "role"));
        if !["system", "user", "assistant", "tool"].contains(&role.as_str()) {
            continue;
        }
        let content = match get(m, "content") {
            Some(Value::String(s)) => js::slice(s, 60000),
            _ => String::new(),
        };
        let mut o = json!({ "role": role, "content": content });
        if role == "assistant" {
            if let Some(calls) = get(m, "tool_calls").and_then(Value::as_array) {
                o["tool_calls"] = Value::Array(
                    calls
                        .iter()
                        .take(16)
                        .map(|c| {
                            let mut x = json!({ "function": { "name": js::slice(&js::string_or_empty(c.pointer("/function/name")), 80), "arguments": c.pointer("/function/arguments").filter(|a| a.is_object()).cloned().unwrap_or(json!({})) } });
                            if let Some(id) = get(c, "id").and_then(Value::as_str).filter(|i| id_ok(i)) {
                                x["id"] = json!(id);
                            }
                            x
                        })
                        .collect(),
                );
            }
        }
        if role == "tool" {
            if let Some(n) = get(m, "tool_name").filter(|v| js::truthy(Some(v))) {
                o["tool_name"] = json!(js::slice(&js::string(Some(n)), 80));
            }
            if let Some(id) = get(m, "tool_call_id").and_then(Value::as_str).filter(|i| id_ok(i)) {
                o["tool_call_id"] = json!(id);
            }
        }
        messages.push(o);
    }
    let tools: Vec<Value> = js::concat_list(get(b, "tools"))
        .into_iter()
        .take(128)
        .filter(|t| get(t, "type") == Some(&json!("function")) && id_ok(&js::string_or_empty(t.pointer("/function/name"))))
        .collect();
    if !messages.iter().any(|m| m["role"] == "user") {
        return Err("no question");
    }
    if json!({ "messages": messages, "tools": tools }).to_string().len() > 900_000 {
        return Err("too big");
    }
    Ok((messages, tools))
}

/// The engine side of a lent reply, so tests can pass a fake: load the brain, then stream one reply.
pub trait Think: Send + Sync {
    fn load(&self, model: &str, ctx: u64) -> Result<(), String>;
    /// One reply: tokens as they come, then { content, tool_calls } with arguments as objects.
    fn reply(&self, model: &str, ctx: u64, messages: &[Value], tools: &[Value], stop: &AtomicBool, on: &mut dyn FnMut(&str)) -> Result<Value, String>;
}

/// The real one: the desk's engine link.
pub struct DeskThink(pub Brain);

impl Think for DeskThink {
    fn load(&self, model: &str, ctx: u64) -> Result<(), String> {
        self.0.desk().link().ensure(model, Some(ctx), &mut |_, _| {})
    }
    fn reply(&self, model: &str, ctx: u64, messages: &[Value], tools: &[Value], stop: &AtomicBool, on: &mut dyn FnMut(&str)) -> Result<Value, String> {
        let cfg = self.0.cfg();
        let ask = crate::agent::request::Ask {
            model,
            messages,
            tools,
            loaded_ctx: Some(ctx),
            think: crate::agent::request::Think::Off,
            coding: false,
            one_slot: crate::agent::request::one_slot(&cfg),
            lc: cfg.get("llamacpp"),
            presets: cfg.get("qwenPresets"),
        };
        let body = crate::agent::request::body(&ask).map_err(|e| format!("{e:?}"))?;
        let link = self.0.desk().link();
        let got = crate::agent::stream::chat_seen(link.port(), &body.to_string(), &link.wait(), stop, on, &mut |_| {}).map_err(|e| format!("{e:?}"))?;
        let calls: Vec<Value> = got
            .calls
            .iter()
            .map(|(_, name, raw)| json!({ "function": { "name": name, "arguments": serde_json::from_str::<Value>(raw).ok().filter(Value::is_object).unwrap_or(json!({})) } }))
            .collect();
        let mut r = json!({ "content": got.content });
        if !calls.is_empty() {
            r["tool_calls"] = Value::Array(calls);
        }
        Ok(r)
    }
}

/// POST /api/lend/chat on a brain, with a way to think.
pub fn lend_chat(b: &Brain, c: &Call, think: Arc<dyn Think>) -> Reply {
    let body = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let cfg = crate::mesh::cfg_with_saved_share(b);
    let quick = quick_brain(&cfg, &b.machine);
    let why = refusal(&cfg, door_open(b), b.lenders.lending.0.lock().unwrap().is_some(), working(b), quick.is_some());
    if !why.is_empty() {
        return Reply { status: 409, ..Reply::ok(json!({ "busy": why })) };
    }
    let (messages, tools) = match clean_lend_request(&body) {
        Ok(x) => x,
        Err(e) => return Reply::err(400, e),
    };
    let Some((model, room)) = quick else { return Reply { status: 409, ..Reply::ok(json!({ "busy": "no brain" })) } };
    if rough_tokens(&json!({ "messages": messages, "tools": tools })) + REPLY_ROOM > room as usize {
        return Reply { status: 409, ..Reply::ok(json!({ "busy": "too long", "ctx": room })) };
    }
    let who = {
        let f = js::string_or_empty(get(&body, "from"));
        let f = crate::mesh::clean_name(Some(&json!(f)));
        if f.is_empty() {
            "another device".to_string()
        } else {
            f
        }
    };
    *b.lenders.lending.0.lock().unwrap() = Some(who.clone());
    crate::chat_writes::broadcast(b, json!({ "type": "lending", "on": true, "for": who }));
    let me = b.twin();
    Reply::stream("text/event-stream", move |w| {
        let stop = Arc::new(AtomicBool::new(false));
        let t0 = std::time::Instant::now();
        let mut send = |ev: Value| -> bool { w(format!("data: {ev}\n\n").into_bytes()) };
        if !send(json!({ "type": "loading" })) {
            stop.store(true, Ordering::SeqCst);
        }
        // "still loading" every few seconds until the first word.
        let first = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        {
            let (first, stop, tx) = (first.clone(), stop.clone(), tx.clone());
            std::thread::spawn(move || {
                while !first.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(LIFE_MS));
                    if first.load(Ordering::SeqCst) || tx.send(json!({ "type": "loading" })).is_err() {
                        break;
                    }
                }
            });
        }
        let worker = {
            let (stop, first, tx, model) = (stop.clone(), first.clone(), tx.clone(), model.clone());
            std::thread::spawn(move || {
                if let Err(e) = think.load(&model, room) {
                    let _ = tx.send(json!({ "type": "error", "error": js::slice(&e, 200) }));
                    return;
                }
                let _ = tx.send(json!({ "type": "brain", "label": crate::agent::live::brain_label(&model) }));
                let mut on = |t: &str| {
                    first.store(true, Ordering::SeqCst);
                    let _ = tx.send(json!({ "type": "token", "text": t }));
                };
                match think.reply(&model, room, &messages, &tools, &stop, &mut on) {
                    Ok(r) => {
                        let _ = tx.send(json!({ "type": "done", "reply": r }));
                    }
                    Err(e) => {
                        let _ = tx.send(json!({ "type": "error", "error": if stop.load(Ordering::SeqCst) { "stopped".into() } else { js::slice(&e, 200) } }));
                    }
                }
            })
        };
        drop(tx);
        let mut ok = false;
        for ev in rx {
            let end = ev["type"] == "done" || ev["type"] == "error";
            if ev["type"] == "done" {
                ok = true;
            }
            if !send(ev) {
                // The asker gave up (too slow, or its owner pressed Stop): stop thinking.
                stop.store(true, Ordering::SeqCst);
            }
            if end {
                break;
            }
        }
        first.store(true, Ordering::SeqCst);
        stop.store(true, Ordering::SeqCst);
        let _ = worker.join();
        if ok {
            crate::logbook::log(&me.cfg(), "lend", &format!("thought a reply for {who} in {:.1} s", t0.elapsed().as_secs_f64()));
        }
        *me.lenders.lending.0.lock().unwrap() = None;
        crate::chat_writes::broadcast(&me, json!({ "type": "lending", "on": false, "for": who }));
    })
}

// ---------------------------------------------------------------- asking other devices

/// share-brains.js Lenders: what each device last said, which ones think for this computer now, and their failures.
#[derive(Default)]
pub struct Lenders {
    state: Mutex<HashMap<String, Value>>,
    in_use: Mutex<HashMap<String, i64>>,
    live: Mutex<HashMap<String, String>>,
    /// This computer lending its own brain right now.
    pub lending: Lending,
}

fn now() -> i64 {
    js::now_ms() as i64
}

/// cleanAbilities: what a device says it can do, kept to known shapes and sizes.
pub fn clean_abilities(j: &Value) -> Map<String, Value> {
    let n = |x: Option<&Value>, max: f64| {
        let v = js::number(x);
        if v.is_finite() && v > 0.0 {
            v.min(max)
        } else {
            0.0
        }
    };
    let mut out = Map::new();
    out.insert("ctx".into(), js::num(n(get(j, "ctx"), 1_048_576.0)));
    out.insert("speed".into(), js::num(n(get(j, "speed"), 1000.0)));
    let takes = is_true(get(j, "takesJobs"));
    out.insert("takesJobs".into(), json!(takes));
    const NEEDS: &[&str] = &["pictures", "video", "music", "sfx", "model3d", "web", "think", "room", "chat"];
    let jobs: Vec<Value> = if takes { js::concat_list(get(j, "jobs")).into_iter().filter(|x| x.as_str().is_some_and(|s| NEEDS.contains(&s))).collect() } else { vec![] };
    out.insert("jobs".into(), Value::Array(jobs));
    out.insert("jobsBusy".into(), json!(get(j, "jobsBusy").and_then(Value::as_str).map(|s| js::slice(s, 40)).unwrap_or_default()));
    out.insert("queue".into(), js::num(n(get(j, "queue"), 999.0)));
    for k in ["passAlong", "lendCard", "scut"] {
        out.insert(k.into(), json!(is_true(get(j, k))));
    }
    if let Some(r) = get(j, "room").filter(|r| r.is_object()) {
        let (v, ram) = (n(get(r, "vramGB"), 4096.0), n(get(r, "ramGB"), 16384.0));
        if v > 0.0 || ram > 0.0 {
            out.insert("room".into(), json!({ "vramGB": js::num(v), "ramGB": js::num(ram) }));
        }
    }
    if let Some(r) = get(j, "review").filter(|r| r.is_object() && js::truthy(get(r, "brain"))) {
        out.insert("review".into(), json!({ "brain": js::slice(&js::string_or_empty(get(r, "brain")), 60), "ctx": js::num(n(get(r, "ctx"), 1_048_576.0)), "gb": js::num(n(get(r, "gb"), 1024.0)) }));
    }
    if let Some(name) = Some(crate::mesh::clean_name(get(j, "name"))).filter(|s| !s.is_empty()) {
        out.insert("hisName".into(), json!(name));
    }
    out
}

impl Lenders {
    pub fn view(&self, address: &str) -> Option<Value> {
        self.state.lock().unwrap().get(address).cloned()
    }

    fn skipped(&self, address: &str) -> bool {
        self.state.lock().unwrap().get(address).is_some_and(|s| js::number(get(s, "skipUntil")) > now() as f64)
    }

    fn strike(&self, address: &str) {
        let mut st = self.state.lock().unwrap();
        let s = st.entry(address.to_string()).or_insert_with(|| json!({ "ok": false, "at": now() }));
        let k = js::number(get(s, "strikes")) as u32 + 1;
        if k >= SKIP_AFTER {
            s["strikes"] = json!(0);
            s["skipUntil"] = json!(now() + SKIP_MS);
        } else {
            s["strikes"] = json!(k);
        }
    }

    fn cleared(&self, address: &str) {
        if let Some(s) = self.state.lock().unwrap().get_mut(address) {
            s["strikes"] = json!(0);
            s["skipUntil"] = json!(0);
        }
    }

    fn busy_here(&self, address: &str) -> bool {
        self.in_use.lock().unwrap().get(address).is_some_and(|t| *t > now())
    }

    fn hold(&self, address: &str, ms: i64) {
        self.in_use.lock().unwrap().insert(address.to_string(), now() + ms);
    }

    /// Whether a device is thinking for this computer now (for the Mesh list).
    pub fn live(&self, address: &str) -> Option<String> {
        self.live.lock().unwrap().get(address).cloned()
    }

    fn mark_down(&self, address: &str, why: &str, failed: bool) {
        {
            let mut st = self.state.lock().unwrap();
            let s = st.entry(address.to_string()).or_insert_with(|| json!({}));
            s["ok"] = json!(false);
            s["why"] = json!(why);
            s["at"] = json!(now());
        }
        if failed {
            self.strike(address);
        }
    }

    fn note(&self, address: &str, m: Value) {
        let mut st = self.state.lock().unwrap();
        let s = st.entry(address.to_string()).or_insert_with(|| json!({ "ok": true, "at": now() }));
        let mut measured = s.get("measured").cloned().unwrap_or(json!({}));
        for (k, v) in m.as_object().cloned().unwrap_or_default() {
            measured[k] = v;
        }
        s["measured"] = measured;
    }

    /// hello: is this device there and willing? Remembered 30 seconds when yes, a minute when no.
    pub fn hello(&self, link: &mesh_link::Link, d: &Device, force: bool) -> Value {
        if let Some(s) = self.view(&d.address) {
            let age = now() - js::number(get(&s, "at")) as i64;
            if !force && age < if is_true(get(&s, "ok")) { GOOD_FOR } else { DOWN_FOR } {
                return s;
            }
        }
        let t0 = std::time::Instant::now();
        let cut = Cut::new();
        let mut out = match link.call(d, "GET", "/api/lend/hello", None, mesh_link::HELLO, &cut) {
            Ok(r) => {
                let st = r.status;
                let j = mesh_link::json_of(r);
                let ok = (200..300).contains(&st) && get(&j, "lend") == Some(&Value::Bool(true)) && !js::truthy(get(&j, "busy"));
                let mut o = if ok {
                    json!({ "ok": true, "brain": js::slice(&js::string_or_empty(get(&j, "brain")), 60), "device": js::slice(&js::string_or_empty(get(&j, "device")), 20) })
                } else {
                    let why = if js::truthy(get(&j, "busy")) { js::string(get(&j, "busy")) } else if st == 401 { "passcode not accepted".into() } else if st == 403 { "door closed".into() } else { format!("answered {st}") };
                    json!({ "ok": false, "why": why })
                };
                if (200..300).contains(&st) {
                    for (k, v) in clean_abilities(&j) {
                        o[k] = v;
                    }
                    o["ms"] = json!(t0.elapsed().as_millis() as u64);
                    o["up"] = json!(true);
                    let list = |k: &str| js::concat_list(get(&j, k)).iter().map(|x| js::string(Some(x))).collect::<Vec<_>>();
                    link.learn_near(d, &list("home"));
                    link.remember(d, &list("ts"));
                }
                o
            }
            Err(e) => json!({ "ok": false, "why": if e.contains("passcode") || e.contains("tries") { e } else { "not reachable".into() } }),
        };
        if let Some(seen) = self.view(&d.address) {
            for k in ["measured", "reviewDownUntil", "strikes", "skipUntil"] {
                if let Some(v) = seen.get(k) {
                    out[k] = v.clone();
                }
            }
        }
        out["at"] = json!(now());
        let unreachable = out["why"] == "not reachable";
        self.state.lock().unwrap().insert(d.address.clone(), out.clone());
        if unreachable {
            self.strike(&d.address);
        }
        out
    }

    /// pick: the device to think this reply. Every free one is asked at once; only those with room for this chat count.
    /// The one that still has our chat in mind (used in the last 10 minutes) goes first, then the fastest, then your order.
    pub fn pick(&self, link: &mesh_link::Link, skip: &[String], tokens: usize) -> Option<(Device, Value)> {
        let list: Vec<Device> = link.devices().into_iter().filter(|d| !skip.contains(&d.address) && !self.busy_here(&d.address) && !self.skipped(&d.address)).collect();
        let seen: Vec<Value> = std::thread::scope(|s| {
            let hs: Vec<_> = list.iter().map(|d| s.spawn(move || self.hello(link, d, false))).collect();
            hs.into_iter().map(|h| h.join().unwrap_or(json!({ "ok": false }))).collect()
        });
        let t = now();
        let warm = |s: &Value| i32::from(t - (js::number(s.pointer("/measured/lastUsed")) as i64) < WARM_FOR && js::number(s.pointer("/measured/lastUsed")) > 0.0);
        let speed = |s: &Value| {
            let m = js::number(s.pointer("/measured/tokPerSec"));
            if m > 0.0 {
                m
            } else {
                js::number(get(s, "speed"))
            }
        };
        let mut fits: Vec<(usize, &Device, &Value)> = list
            .iter()
            .zip(seen.iter())
            .enumerate()
            .filter(|(_, (_, s))| {
                let ctx = js::number(get(s, "ctx")) as usize;
                is_true(get(s, "ok")) && (ctx == 0 || tokens == 0 || tokens + REPLY_ROOM <= ctx)
            })
            .map(|(i, (d, s))| (i, d, s))
            .collect();
        fits.sort_by(|a, b| warm(b.2).cmp(&warm(a.2)).then(speed(b.2).partial_cmp(&speed(a.2)).unwrap_or(std::cmp::Ordering::Equal)).then(a.0.cmp(&b.0)));
        let (_, d, s) = fits.into_iter().find(|x| !self.busy_here(&x.1.address))?;
        self.hold(&d.address, 15_000);
        Some((d.clone(), s.clone()))
    }

    /// tooBigFor: the devices that would lend but have no room for a chat this size.
    pub fn too_big_for(&self, link: &mesh_link::Link, tokens: usize) -> Vec<String> {
        link.devices()
            .into_iter()
            .filter(|d| self.view(&d.address).is_some_and(|s| is_true(get(&s, "ok")) && js::number(get(&s, "ctx")) > 0.0 && tokens + REPLY_ROOM > js::number(get(&s, "ctx")) as usize))
            .map(|d| d.label().to_string())
            .collect()
    }

    /// chat: one reply from a lender, as the engine's would be. Err when it can't (the caller thinks for itself).
    pub fn chat(&self, link: &mesh_link::Link, d: &Device, messages: &[Value], tools: &[Value], from: &str, on: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Value, LentFail> {
        self.hold(&d.address, 24 * 3600 * 1000);
        self.live.lock().unwrap().insert(d.address.clone(), "thinking".into());
        let r = self.chat_inner(link, d, messages, tools, from, on, stop);
        self.live.lock().unwrap().remove(&d.address);
        self.hold(&d.address, 5000);
        match &r {
            Ok(_) => self.cleared(&d.address),
            Err(_) if stop.load(Ordering::SeqCst) => {}
            Err(e) if e.why == "too long" => {}
            Err(e) => self.mark_down(&d.address, &if e.busy { e.why.clone() } else if e.why == "too slow" { "too slow".into() } else { "not reachable".into() }, !e.busy),
        }
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_inner(&self, link: &mesh_link::Link, d: &Device, messages: &[Value], tools: &[Value], from: &str, on: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Value, LentFail> {
        let fail = |busy: bool, why: &str| LentFail { busy, why: why.to_string(), said: false };
        let cut = Cut::new();
        let t0 = now();
        let body = json!({ "protocol": PROTOCOL, "from": from, "messages": messages, "tools": tools });
        let r = link.call(d, "POST", "/api/lend/chat", Some(&body), Duration::from_millis(FIRST_WORD_MS as u64), &cut).map_err(|e| fail(false, if e == mesh_link::TIMEOUT { "too slow" } else { &e }))?;
        if r.status == 409 {
            let j = mesh_link::json_of(r);
            let why = if js::truthy(get(&j, "busy")) { js::string(get(&j, "busy")) } else { "busy".into() };
            if why == "too long" && js::number(get(&j, "ctx")) > 0.0 {
                self.state.lock().unwrap().entry(d.address.clone()).or_insert_with(|| json!({})).as_object_mut().map(|s| s.insert("ctx".into(), j["ctx"].clone()));
            }
            return Err(fail(true, &why));
        }
        if !(200..300).contains(&r.status) {
            return Err(fail(false, &format!("answered {}", r.status)));
        }
        // Read the events as they come; a watcher cuts the line when it goes quiet or the caller stops.
        let last = Arc::new(Mutex::new((std::time::Instant::now(), false)));
        let done = Arc::new(AtomicBool::new(false));
        {
            let (last, done, cut) = (last.clone(), done.clone(), cut.clone());
            std::thread::spawn(move || {
                let start = std::time::Instant::now();
                while !done.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(200));
                    let (at, said) = *last.lock().unwrap();
                    let limit = if said { QUIET_MS } else { FIRST_WORD_MS };
                    if at.elapsed() > Duration::from_millis(limit as u64) || (!said && start.elapsed() > Duration::from_millis(FIRST_WORD_MAX_MS as u64)) {
                        cut.cut();
                        break;
                    }
                }
            });
        }
        let mut body = r.body;
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut reply = None;
        let mut words = 0u32;
        let mut first_at = 0i64;
        let out = loop {
            if stop.load(Ordering::SeqCst) {
                cut.cut();
                break Err(fail(false, "stopped"));
            }
            let n = match body.read(&mut chunk) {
                Ok(0) => break Ok(()),
                Ok(n) => n,
                Err(_) => break Err(fail(false, if cut.is_cut() { "too slow" } else { "stopped mid-answer" })),
            };
            buf.extend_from_slice(&chunk[..n]);
            let mut stop_now = None;
            while let Some(i) = buf.windows(2).position(|w| w == b"\n\n") {
                let line = String::from_utf8_lossy(&buf[..i]).trim().to_string();
                buf.drain(..i + 2);
                let Some(data) = line.strip_prefix("data:") else { continue };
                let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { continue };
                {
                    let mut l = last.lock().unwrap();
                    l.0 = std::time::Instant::now();
                }
                match ev["type"].as_str() {
                    Some("token") => {
                        if let Some(t) = ev["text"].as_str() {
                            if first_at == 0 {
                                first_at = now();
                            }
                            last.lock().unwrap().1 = true;
                            words += 1;
                            on(t);
                        }
                    }
                    Some("error") if js::truthy(get(&ev, "busy")) => stop_now = Some(fail(true, &js::string(get(&ev, "busy")))),
                    Some("error") => stop_now = Some(fail(false, &js::string_or_empty(get(&ev, "error")))),
                    Some("done") => reply = Some(ev["reply"].clone()),
                    _ => {}
                }
                if stop_now.is_some() {
                    break;
                }
            }
            if let Some(e) = stop_now {
                break Err(e);
            }
        };
        done.store(true, Ordering::SeqCst);
        let said = words > 0;
        out.map_err(|mut e| {
            e.said = said;
            e
        })?;
        let Some(reply) = reply else { return Err(LentFail { busy: false, why: "stopped mid-answer".into(), said }) };
        let secs = (now() - if first_at > 0 { first_at } else { t0 }) as f64 / 1000.0;
        let mut m = json!({ "lastUsed": now(), "firstWordMs": (if first_at > 0 { first_at } else { now() }) - t0 });
        if words > 8 && secs > 0.2 {
            m["tokPerSec"] = json!((words as f64 / secs * 10.0).round() / 10.0);
        }
        self.note(&d.address, m);
        let calls: Vec<Value> = js::concat_list(get(&reply, "tool_calls"))
            .into_iter()
            .filter(|c| js::truthy(c.pointer("/function/name")))
            .map(|c| json!({ "function": { "name": js::string(c.pointer("/function/name")), "arguments": c.pointer("/function/arguments").filter(|a| a.is_object()).cloned().unwrap_or(json!({})) } }))
            .collect();
        let content = js::string_or_empty(get(&reply, "content"));
        if js::trim(&content).is_empty() && calls.is_empty() {
            return Err(LentFail { busy: !said, why: "it came back empty".into(), said });
        }
        let mut msg = json!({ "role": "assistant", "content": content });
        if !calls.is_empty() {
            msg["tool_calls"] = Value::Array(calls);
        }
        Ok(msg)
    }
}

/// Lenders.hello for other parts (whole jobs, cards, checks): what the device at `address` last said, asked again when
/// older than its cache or with `force`. Keys as Bob's cleanAbilities names them, plus ok, up, why, ms, brain, device,
/// measured, strikes and skipUntil. { ok: false, why: "not on the list" } for an address that isn't on the list.
pub fn hello(b: &Brain, address: &str, force: bool) -> Value {
    let link = b.mesh_link();
    match link.device(address) {
        Some(d) => b.lenders.hello(&link, &d, force),
        None => json!({ "ok": false, "why": "not on the list" }),
    }
}

// ---------------------------------------------------------------- the desk's way to borrow

/// The desk borrows through this (agent/live.rs `Borrow`).
pub struct BrainBorrow(pub Brain);

impl Borrow for BrainBorrow {
    fn pick(&self, skip: &[String], tokens: usize) -> Option<Lent> {
        let link = self.0.mesh_link();
        self.0.lenders.pick(&link, skip, tokens).map(|(d, s)| Lent { address: d.address.clone(), name: d.label().to_string(), brain: js::string_or_empty(get(&s, "brain")), device: js::string_or_empty(get(&s, "device")) })
    }
    fn chat(&self, lent: &Lent, messages: &[Value], tools: &[Value], on: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Value, LentFail> {
        let link = self.0.mesh_link();
        let Some(d) = link.device(&lent.address) else { return Err(LentFail { busy: true, why: "not on the list".into(), said: false }) };
        let cfg = self.0.cfg();
        let from = cfg.get("windowsName").and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty()).unwrap_or_else(|| crate::mesh_pair::my_name(&self.0));
        self.0.lenders.chat(&link, &d, messages, tools, &from, on, stop)
    }
    fn too_big_for(&self, tokens: usize) -> Vec<String> {
        self.0.lenders.too_big_for(&self.0.mesh_link(), tokens)
    }
    fn log(&self, text: &str) {
        crate::logbook::log(&self.0.cfg(), "borrow", text);
    }
}

// ---------------------------------------------------------------- routes

/// GET /api/lend/hello: from another device through the door, or from here.
pub fn get_hello(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(hello_for(b))
}

/// POST /api/lend/chat.
pub fn post_chat(b: &Brain, c: &Call) -> Reply {
    lend_chat(b, c, Arc::new(DeskThink(b.twin())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lent_ask_keeps_plain_messages_and_tools_only() {
        let b = json!({ "messages": [
            { "role": "system", "content": "be brief" },
            { "role": "user", "content": "hi", "images": ["x"] },
            { "role": "assistant", "content": "", "tool_calls": [{ "id": "c1", "function": { "name": "calculate", "arguments": { "x": 1 } } }, { "id": "bad id!", "function": { "name": "n", "arguments": "text" } }] },
            { "role": "tool", "content": "2", "tool_name": "calculate", "tool_call_id": "c1" },
            { "role": "robot", "content": "?" }
        ], "tools": [{ "type": "function", "function": { "name": "calculate" } }, { "type": "other" }, { "type": "function", "function": { "name": "bad name" } }] });
        let (m, t) = clean_lend_request(&b).unwrap();
        assert_eq!(m.len(), 4);
        assert!(m[1].get("images").is_none(), "pictures never travel");
        assert_eq!(m[2]["tool_calls"][0], json!({ "function": { "name": "calculate", "arguments": { "x": 1 } }, "id": "c1" }));
        assert_eq!(m[2]["tool_calls"][1], json!({ "function": { "name": "n", "arguments": {} } }));
        assert_eq!(m[3]["tool_call_id"], "c1");
        assert_eq!(t.len(), 1);
        assert_eq!(clean_lend_request(&json!({ "messages": [{ "role": "system", "content": "x" }] })), Err("no question"));
    }

    #[test]
    fn lending_says_no_when_off_gaming_busy_or_brainless() {
        let on = json!({ "share": { "lend": true } });
        assert_eq!(refusal(&on, false, false, false, true), "off", "the door is shut");
        assert_eq!(refusal(&json!({}), true, false, false, true), "off");
        assert_eq!(refusal(&on, true, true, false, true), "busy");
        assert_eq!(refusal(&on, true, false, true, true), "busy");
        assert_eq!(refusal(&on, true, false, false, false), "no brain", "no Quick brain file here");
        assert_eq!(refusal(&on, true, false, false, true), "");
    }

    #[test]
    fn abilities_are_kept_to_known_shapes() {
        let a = clean_abilities(&json!({ "ctx": 99_999_999, "speed": -1, "takesJobs": true, "jobs": ["pictures", "nuke", "chat"], "room": { "vramGB": 24, "ramGB": "x" }, "name": "Den<b>", "review": { "brain": "Big", "gb": 20 } }));
        assert_eq!(a["ctx"], json!(1_048_576));
        assert_eq!(a["speed"], json!(0));
        assert_eq!(a["jobs"], json!(["pictures", "chat"]));
        assert_eq!(a["room"], json!({ "vramGB": 24, "ramGB": 0 }));
        assert_eq!(a["hisName"], "Denb");
        assert_eq!(a["review"]["gb"], json!(20));
        assert_eq!(clean_abilities(&json!({ "takesJobs": false, "jobs": ["chat"] }))["jobs"], json!([]));
    }
}
