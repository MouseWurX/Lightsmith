// Group "status": GET /api/status and GET /api/brain (src/server.js, brain.js status() and brainStatus()).
//
// A cut-over group (PORT.md): both report what is running, the brain's engine and its jobs. While Node runs, Node
// holds those, so these answer from the Rust engine (lightsmith_brain::engine), which holds nothing until the cut-over.
// Parity is checked on idle homes. What Node knows that isn't ported yet: the agent's own state line and queue
// (a loading line here is the engine's, with no words), the picture engine, the card guard and Bob-Net lending, the
// last reply's speed, the catalogue's friendly names (a brain is named by its id), and keys in Bob's locked key store
// (a plain keys.json counts for cloud helpers, as do environment keys).

use crate::engine::args::pick_exe;
use crate::engine::js::{at, is_true, js_str, truthy};
use crate::{home, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---------- sessions.js ----------

const SESSIONS: &[(&str, &str, &str, &str)] = &[
    ("normal", "Normal", "\u{2615}", "Each job uses the brain picked for it in Settings, Brains. Bob swaps brains when a job needs another one."),
    ("art", "Art", "\u{1F3A8}", "The graphics card is kept for pictures, video and sound. Bob chats on his small brain on the processor, so he keeps talking while a picture paints."),
    ("coding", "Coding", "\u{1F6E0}", "The coding brain does everything, with its full memory for long files. Small side jobs run on the processor."),
    ("office", "Office", "\u{1F4CA}", "One all-rounder brain for writing, spreadsheets, research and planning. No swaps."),
    ("light", "Gaming", "\u{1F3AE}", "Keeps the graphics card for your games. Bob chats and listens on the processor with a small brain, which usually starts answering within a few seconds. Pictures and big jobs wait until you switch back. How much of the card he may borrow is set in Settings, Speed & memory (Automatic to start with)."),
];

/// currentSession(cfg): { id, label, icon, what, ... } as Node lists it.
pub fn current_session(cfg: &Value) -> Value {
    let want = cfg["session"].as_str().unwrap_or("");
    let (id, label, icon, what) = SESSIONS.iter().find(|s| s.0 == want).copied().unwrap_or(SESSIONS[0]);
    let mut o = json!({ "id": id, "label": label, "icon": icon, "what": what });
    let m = o.as_object_mut().unwrap();
    match id {
        "art" => {
            m.insert("brain".into(), json!("small"));
            m.insert("cpu".into(), json!(true));
            m.insert("parallel".into(), json!(true));
        }
        "coding" => {
            m.insert("brain".into(), json!("coding"));
        }
        "office" => {
            m.insert("brain".into(), json!("office"));
        }
        "light" => {
            m.insert("whatMac".into(), json!("Keeps memory free for your games. Bob chats and listens on the processor with a small brain, which usually starts answering within a few seconds. Pictures and big jobs wait until you switch back."));
            m.insert("brain".into(), json!("gaming"));
            m.insert("cpu".into(), json!(true));
            m.insert("effortLow".into(), json!(true));
        }
        _ => {}
    }
    o
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// sessions.js gamingBrainWanted: a plugin asked for the Gaming brain even with Single model on.
pub(crate) fn gaming_brain_wanted(cfg: &Value) -> bool {
    cfg["gamingBrainFor"].as_object().is_some_and(|o| o.values().any(|v| *v == Value::Bool(true)))
}

/// sessionBrains(cfg): which brain each session job runs on.
pub(crate) fn session_brains(cfg: &Value) -> Map<String, Value> {
    let m = &cfg["models"];
    let sb = &cfg["sessionBrains"];
    let or = |a: &Value, b: &Value| if truthy(a) { a.clone() } else { b.clone() };
    let small = if sb["small"] == "" { json!("") } else { or(&sb["small"], &json!("gemma4:e4b")) };
    let gaming = if sb["gaming"] == "" {
        json!("")
    } else if truthy(&sb["gaming"]) && !js_str(&sb["gaming"]).to_lowercase().contains("e4b") {
        sb["gaming"].clone()
    } else {
        json!("qwen3-4b")
    };
    let mut out = Map::new();
    out.insert("small".into(), small);
    out.insert("gaming".into(), gaming);
    out.insert("coding".into(), or(&sb["coding"], &or(&m["tinker"], &m["bob"])));
    out.insert("office".into(), or(&sb["office"], &or(&m["ledger"], &m["bob"])));
    out.insert("deep".into(), or(&sb["deep"], &or(&m["reviewer"], &m["bob"])));
    if is_true(&cfg["oneBrain"]) && truthy(&m["bob"]) {
        out.insert("small".into(), json!(""));
        if !gaming_brain_wanted(cfg) {
            out.insert("gaming".into(), json!(""));
        }
        for k in ["coding", "office", "deep"] {
            out.insert(k.into(), m["bob"].clone());
        }
    }
    out
}

pub const CTX_CHOICES: &[i64] = &[8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576];

fn session_ctx(cfg: &Value, id: &str, hat: &str) -> Option<i64> {
    if let Some(v) = cfg["sessionCtx"][id].as_i64().filter(|v| CTX_CHOICES.contains(v)) {
        return Some(v);
    }
    if id == "normal" && ["tinker", "reviewer"].contains(&hat) {
        return None;
    }
    match id {
        "normal" | "light" | "art" => Some(32768),
        "office" => Some(65536),
        _ => None,
    }
}

/// modelFor(cfg, hat): (model, on the processor, context).
pub fn model_for(cfg: &Value, hat: &str) -> (String, bool, Option<i64>) {
    let sess = current_session(cfg);
    let id = s(&sess["id"]).to_string();
    let ctx = session_ctx(cfg, &id, hat);
    let sb = session_brains(cfg);
    let quick = js_str(&sb["small"]);
    if id == "normal" && hat == "bob" && !quick.is_empty() && is_true(&cfg["quickOnCpu"]) {
        return (quick, true, ctx);
    }
    // Laptop mode's battery saving needs the battery watch (not ported): never on here.
    if id == "normal" {
        let model = if truthy(&cfg["oneBrain"]) { js_str(&cfg["models"]["bob"]) } else if truthy(&cfg["models"][hat]) { js_str(&cfg["models"][hat]) } else { js_str(&cfg["models"]["bob"]) };
        let picked = cfg["sessionCtx"]["normal"].as_i64().is_some_and(|v| CTX_CHOICES.contains(&v));
        let long = !picked && contains_ci_qwen36_35b(&model);
        let d = if long { Some(if ends_q3(&model) { 131072 } else { 262144 }) } else { None };
        // An automatic size is never more than this computer has room for (place.rs settle_auto).
        let c = if picked { ctx } else { d.or(ctx).map(|c| crate::place::auto_cap(cfg, &model, c as u64) as i64) };
        return (model, false, c);
    }
    if id == "light" && js_str(&sb["gaming"]).is_empty() {
        return (String::new(), true, ctx);
    }
    let brain = s(&sess["brain"]).to_string();
    let model = if truthy(&sb[brain.as_str()]) { js_str(&sb[brain.as_str()]) } else { js_str(&cfg["models"]["bob"]) };
    let picked = cfg["sessionCtx"][id.as_str()].as_i64().is_some_and(|v| CTX_CHOICES.contains(&v));
    let ctx = if picked { ctx } else { ctx.map(|c| crate::place::auto_cap(cfg, &model, c as u64) as i64) };
    (model, is_true(&sess["cpu"]), ctx)
}
// LONG_CODER = /qwen3\.6[-_ ]?35b/i
fn contains_ci_qwen36_35b(m: &str) -> bool {
    crate::engine::extras::re_like(&m.to_lowercase(), "qwen3\\.6[-_ ]?35b")
}
// /[-_]q3\b/i
fn ends_q3(m: &str) -> bool {
    let l = m.to_lowercase();
    crate::engine::extras::re_like(&l, "[-_]q3\\b")
}

// ---------- brain-mode.js ----------

pub(crate) fn keep_ms(cfg: &Value) -> Option<f64> {
    let k = match &cfg["ollamaKeepAlive"] {
        Value::Null => "5m".to_string(),
        v => js_str(v),
    };
    if k == "-1" {
        return None;
    }
    let (n, u) = k.split_at(k.len().saturating_sub(1));
    let mult = match u {
        "s" => 1000.0,
        "m" => 60000.0,
        "h" => 3600000.0,
        _ => return Some(300000.0),
    };
    match (n.is_empty(), n.chars().all(|c| c.is_ascii_digit())) {
        (false, true) => Some(n.parse::<f64>().unwrap_or(0.0) * mult),
        _ => Some(300000.0),
    }
}
pub fn ms_text(ms: f64) -> String {
    if ms % 3600000.0 == 0.0 {
        let h = ms / 3600000.0;
        return format!("{} hour{}", crate::engine::js::js_num(h), if h == 1.0 { "" } else { "s" });
    }
    if ms % 30000.0 == 0.0 && ms >= 60000.0 {
        let whole = (ms / 60000.0).floor();
        let half = if ms % 60000.0 != 0.0 { "\u{bd}" } else { "" };
        return format!("{}{half} minute{}", crate::engine::js::js_num(whole), if whole == 1.0 && half.is_empty() { "" } else { "s" });
    }
    let sec = (ms / 1000.0).round();
    format!("{} second{}", crate::engine::js::js_num(sec), if sec == 1.0 { "" } else { "s" })
}
pub(crate) fn brain_mode(cfg: &Value) -> &'static str {
    if cfg["brainMode"] == "always" || js_str(&cfg["ollamaKeepAlive"]) == "-1" {
        "always"
    } else {
        "wake"
    }
}
/// sameModel: Ollama names may carry ":latest".
pub fn same_model(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let n = |x: &str| if x.contains(':') { x.to_string() } else { format!("{x}:latest") };
    n(a) == n(b)
}
fn bobs_brain(cfg: &Value, name: &str) -> bool {
    let mut all: Vec<String> = cfg["models"].as_object().map(|m| m.values().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    all.extend(session_brains(cfg).values().filter_map(|v| v.as_str().map(String::from)));
    all.iter().filter(|m| !m.is_empty()).any(|m| same_model(m, name))
}

// ---------- the engine's name, cloud helpers, rentals ----------

/// What config.js puts in llamacpp.exe at load (pickLlamaExe, after onlyBrainEngine).
fn engine_exe(b: &Brain, cfg: &Value) -> PathBuf {
    let platform = b.engine.platform.as_str();
    let lc = &cfg["llamacpp"];
    let built = platform == "win32" || (platform == "linux" && std::env::consts::ARCH == "x86_64");
    let own = home::read_json(&b.home.config_file).unwrap_or(Value::Null);
    let mut brain_engine = match &lc["brainEngine"] {
        Value::Bool(v) => Some(*v),
        _ => None,
    };
    if built && brain_engine == Some(false) && at(&own, &["llamacpp", "brainEngine"]) != &Value::Bool(false) {
        brain_engine = Some(true);
    }
    let env = b.engine.env.clone();
    let on_path = move |name: &str| -> Option<PathBuf> {
        let path = env("PATH").or_else(|| env("Path")).unwrap_or_default();
        let sep = if cfg!(windows) { ';' } else { ':' };
        path.split(sep).filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| is_exec(p))
    };
    pick_exe(s(&lc["exe"]), &b.home.agent_dir, brain_engine, platform, &|p: &Path| p.exists(), &on_path)
}
#[cfg(unix)]
fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn is_exec(p: &Path) -> bool {
    p.is_file()
}

/// brain-words.js engineLabel: Ollama, Brain Engine (Lamplight, in Bob's brain-engine folder) or llama.cpp.
fn engine_label(b: &Brain, cfg: &Value) -> &'static str {
    if cfg["engine"] != "llamacpp" {
        return "Ollama";
    }
    let exe = engine_exe(b, cfg);
    let be = b.home.agent_dir.join("brain-engine");
    match exe.parent() {
        Some(d) if d.strip_prefix(&be).is_ok() => "Brain Engine",
        _ => "llama.cpp",
    }
}

const CLOUD: &[(&str, &str, &str)] = &[("anthropic", "ANTHROPIC_API_KEY", "claude-sonnet-5-5"), ("openai", "OPENAI_API_KEY", ""), ("gemini", "GEMINI_API_KEY", ""), ("openrouter", "OPENROUTER_API_KEY", "")];

/// cloudHelpers(cfg).length > 0. A key counts from the environment (set at all wins, as secret-box.js keyValue) or,
/// when the environment has none, from Bob's key store (keys.json).
fn cloud_on(b: &Brain, cfg: &Value) -> bool {
    let key = |k: &str| match (b.engine.env)(k).filter(|v| !v.is_empty()) {
        Some(v) => !v.trim().is_empty(),
        None => crate::config::key_saved(cfg, &b.machine, k),
    };
    let on = &cfg["cloudHelpers"];
    let builtin = CLOUD.iter().any(|(id, env, model)| {
        let s = &on[*id];
        let model = if truthy(&s["model"]) { js_str(&s["model"]) } else { model.to_string() };
        is_true(&s["enabled"]) && !model.is_empty() && key(env)
    });
    builtin || cfg["cloud"].as_array().is_some_and(|l| l.iter().any(|c| truthy(&c["enabled"]) && truthy(&c["apiKeyEnv"]) && key(&js_str(&c["apiKeyEnv"]))))
}

const SERVICES: &[(&str, &str, &str)] = &[
    ("openrouter", "OpenRouter", "answer"),
    ("together", "Together AI", "answer"),
    ("lambda", "Lambda (pay per answer)", "answer"),
    ("runpod-serverless", "RunPod (serverless)", "serverless"),
    ("runpod", "RunPod (a machine by the minute)", "machine"),
    ("vast", "Vast.ai (a machine by the minute)", "machine"),
    ("lambda-machine", "Lambda (a machine by the minute)", "machine"),
    ("gemini", "Google Gemini (pay per answer)", "answer"),
    ("other", "Another service (address and key)", "answer"),
];

/// currentRental(cfg)?.name: the rented brain in its slot (rental.js cleanRentals).
fn rented(cfg: &Value) -> String {
    let r = &cfg["rentals"];
    let cur = s(&r["current"]);
    if cur.is_empty() {
        return String::new();
    }
    let list: Vec<Value> = match &r["list"] {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        v => vec![v.clone()],
    };
    for row in list.iter().take(30) {
        let Some((sid, sname, _)) = SERVICES.iter().find(|x| row["service"] == x.0) else { continue };
        let id = s(&row["id"]);
        let id_ok = (6..=12).contains(&id.len()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        let model: String = js_str(if row["model"].is_null() { &Value::Null } else { &row["model"] }).chars().filter(|c| !(c.is_whitespace() || (*c as u32) < 0x20)).take(160).collect();
        let model = if row["model"].is_null() || row["model"] == false || row["model"] == "" { String::new() } else { model };
        if model.is_empty() || !model.chars().all(|c| c.is_ascii_alphanumeric() || "_.:/-".contains(c)) {
            continue;
        }
        if *sid == "other" {
            let addr = js_str(&row["address"]).trim().trim_end_matches('/').to_string();
            let rest = addr.strip_prefix("https://").or_else(|| addr.strip_prefix("http://")).unwrap_or("");
            if !(addr.starts_with("http") && (3..=200).contains(&rest.chars().count()) && !rest.chars().any(|c| c.is_whitespace() || "\"'<>".contains(c))) {
                continue;
            }
        }
        // a list entry without a proper id gets a random one in Node, so it can never be the one in the slot
        if !id_ok || id != cur {
            continue;
        }
        let raw = if truthy(&row["name"]) { js_str(&row["name"]) } else { String::new() };
        let cleaned: String = raw.chars().filter(|c| !((*c as u32) < 0x20 || "<>{}\"`\\".contains(*c))).collect();
        let name: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
        return if name.is_empty() { format!("{} on {sname}", model.rsplit('/').next().unwrap_or("")) } else { name };
    }
    String::new()
}

// ---------- ollama.js loaded(), painter-server.js status() ----------

/// What a call to Ollama's /api/ps gave: the brains it holds, or why there was no answer.
enum Ps {
    Models(Vec<Value>),
    /// Connected, but the read went quiet before a whole answer (brainStatus's raceTimeout gives [] here).
    Slow,
    /// No connection, or an answer that wasn't a list of brains (Node's loaded() throws).
    Failed,
}

/// A GET to Ollama (cfg.ollamaUrl, else its usual address), as ollama.js json() does: a connect timeout, then a
/// limit on how long the read may go quiet (`quiet`); no limit on the whole request.
fn ollama_get(cfg: &Value, path: &str, quiet: Duration) -> Result<Value, Ps> {
    let url = if truthy(&cfg["ollamaUrl"]) { js_str(&cfg["ollamaUrl"]) } else { "http://127.0.0.1:11434".to_string() };
    let url = url.trim_end_matches('/');
    let rest = url.strip_prefix("http://").ok_or(Ps::Failed)?;
    let (host, base) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let hp = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let addr = hp.to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or(Ps::Failed)?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|_| Ps::Failed)?;
    let _ = s.set_read_timeout(Some(quiet));
    s.write_all(format!("GET {base}{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).map_err(|_| Ps::Failed)?;
    let mut got = Vec::new();
    if let Err(e) = s.read_to_end(&mut got) {
        return Err(if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) { Ps::Slow } else { Ps::Failed });
    }
    let text = String::from_utf8_lossy(&got);
    let (head, body) = text.split_once("\r\n\r\n").ok_or(Ps::Failed)?;
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse::<u16>().ok()).unwrap_or(0);
    if !(200..300).contains(&code) {
        return Err(Ps::Failed);
    }
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { unchunk(body) } else { body.to_string() };
    serde_json::from_str::<Value>(&body).map_err(|_| Ps::Failed)
}

/// ollama.js estimateLoad(): the time saved in load-times.json, else a guess from the brain's size (/api/tags).
fn ollama_estimate(cfg: &Value, data_dir: &Path, model: &str) -> u64 {
    if let Some(t) = home::read_json(&data_dir.join("load-times.json")).and_then(|m| m[model].as_f64()).filter(|t| *t != 0.0) {
        return t.round() as u64;
    }
    let size = ollama_get(cfg, "/api/tags", Duration::from_secs(30))
        .ok()
        .and_then(|r| r["models"].as_array().and_then(|l| l.iter().rev().find(|m| m["name"] == model).map(|m| m["size"].as_f64().unwrap_or(0.0))))
        .unwrap_or(0.0);
    let gb = size / 1e9;
    if gb != 0.0 {
        5u64.max((gb * 0.9).round() as u64)
    } else {
        15
    }
}

/// Ollama's /api/ps, read as ollama.js loaded() reads it.
fn ollama_ps(cfg: &Value, quiet: Duration) -> Ps {
    let r = match ollama_get(cfg, "/api/ps", quiet) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let list = r["models"].as_array().cloned().unwrap_or_default();
    Ps::Models(
        list.iter()
            .map(|m| {
                let name = if truthy(&m["name"]) { m["name"].clone() } else { m["model"].clone() };
                let ctx = if truthy(&m["context_length"]) { m["context_length"].clone() } else { Value::Null };
                json!({ "name": name, "size": m["size"], "vram": m["size_vram"], "split": true, "ctx": ctx })
            })
            .collect(),
    )
}

/// A chunked HTTP body joined into one.
fn unchunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((len, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(len.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].trim_start_matches("\r\n");
    }
    out
}

/// The picture engine's state as handoff flags() shows it before it ever ran: "off" when sd-server is there, else
/// "unavailable" (painter-server.js serverExe() and status()).
fn painter_state(cfg: &Value) -> &'static str {
    let s = &cfg["painter"]["sdcpp"];
    let found = if s["server"] == json!(false) {
        false
    } else if truthy(&s["serverExe"]) {
        Path::new(&js_str(&s["serverExe"])).exists()
    } else if truthy(&s["exe"]) {
        let exe = js_str(&s["exe"]);
        let dir = Path::new(&exe).parent().map(Path::to_path_buf).unwrap_or_default();
        ["sd-server.exe", "sd-server"].iter().any(|n| dir.join(n).exists())
    } else {
        false
    };
    if found {
        "off"
    } else {
        "unavailable"
    }
}

/// The brains the engine holds, in loaded()'s shape, and whether the engine answered.
fn engine_loaded(b: &Brain, cfg: &Value, quiet: Duration) -> (Vec<Value>, bool) {
    if cfg["engine"] != "llamacpp" {
        return match ollama_ps(cfg, quiet) {
            Ps::Models(m) => (m, true),
            Ps::Slow => (Vec::new(), true),
            Ps::Failed => (Vec::new(), false),
        };
    }
    (b.engine.main.loaded().iter().map(|l| l.json()).collect(), true)
}

// ---------- the routes ----------

/// memGB: bytes as GB with one decimal (never -0).
fn gb(bytes: f64) -> f64 {
    (bytes / 1024f64.powi(3) * 10.0).round() / 10.0 + 0.0
}

/// A number as JSON.stringify writes it: whole numbers without a decimal point.
fn jn(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn state_now(b: &Brain) -> Value {
    let r = b.engine.main.report();
    if r.state == "loading" {
        return json!({ "state": "loading", "model": r.model, "detail": "" });
    }
    json!({ "state": "idle", "model": null, "detail": "" })
}

/// GET /api/status
pub fn status(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let mut o = state_now(b).as_object().cloned().unwrap_or_default();
    o.insert("busy".into(), json!(false));
    o.insert("session".into(), current_session(&cfg));
    o.insert("waiting".into(), json!(0));
    let (loaded, ok) = engine_loaded(b, &cfg, Duration::from_secs(30));
    o.insert("ollama".into(), json!(ok));
    o.insert("engine".into(), json!(engine_label(b, &cfg)));
    o.insert("loaded".into(), Value::Array(loaded));
    o.insert("models".into(), cfg.get("models").cloned().unwrap_or_else(|| json!({})));
    o.insert("cloud".into(), json!(cloud_on(b, &cfg)));
    o.insert("rented".into(), json!(rented(&cfg)));
    o.insert("version".into(), json!(VERSION));
    // Another Mesh device using this computer's card, and the devices whose cards the running model uses.
    if let Some(c) = b.cards.get() {
        let v = c.lender.view();
        if v["lending"] == true {
            o.insert("lendingTo".into(), json!(v["to"].as_str().filter(|t| !t.is_empty()).unwrap_or("another device")));
        }
        let from = c.borrower.names();
        if !from.is_empty() && b.agent.get().is_some_and(|d| d.link().spread_now()) {
            o.insert("borrowingFrom".into(), json!(from));
        }
    }
    Reply::ok(Value::Object(o))
}

/// GET /api/brain: the Brain label on the chat page.
pub fn brain(b: &Brain, _c: &Call) -> Reply {
    let mut cfg = b.cfg();
    if let Some(o) = cfg.as_object_mut() {
        o.entry("agentDir").or_insert_with(|| json!(b.home.agent_dir.to_string_lossy()));
        o.entry("dataDir").or_insert_with(|| json!(b.home.data_dir.to_string_lossy()));
    }
    let (chat, chat_cpu, _) = model_for(&cfg, "bob");
    let (loaded, engine_ok) = engine_loaded(b, &cfg, Duration::from_secs(3));
    let num = |v: &Value| v.as_f64().unwrap_or(0.0);
    let models: Vec<Value> = loaded
        .iter()
        .filter(|m| {
            let n = js_str(&m["name"]);
            bobs_brain(&cfg, &n) || same_model(&n, &chat)
        })
        .map(|m| {
            let n = js_str(&m["name"]);
            let (size, vram) = (num(&m["size"]), num(&m["vram"]));
            let split = m["split"] != json!(false) && size > 0.0;
            let ram = if split { jn(gb((size - vram).max(0.0))) } else { Value::Null };
            let card = if split { gb(vram) } else { gb(if vram != 0.0 { vram } else { size }) };
            let ctx = if truthy(&m["ctx"]) { m["ctx"].clone() } else { Value::Null };
            json!({ "name": n, "gb": jn(card), "ramGB": ram, "estimate": !split && vram == 0.0, "ctx": ctx, "onCard": vram > 0.0 || (vram == 0.0 && !chat_cpu && !split), "chat": same_model(&n, &chat) })
        })
        .collect();
    let ram_known = models.iter().any(|m| !m["ramGB"].is_null());
    let starting = b.engine.main.report().state == "loading";
    let state = if starting { "waking" } else if models.is_empty() { "asleep" } else { "awake" };
    let total = (models.iter().map(|m| num(&m["gb"])).sum::<f64>() * 10.0).round() / 10.0 + 0.0;
    let ram_total = if ram_known { jn((models.iter().map(|m| num(&m["ramGB"])).sum::<f64>() * 10.0).round() / 10.0 + 0.0) } else { Value::Null };
    let wake = if chat.is_empty() {
        Value::Null
    } else if cfg["engine"] == "llamacpp" {
        json!(b.engine.main.estimate_load(&cfg, &chat))
    } else {
        json!(ollama_estimate(&cfg, &b.home.data_dir, &chat))
    };
    let keep = keep_ms(&cfg);
    let big = current_session(&cfg)["id"] == "coding";
    let mode = brain_mode(&cfg);
    Reply::ok(json!({
        "mode": mode,
        "holds": mode == "always" && !big,
        "bigSession": big,
        "session": current_session(&cfg)["label"],
        "state": state,
        "models": models,
        "gb": jn(total),
        "ramGB": ram_total,
        "chatBrain": if chat.is_empty() { Value::Null } else { json!(chat) },
        "sleepAfter": keep.map(ms_text),
        "bigGrace": ms_text(keep.unwrap_or(f64::INFINITY).min(120000.0)),
        "wakeSeconds": wake,
        "engineOk": engine_ok,
        "speed": null,
        "handoff": { "card": "free", "loading": null, "waiting": 0, "painter": painter_state(&cfg), "ready": {} },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_in_words() {
        assert_eq!(ms_text(300000.0), "5 minutes");
        assert_eq!(ms_text(150000.0), "2\u{bd} minutes");
        assert_eq!(ms_text(60000.0), "1 minute");
        assert_eq!(ms_text(3600000.0), "1 hour");
        assert_eq!(ms_text(45000.0), "45 seconds");
        assert_eq!(keep_ms(&json!({ "ollamaKeepAlive": "-1" })), None);
        assert_eq!(keep_ms(&json!({})), Some(300000.0));
    }

    #[test]
    fn sessions_pick_their_brains() {
        let cfg = json!({ "session": "coding", "models": { "bob": "a", "tinker": "t" } });
        assert_eq!(model_for(&cfg, "bob").0, "t");
        let cfg = json!({ "session": "light", "models": { "bob": "a" } });
        assert_eq!(model_for(&cfg, "bob"), ("qwen3-4b".to_string(), true, Some(32768)));
        let cfg = json!({ "models": { "bob": "qwen3.6-35b-a3b" } });
        assert_eq!(model_for(&cfg, "bob").2, Some(262144));
    }

    #[test]
    fn ollama_answers_are_read() {
        assert_eq!(unchunk("5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"), "hello world");
        // A fake Ollama on a free port: one /api/ps answer, chunked.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let body = r#"{"models":[{"name":"gemma4:26b","size":2147483648,"size_vram":1073741824,"context_length":8192}]}"#;
            let _ = write!(s, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n", body.len());
        });
        let cfg = json!({ "ollamaUrl": format!("http://127.0.0.1:{port}/") });
        let Ps::Models(m) = ollama_ps(&cfg, Duration::from_secs(5)) else { panic!("no answer") };
        t.join().unwrap();
        assert_eq!(m, vec![json!({ "name": "gemma4:26b", "size": 2147483648u64, "vram": 1073741824u64, "split": true, "ctx": 8192 })]);
        // Nothing listening: the engine didn't answer.
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(matches!(ollama_ps(&json!({ "ollamaUrl": format!("http://127.0.0.1:{gone}") }), Duration::from_secs(1)), Ps::Failed));
    }

    #[test]
    fn painter_found_beside_sd_cli() {
        let d = std::env::temp_dir().join(format!("lightsmith-painter-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("sd-cli");
        let cfg = json!({ "painter": { "sdcpp": { "exe": exe.to_string_lossy() } } });
        assert_eq!(painter_state(&cfg), "unavailable");
        std::fs::write(d.join("sd-server"), "").unwrap();
        assert_eq!(painter_state(&cfg), "off");
        assert_eq!(painter_state(&json!({ "painter": { "sdcpp": { "exe": exe.to_string_lossy(), "server": false } } })), "unavailable");
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(jn(0.0), json!(0));
        assert_eq!(jn(1.5), json!(1.5));
    }
}
