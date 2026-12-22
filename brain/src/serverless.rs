//! Big open models on RunPod serverless, with Lamplight as the server (Lightsmith's own, not part of Bob).
//!
//! A serverless endpoint is a RunPod "load balancing" endpoint whose worker runs Lamplight's llama-server. Its address
//! is `https://ENDPOINT_ID.api.runpod.ai`; Lamplight's OpenAI-style API sits under `/v1`, and RunPod's load balancer
//! asks each worker's health path to know when it is ready (200 ready, 204 still loading). You pay only while a
//! worker is up: from its start, through every answer, until the endpoint's idle time runs out.
//!
//! The endpoint is a rental of the service "runpod-serverless" (Settings, Online services; rent.rs keeps the list):
//! its `endpointId`, `model`, `card`, `perHour` (RunPod's serverless price for that card) and `storagePerMonth` (the
//! network volume or cached model). Nothing here creates, rents or deletes anything on RunPod: the endpoint is made
//! by hand on RunPod's site (docs/serverless-runpod.md) and only named here.
//!
//! Every web call goes through `Outside` (connect time limit only; the key in a header on standard input, never on
//! a command line, never in an answer or a log). Tests pass a fake and never reach RunPod.
//!
//! Off by default: the routes are group "serverless", and the RunPod service itself must be switched on (with its
//! privacy card) and have its key before anything is asked.

use crate::js::{self, get};
use crate::outside::{Outside, WebReply};
use crate::rent;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// The service id these endpoints belong to (forge-tables.json rent.services).
pub const SERVICE: &str = "runpod-serverless";

/// How long a wake may take when the person set no time limit in Online services: a big model's first load from a
/// network volume can take over ten minutes (results notes, Dec 6, 2026).
pub const WAKE_LIMIT: Duration = Duration::from_secs(20 * 60);

/// Seconds a worker stays up after its last answer when the endpoint says nothing else (RunPod's default idle
/// timeout). The rental's `idleSeconds` overrides it. It is billed, so the estimate counts it.
pub const IDLE_SECONDS: f64 = 5.0;

/// The waits between health asks while a worker starts: quick at first, then every 30 seconds.
const PAUSES: [u64; 8] = [3, 5, 5, 10, 10, 15, 20, 30];

/// An endpoint id as RunPod makes them: lower-case letters and digits (a dash allowed), so it is safe in a host name.
pub fn endpoint_ok(id: &str) -> bool {
    (4..=40).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') && !id.starts_with('-') && !id.ends_with('-')
}

/// An endpoint address RunPod's API gave: https on a runpod.ai host, nothing odd in it.
pub fn address_ok(a: &str) -> bool {
    let Some(rest) = a.strip_prefix("https://") else { return false };
    let host = rest.split('/').next().unwrap_or("");
    (host == "api.runpod.ai" || host.ends_with(".runpod.ai")) && a.len() <= 200 && a.chars().all(|c| c.is_ascii_alphanumeric() || "-._/:".contains(c))
}

/// The endpoint's own address: the one RunPod gave when the app made it, or else made from the endpoint id. None
/// when there is neither.
pub fn base(r: &Value) -> Option<String> {
    if let Some(a) = get(r, "address").and_then(Value::as_str).filter(|a| address_ok(a)) {
        return Some(a.trim_end_matches('/').to_string());
    }
    let id = get(r, "endpointId").and_then(Value::as_str)?;
    endpoint_ok(id).then(|| format!("https://{id}.api.runpod.ai"))
}

/// Where the chat goes: Lamplight's OpenAI-style API on the endpoint (POST {this}/chat/completions).
pub fn chat_base(r: &Value) -> Option<String> {
    base(r).map(|b| format!("{b}/v1"))
}

/// A rental's price an hour while a worker is up: only the one the person typed. The card table's prices are for
/// whole machines, not serverless, so they are never guessed here.
pub fn per_hour(r: &Value) -> Option<f64> {
    get(r, "perHour").and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0)
}

pub fn storage_per_month(r: &Value) -> Option<f64> {
    get(r, "storagePerMonth").and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0)
}

fn idle_seconds(r: &Value) -> f64 {
    get(r, "idleSeconds").and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0).unwrap_or(IDLE_SECONDS)
}

/// The price in words: "about $6.99 an hour while it works, plus $7.77 a month for storage".
pub fn cost_line(r: &Value) -> String {
    let hour = match per_hour(r) {
        Some(h) => format!("about {} an hour while it works", rent::money_text(h)),
        None => "hourly price not set: type RunPod's serverless price for this card".into(),
    };
    match storage_per_month(r) {
        Some(s) => format!("{hour}, plus {} a month for storage", rent::money_text(s)),
        None => hour,
    }
}

/// What a stretch of use cost, in dollars: the time a worker was up plus its idle time after the last answer.
pub fn estimate(per_hour: f64, busy_ms: f64, idle_s: f64) -> f64 {
    let hours = (busy_ms.max(0.0) / 1000.0 + idle_s.max(0.0)) / 3600.0;
    per_hour * hours
}

// ---------------------------------------------------------------- one health ask

/// What one ask of the endpoint's health found.
#[derive(Debug, Clone, PartialEq)]
pub enum Health {
    /// A worker is up and Lamplight answers.
    Ready,
    /// A worker is up and still loading the model (RunPod's 204).
    Loading,
    /// No worker yet: RunPod is starting one ("no workers available", or the balancer's 502 to 504 and 429).
    Starting,
    /// No answer came back at all (the network, or RunPod itself).
    NoAnswer,
    /// RunPod said no in a way waiting won't fix: the words say why.
    Refused(String),
}

/// Reads one answer of GET {base}/ping.
pub fn health_of(r: &Result<WebReply, String>) -> Health {
    let reply = match r {
        Err(_) => return Health::NoAnswer,
        Ok(w) => w,
    };
    let no_workers = reply.body.to_ascii_lowercase().contains("no workers available");
    match reply.status {
        200 if !no_workers => Health::Ready,
        204 => Health::Loading,
        401 | 403 => Health::Refused("RunPod refused the key. Check the RUNPOD_API_KEY key in Settings.".into()),
        404 => Health::Refused("RunPod has no endpoint with that ID. Check the endpoint ID in Settings.".into()),
        _ if no_workers => Health::Starting,
        429 | 500 | 502 | 503 | 504 => Health::Starting,
        s => Health::Refused(format!("RunPod answered {s}.")),
    }
}

fn ask_health(out: &dyn Outside, base: &str, key: &str) -> Health {
    let headers = vec![("Authorization".to_string(), format!("Bearer {key}"))];
    health_of(&out.get(&format!("{base}/ping"), &headers))
}

// ---------------------------------------------------------------- waking

/// How a wake ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Woke {
    /// Ready after this many seconds of waiting.
    Ready(u64),
    /// Not ready: the words say why. `waited` is the seconds spent.
    NotReady { why: String, waited: u64 },
}

/// Wakes the endpoint: asks its health until a worker answers, RunPod refuses, or `limit` runs out. `pause` waits
/// (the real one sleeps; tests count). `on` hears each state as it changes, for a progress line.
///
/// Asking an endpoint with no worker makes RunPod start one, which is billed from then on (unproven in our lab, as
/// we have yet to test: RunPod's docs say a request starts a worker; whether a health ask counts is not written).
pub fn wake(out: &dyn Outside, base: &str, key: &str, limit: Duration, pause: &dyn Fn(Duration), on: &mut dyn FnMut(&Health, u64)) -> Woke {
    wake_with(&mut || ask_health(out, base, key), limit, pause, on)
}

/// `wake` with its own way of asking the health (the chat asks through the desk's way to the web).
pub fn wake_with(ask: &mut dyn FnMut() -> Health, limit: Duration, pause: &dyn Fn(Duration), on: &mut dyn FnMut(&Health, u64)) -> Woke {
    let mut waited = 0u64;
    let mut last: Option<Health> = None;
    let mut i = 0usize;
    loop {
        let h = ask();
        if last.as_ref() != Some(&h) {
            on(&h, waited);
            last = Some(h.clone());
        }
        match h {
            Health::Ready => return Woke::Ready(waited),
            Health::Refused(why) => return Woke::NotReady { why, waited },
            Health::Loading | Health::Starting | Health::NoAnswer => {}
        }
        let step = PAUSES[i.min(PAUSES.len() - 1)];
        i += 1;
        if waited + step > limit.as_secs() {
            let why = match last {
                Some(Health::NoAnswer) => "RunPod did not answer. Check the internet connection, then try again.",
                Some(Health::Loading) => "A worker started but the model is still loading. Raise the time limit in Online services, or try again: the worker keeps loading.",
                _ => "No worker started in time. RunPod may have no free card of that kind right now; try again later.",
            };
            return Woke::NotReady { why: format!("{why} (waited {})", minutes_text(waited)), waited };
        }
        pause(Duration::from_secs(step));
        waited += step;
    }
}

fn minutes_text(s: u64) -> String {
    match s {
        0..=59 => format!("{s} seconds"),
        60..=119 => "1 minute".into(),
        _ => format!("{} minutes", s / 60),
    }
}

// ---------------------------------------------------------------- money

/// Whether this month's spending leaves room to wake an endpoint: Err(why) when the month's limit is reached.
pub fn month_room(spent: f64, caps: &Value) -> Result<(), String> {
    let cap = get(caps, "month").and_then(Value::as_f64).unwrap_or(0.0);
    if cap > 0.0 && spent >= cap {
        return Err(format!("This month's limit for rented GPUs ({}) is reached: {} spent. Raise it in Online services to go on.", rent::money_text(cap), rent::money_text(spent)));
    }
    Ok(())
}

/// Adds one stretch of use to rentals-ledger.json (the same list Online services adds up for the month), marked as
/// an estimate: RunPod's bill is the record.
pub fn record_use(dir: &Path, name: &str, usd: f64, busy_ms: f64, now_ms: f64) -> std::io::Result<()> {
    let file = dir.join("rentals-ledger.json");
    let mut rows = match js::read_json_strict(&file) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    };
    rows.push(json!({
        "at": now_ms as i64, "name": name, "service": SERVICE, "usd": (usd * 10000.0).round() / 10000.0,
        "minutes": ((busy_ms / 60000.0) * 10.0).round() / 10.0, "guessed": true,
    }));
    // Keep the list from growing without end: the newest 2000 rows cover many months of use.
    let skip = rows.len().saturating_sub(2000);
    crate::forge::write_json(&file, &Value::Array(rows.split_off(skip)))
}

// ---------------------------------------------------------------- the chat's target

/// What the chat needs to talk to the endpoint in the Rented brain slot.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub id: String,
    pub name: String,
    /// https://ENDPOINT_ID.api.runpod.ai/v1
    pub chat_base: String,
    /// https://ENDPOINT_ID.api.runpod.ai (health and wake)
    pub base: String,
    pub key: String,
    pub per_hour: Option<f64>,
    pub idle_seconds: f64,
}

/// The serverless endpoint in the Rented brain slot, ready to use (service on, key here, a good endpoint id), or None.
pub fn current(b: &Brain, cfg: &Value) -> Option<Target> {
    let st = rent::rentals_of_pub(cfg)?;
    let cur = st["current"].as_str().filter(|s| !s.is_empty())?;
    let r = st["list"].as_array()?.iter().find(|r| r["id"] == cur && r["service"] == SERVICE)?;
    target(b, cfg, &st, r).ok()
}

fn target(b: &Brain, cfg: &Value, st: &Value, r: &Value) -> Result<Target, String> {
    if st["enabled"].get(SERVICE) != Some(&json!(true)) {
        return Err("RunPod (serverless) is off. Turn it on first; its privacy card shows where the chat goes.".into());
    }
    let (Some(base), Some(chat_base)) = (base(r), chat_base(r)) else { return Err("This endpoint has no endpoint ID yet.".into()) };
    let key = crate::rooms::rent_key(cfg, &b.machine, &b.locked_box(), "RUNPOD_API_KEY");
    if key.is_empty() {
        return Err("No RunPod key yet: add RUNPOD_API_KEY in Settings.".into());
    }
    Ok(Target { id: js::string(get(r, "id")), name: js::string(get(r, "name")), chat_base, base, key, per_hour: per_hour(r), idle_seconds: idle_seconds(r) })
}

/// After a stretch of chat on the endpoint: adds its estimated cost to the ledger. Nothing is added when no hourly
/// price is set (an unknown cost is never shown as zero: the view says the price is not set).
pub fn after_use(b: &Brain, cfg: &Value, t: &Target, busy_ms: f64) {
    let Some(ph) = t.per_hour else { return };
    let usd = estimate(ph, busy_ms, t.idle_seconds);
    let _ = record_use(&rent::ledger_dir(cfg), &t.name, usd, busy_ms, js::now_ms());
    let _ = b;
}

// ---------------------------------------------------------------- making an endpoint

/// RunPod's API (REST v2). v1 (rest.runpod.io) was retired on 15 Nov 2026.
pub const API: &str = "https://api.runpod.io/v2";

/// Whether the worker's Lamplight answers RunPod's health check itself (patch 0303, in Lamplight 50 and later, the
/// worker image's default since 8 Dec 2026). Set it to false for an image with Lamplight 49 or older: RunPod then
/// asks the worker's health answerer on 8081.
pub const LAMPLIGHT_DIRECT_HEALTH: bool = true;

/// The ports the worker uses (cloud/runpod-worker): Lamplight on 8080, and the health answerer on 8081 only for a
/// Lamplight without patch 0303.
pub fn worker_ports() -> Vec<&'static str> {
    if LAMPLIGHT_DIRECT_HEALTH { vec!["8080/http"] } else { vec!["8080/http", "8081/http"] }
}

/// What the person typed to make an endpoint.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub name: String,
    /// The worker image (cloud/runpod-worker), as published to a registry RunPod can pull from.
    pub image: String,
    /// The GGUF file: a full path on the volume, or (with `hf_model`) a file name in that model; empty: the worker uses
    /// the first one it finds.
    pub model_path: String,
    /// A Hugging Face model RunPod caches for the endpoint ("owner/name", optionally ":revision"), or empty.
    pub hf_model: String,
    /// The model's name, as it shows in Settings.
    pub model: String,
    pub card: String,
    pub per_hour: f64,
    pub storage_per_month: Option<f64>,
    /// A RunPod network volume holding the model (its id), or empty.
    pub volume: String,
    pub idle_seconds: u64,
    pub context: u64,
}

fn text(v: Option<&Value>, max: usize) -> String {
    v.and_then(Value::as_str).map(|s| s.trim().chars().filter(|c| !c.is_control()).take(max).collect()).unwrap_or_default()
}

/// Reads and checks the request. Err(words) says what to fix.
pub fn plan_of(bd: &Value) -> Result<Plan, String> {
    let name = text(get(bd, "name"), 60);
    let image = text(get(bd, "image"), 200);
    let model = text(get(bd, "model"), 160);
    let model_path = text(get(bd, "modelPath"), 300);
    let hf_model = text(get(bd, "hfModel"), 160);
    let volume = text(get(bd, "volume"), 60);
    let card = text(get(bd, "card"), 8);
    let per_hour = get(bd, "perHour").and_then(Value::as_f64).unwrap_or(0.0);
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || " .-_".contains(c)) {
        return Err("Give the endpoint a name of letters, digits, spaces, dots or dashes.".into());
    }
    if image.is_empty() || image.contains(char::is_whitespace) {
        return Err("Type the worker image as published (for example ghcr.io/owner/lightsmith-lamplight-worker:tag).".into());
    }
    if model.is_empty() {
        return Err("Type the model's name.".into());
    }
    if !hf_model.is_empty() && hf_repo(&hf_model).is_none() {
        return Err("Type the Hugging Face model as owner/name, as its page shows it (for example MouseWurX/Qwen4-35B-A3B-GGUF).".into());
    }
    let bare_file = !hf_model.is_empty() && !model_path.contains('/') && model_path.ends_with(".gguf");
    if !model_path.is_empty() && !bare_file && (!model_path.starts_with('/') || model_path.contains("..")) {
        return Err(if hf_model.is_empty() { "The model file must be a full path on the volume, such as /runpod-volume/model.gguf." } else { "The model file is its name in the Hugging Face model (such as model-IQ4_XS.gguf), or a full path on the volume." }.into());
    }
    if !volume.is_empty() && !volume.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("The network volume ID is letters, digits and dashes, as RunPod shows it.".into());
    }
    if !["24", "48", "80", "141"].contains(&card.as_str()) {
        return Err("Pick a card.".into());
    }
    if !(per_hour.is_finite() && per_hour > 0.0) {
        return Err("Type RunPod's serverless price an hour for this card, so the cost can be shown.".into());
    }
    let storage_per_month = get(bd, "storagePerMonth").and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0);
    let idle_seconds = get(bd, "idleSeconds").and_then(Value::as_u64).unwrap_or(60).clamp(5, 3600);
    let context = get(bd, "context").and_then(Value::as_u64).unwrap_or(32768).clamp(2048, 1_048_576);
    Ok(Plan { name, image, model_path, hf_model, model, card, per_hour, storage_per_month, volume, idle_seconds, context })
}

/// The serverless pool for one of these cards from RunPod's catalog (GET /v2/catalog/gpus): the first entry whose
/// `id` is one of `names` and that has a pool. The catalog may come as a list or inside `gpus`, `data` or `items`.
pub fn pool_for(catalog: &Value, names: &[String]) -> Option<String> {
    let list = match catalog {
        Value::Array(a) => a,
        v => ["gpus", "data", "items"].iter().find_map(|k| v.get(*k).and_then(Value::as_array))?,
    };
    for name in names {
        if let Some(p) = list.iter().find(|g| g["id"].as_str() == Some(name.as_str())).and_then(|g| g["pool"].as_str()).filter(|p| !p.is_empty()) {
            return Some(p.to_string());
        }
    }
    None
}

/// The card's RunPod GPU names (forge-tables.json rent.cards.<card>.runpod).
pub fn card_names(card: &str) -> Vec<String> {
    crate::forge::tables()["rent"]["cards"][card]["runpod"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// "owner/name" or "owner/name:revision" -> (owner, name, revision; "main" when not given). None when malformed.
pub fn hf_repo(s: &str) -> Option<(String, String, String)> {
    let (repo, rev) = s.split_once(':').unwrap_or((s, "main"));
    let (owner, name) = repo.split_once('/')?;
    let ok = |t: &str| !t.is_empty() && t.len() <= 96 && !t.starts_with('.') && t.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    (ok(owner) && ok(name) && ok(rev) && !name.contains('/')).then(|| (owner.to_string(), name.to_string(), rev.to_string()))
}

/// RunPod's model reference for a cached Hugging Face model (runpodctl's --model-reference form).
pub fn model_reference(hf: &str) -> Option<String> {
    hf_repo(hf).map(|(o, n, r)| format!("https://huggingface.co/{o}/{n}:{r}"))
}

/// Where RunPod puts a cached model on the worker (Hugging Face's cache layout).
pub fn cached_dir(hf: &str) -> Option<String> {
    hf_repo(hf).map(|(o, n, _)| format!("/runpod-volume/huggingface-cache/hub/models--{o}--{n}"))
}

/// The body of POST /v2/endpoints: a load balancing endpoint that runs the worker image, no workers until asked
/// (pay only while it works), at most one. `hf_token` (the saved HF_TOKEN, or empty) goes along only with a Hugging Face model,
/// so RunPod can fetch a private one.
pub fn create_body(p: &Plan, pool: &str, hf_token: &str) -> Value {
    // Lamplight 50 and later (patch 0303) answer 204 on /health while loading (LAMPLIGHT_HEALTH_LOADING=204), so RunPod
    // asks llama-server's /health on 8080 directly. Lamplight 49 and older answer 503: with LAMPLIGHT_DIRECT_HEALTH off,
    // RunPod asks the worker's health answerer on 8081 instead.
    let (health_port, health_path) = if LAMPLIGHT_DIRECT_HEALTH { ("8080", "/health") } else { ("8081", "/ping") };
    let mut env = json!({ "PORT": "8080", "PORT_HEALTH": health_port, "HEALTH_CHECK_PATH": health_path, "LAMPLIGHT_HEALTH_LOADING": "204", "CONTEXT": p.context.to_string() });
    if let Some(dir) = cached_dir(&p.hf_model) {
        env["MODEL_DIR"] = json!(dir);
        if !hf_token.is_empty() {
            env["HF_TOKEN"] = json!(hf_token);
        }
    }
    if p.model_path.starts_with('/') {
        env["MODEL_PATH"] = json!(p.model_path);
    } else if !p.model_path.is_empty() {
        env["MODEL_FILE"] = json!(p.model_path);
    }
    let mut body = json!({
        "name": format!("lightsmith-{}", p.name.to_ascii_lowercase().replace(' ', "-")),
        "type": "LOAD_BALANCER",
        "scaling": { "type": "REQUEST_COUNT", "requestCount": 1 },
        "image": p.image, "ports": worker_ports(), "env": env, "disk": 20,
        "gpu": { "pools": [pool], "count": 1 },
        "workers": { "min": 0, "max": 1, "idleTimeout": p.idle_seconds },
        "flashboot": "OFF",
    });
    if !p.volume.is_empty() {
        body["networkVolumes"] = json!([p.volume]);
    }
    body
}

/// Reads RunPod's answer to the create: the endpoint id and its address (requestUrls.base).
pub fn made(answer: &Value) -> Result<(String, String), String> {
    let id = answer["id"].as_str().filter(|s| !s.is_empty()).ok_or("RunPod's answer had no endpoint ID.")?;
    let base = answer["requestUrls"]["base"].as_str().map(str::to_string).or_else(|| endpoint_ok(id).then(|| format!("https://{id}.api.runpod.ai"))).unwrap_or_default();
    if !address_ok(&base) {
        return Err(format!("RunPod made endpoint {id} but gave no address Lightsmith can use. Remove it on RunPod's site, or add it here by its ID."));
    }
    Ok((id.to_string(), base.trim_end_matches('/').to_string()))
}

/// RunPod's error words from an answer, without the key.
fn api_error(status: u16, body: &str, key: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let said = ["message", "error", "detail"].iter().find_map(|k| v.get(*k).and_then(Value::as_str)).unwrap_or("").to_string();
    let said = if key.len() >= 8 { said.replace(key, "[key]") } else { said };
    match status {
        401 | 403 => "RunPod refused the key. Check the RUNPOD_API_KEY key in Settings.".into(),
        _ if said.is_empty() => format!("RunPod answered {status}."),
        _ => format!("RunPod answered {status}: {}", said.chars().take(300).collect::<String>()),
    }
}

/// One call to RunPod's API through `fetch` (the key on curl's standard input). Ok(status, JSON).
fn api(fetch: &dyn crate::outside::Fetch, method: &str, path: &str, key: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
    let mut headers = vec![("Authorization".to_string(), format!("Bearer {key}")), ("Accept".to_string(), "application/json".to_string())];
    let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
    if body.is_some() {
        headers.push(("Content-Type".to_string(), "application/json".to_string()));
    }
    let cut = std::sync::Arc::new(crate::outside::Cut::default());
    let mut o = fetch.send_web(method, &format!("{API}{path}"), &headers, &bytes, &cut).map_err(|_| "RunPod did not answer. Check the internet connection, then try again.".to_string())?;
    let mut text = String::new();
    let _ = std::io::Read::read_to_string(&mut o.body, &mut text);
    if !(200..300).contains(&o.status) {
        return Err(api_error(o.status, &text, key));
    }
    Ok((o.status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// POST /api/serverless/create: makes the endpoint on RunPod and adds it here. Making it costs nothing until a
/// worker runs (no workers until asked); the panel shows the price before the press. Only on this computer.
/// RunPod's GraphQL address. Cached models have no REST v2 field, so they go through `saveEndpoint`, as RunPod's own
/// console and runpodctl do (runpodctl internal/api/endpoints.go, UpdateEndpointModels).
pub const GRAPHQL: &str = "https://api.runpod.io/graphql";

/// Reads an endpoint's saveEndpoint fields (saveEndpoint replaces the whole config, so they go back as read).
pub const CONFIG_QUERY: &str = "query EndpointConfig($id: String!) { myself { endpoint(id: $id) { id name templateId gpuIds gpuCount instanceIds workersMin workersMax locations networkVolumeId networkVolumeIds { networkVolumeId } idleTimeout scalerType scalerValue executionTimeoutMs minCudaVersion flashBootType } } }";
pub const SAVE_MUTATION: &str = "mutation SaveEndpoint($input: EndpointInput!) { saveEndpoint(input: $input) { id modelReferences } }";

/// The saveEndpoint input: the endpoint's config as read, with the model reference set. Err when the read is not
/// one Lightsmith understands (no GPU selection), so nothing is written that drops it.
pub fn save_input(id: &str, cfg: &Value, reference: &str) -> Result<Value, String> {
    let gpu_ids = cfg["gpuIds"].as_str().unwrap_or("");
    if gpu_ids.is_empty() && cfg["instanceIds"].as_array().map_or(true, |a| a.is_empty()) {
        return Err("RunPod's endpoint shows no card choice, so the model was not attached.".into());
    }
    let mut input = json!({ "id": id, "modelReferences": [reference] });
    for k in ["name", "templateId", "gpuIds", "gpuCount", "instanceIds", "workersMin", "workersMax", "locations", "networkVolumeId", "idleTimeout", "scalerType", "scalerValue", "executionTimeoutMs", "minCudaVersion"] {
        if let Some(v) = cfg.get(k).filter(|v| !v.is_null()) {
            input[k] = v.clone();
        }
    }
    let vols: Vec<Value> = cfg["networkVolumeIds"].as_array().map(|a| a.iter().filter_map(|v| v["networkVolumeId"].as_str()).map(|id| json!({ "networkVolumeId": id })).collect()).unwrap_or_default();
    input["networkVolumeIds"] = json!(vols);
    input["flashBootType"] = json!(cfg["flashBootType"].as_str().filter(|s| !s.is_empty()).unwrap_or("OFF"));
    Ok(input)
}

/// One GraphQL call. GraphQL answers errors with 200 and an `errors` list: that comes back as Err.
fn graphql(fetch: &dyn crate::outside::Fetch, key: &str, query: &str, vars: Value) -> Result<Value, String> {
    let headers = vec![("Authorization".to_string(), format!("Bearer {key}")), ("Content-Type".to_string(), "application/json".to_string()), ("Accept".to_string(), "application/json".to_string())];
    let body = json!({ "query": query, "variables": vars }).to_string().into_bytes();
    let cut = std::sync::Arc::new(crate::outside::Cut::default());
    let mut o = fetch.send_web("POST", GRAPHQL, &headers, &body, &cut).map_err(|_| "RunPod did not answer. Check the internet connection, then try again.".to_string())?;
    let mut text = String::new();
    let _ = std::io::Read::read_to_string(&mut o.body, &mut text);
    if !(200..300).contains(&o.status) {
        return Err(api_error(o.status, &text, key));
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if let Some(m) = v["errors"].get(0).and_then(|e| e["message"].as_str()) {
        let m = if key.len() >= 8 { m.replace(key, "[key]") } else { m.to_string() };
        return Err(format!("RunPod said: {}", m.chars().take(300).collect::<String>()));
    }
    Ok(v["data"].clone())
}

/// Attaches a cached Hugging Face model to a made endpoint, then checks the endpoint is still a load balancer.
pub fn attach_model(fetch: &dyn crate::outside::Fetch, key: &str, id: &str, hf: &str) -> Result<(), String> {
    let reference = model_reference(hf).ok_or("The Hugging Face model name is not one RunPod takes.")?;
    let data = graphql(fetch, key, CONFIG_QUERY, json!({ "id": id }))?;
    let cfg = &data["myself"]["endpoint"];
    if !cfg.is_object() {
        return Err("RunPod did not show the new endpoint's settings.".into());
    }
    let saved = graphql(fetch, key, SAVE_MUTATION, json!({ "input": save_input(id, cfg, &reference)? }))?;
    if !saved["saveEndpoint"]["modelReferences"].as_array().map_or(false, |a| a.iter().any(|r| r.as_str() == Some(reference.as_str()))) {
        return Err("RunPod did not keep the model on the endpoint.".into());
    }
    match api(fetch, "GET", &format!("/endpoints/{id}"), key, None) {
        Ok((_, v)) if v["type"].as_str().map_or(false, |t| t != "LOAD_BALANCER") => Err(format!("RunPod changed the endpoint's type to {} when the model was attached.", v["type"].as_str().unwrap_or(""))),
        _ => Ok(()),
    }
}

pub fn post_create(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Rented GPUs can only be used from this computer itself.");
    }
    let cfg = b.cfg();
    let Some(st) = rent::rentals_of_pub(&cfg) else { return Reply::err(500, "The rented GPU settings could not be read.") };
    let no = |why: String| Reply::ok(json!({ "ok": false, "why": why }));
    if st["enabled"].get(SERVICE) != Some(&json!(true)) {
        return no("RunPod (serverless) is off. Turn it on first; its privacy card shows where the chat goes.".into());
    }
    let p = match plan_of(c.body.as_ref().unwrap_or(&Value::Null)) {
        Ok(p) => p,
        Err(why) => return no(why),
    };
    let key = crate::rooms::rent_key(&cfg, &b.machine, &b.locked_box(), "RUNPOD_API_KEY");
    if key.is_empty() {
        return no("No RunPod key yet: add RUNPOD_API_KEY in Settings.".into());
    }
    let catalog = match api(b.fetch.as_ref(), "GET", "/catalog/gpus?product=SERVERLESS", &key, None) {
        Ok((_, v)) => v,
        Err(why) => return no(why),
    };
    let names = card_names(&p.card);
    let Some(pool) = pool_for(&catalog, &names) else {
        return no(format!("RunPod's serverless catalog has no pool for the {} right now ({}).", rent::card_name_pub(&p.card), names.join(", ")));
    };
    let hf_token = if p.hf_model.is_empty() { String::new() } else { crate::lab_hf::key_value(b, &cfg, "HF_TOKEN") };
    let answer = match api(b.fetch.as_ref(), "POST", "/endpoints", &key, Some(&create_body(&p, &pool, &hf_token))) {
        Ok((_, v)) => v,
        Err(why) => return no(why),
    };
    let (endpoint, address) = match made(&answer) {
        Ok(x) => x,
        Err(why) => return no(why),
    };
    let mut warn = String::new();
    if !p.hf_model.is_empty() {
        if let Err(why) = attach_model(b.fetch.as_ref(), &key, &endpoint, &p.hf_model) {
            warn = format!(" The model was not attached: {why} Attach {} on RunPod's endpoint page (Model), or remove the endpoint.", p.hf_model);
        }
    }
    let mut raw = json!({ "service": SERVICE, "name": p.name, "model": p.model, "card": p.card, "perHour": p.per_hour, "endpointId": endpoint, "address": address, "idleSeconds": p.idle_seconds });
    if let Some(s) = p.storage_per_month {
        raw["storagePerMonth"] = json!(s);
    }
    match rent::add_made(b, &raw) {
        Ok(id) => Reply::ok(json!({ "ok": true, "added": id, "endpointId": endpoint, "words": format!("Made {} on RunPod. No worker runs until you press Wake or chat.{warn}", p.name), "attached": warn.is_empty() && !p.hf_model.is_empty() })),
        Err(why) => no(format!("RunPod made endpoint {endpoint}, but {why} Add it here by its ID.")),
    }
}

// ---------------------------------------------------------------- the chat on an endpoint

/// The main brain's id for an endpoint: "serverless:<rental id>".
pub const PREFIX: &str = "serverless:";

pub fn is_serverless(model: &str) -> bool {
    model.starts_with(PREFIX)
}

/// One health ask through the chat's way to the web (the key on curl's standard input).
pub fn ping_via(fetch: &dyn crate::outside::Fetch, base: &str, key: &str) -> Health {
    let headers = vec![("Authorization".to_string(), format!("Bearer {key}"))];
    let cut = std::sync::Arc::new(crate::outside::Cut::default());
    let r = fetch.send_web("GET", &format!("{base}/ping"), &headers, &[], &cut).map(|mut o| {
        let mut body = String::new();
        let _ = std::io::Read::read_to_string(&mut o.body, &mut body);
        WebReply { status: o.status, body }
    });
    health_of(&r)
}

/// What the chat needs for the endpoint a "serverless:" id names: the remote (Lamplight's API, unchanged body) and
/// the endpoint, or the words that say what to fix.
pub fn remote_for(cfg: &Value, id: &str, key: &dyn Fn(&str) -> String) -> Result<(crate::agent::remote::Remote, Target), String> {
    let rid = id.strip_prefix(PREFIX).unwrap_or("");
    let st = rent::rentals_of_pub(cfg).ok_or("The rented GPU settings could not be read.")?;
    let r = endpoints(&st).into_iter().find(|r| r["id"] == rid).ok_or("That serverless endpoint is no longer in Settings. Pick another brain in Models.")?;
    if st["enabled"].get(SERVICE) != Some(&json!(true)) {
        return Err("RunPod (serverless) is off. Turn it on in Settings, Models, Serverless cloud GPUs.".into());
    }
    let (Some(base), Some(chat_base)) = (base(&r), chat_base(&r)) else { return Err("This endpoint has no address yet.".into()) };
    let k = key("RUNPOD_API_KEY");
    if k.trim().is_empty() {
        return Err("No RunPod key yet: add RUNPOD_API_KEY in Settings.".into());
    }
    let name = js::string(get(&r, "name"));
    let t = Target { id: rid.to_string(), name: name.clone(), chat_base: chat_base.clone(), base, key: k.clone(), per_hour: per_hour(&r), idle_seconds: idle_seconds(&r) };
    let remote = crate::agent::remote::Remote { name, base: chat_base, key: k, model: js::string(get(&r, "model")), style: crate::agent::remote::Style::Lamplight, extra: Default::default() };
    Ok((remote, t))
}

/// The endpoint in the Rented brain slot for a job that isn't chat (the Library's Pull out facts): its target and
/// the remote that talks to it, or the words that say what to fix. Checks the month's limit, since using it bills.
pub fn job_target(b: &Brain) -> Result<(Target, crate::agent::remote::Remote), String> {
    let cfg = b.cfg();
    let st = rent::rentals_of_pub(&cfg).ok_or("The rented GPU settings could not be read.")?;
    let cur = st["current"].as_str().unwrap_or("");
    let r = endpoints(&st).into_iter().find(|r| !cur.is_empty() && r["id"] == cur).ok_or("Pick a serverless endpoint as your rented brain first (Settings, Models, Serverless cloud GPUs, Use in chat).")?;
    let t = target(b, &cfg, &st, &r)?;
    month_room(rent::month_spent_pub(b, &cfg), &st["caps"])?;
    let remote = crate::agent::remote::Remote { name: t.name.clone(), base: t.chat_base.clone(), key: t.key.clone(), model: js::string(get(&r, "model")), style: crate::agent::remote::Style::Lamplight, extra: Default::default() };
    Ok((t, remote))
}

/// The rented endpoint a Library job would use, for the panel: its name and price an hour, never the key.
pub fn job_view(b: &Brain) -> Value {
    let cfg = b.cfg();
    let Some(st) = rent::rentals_of_pub(&cfg) else { return Value::Null };
    let cur = st["current"].as_str().unwrap_or("");
    match endpoints(&st).into_iter().find(|r| !cur.is_empty() && r["id"] == cur) {
        Some(r) => json!({ "name": js::string(get(&r, "name")), "model": js::string(get(&r, "model")), "perHour": per_hour(&r) }),
        None => Value::Null,
    }
}

/// The line the chat shows while it wakes an endpoint.
pub fn waking_line(t: &Target) -> String {
    let price = t.per_hour.map(|h| format!(" It bills about {} an hour while a worker is up.", rent::money_text(h))).unwrap_or_default();
    format!("Starting {} on RunPod. Your chat goes to RunPod and the worker there. A big model can take several minutes to load the first time.{price}", t.name)
}

/// Adds a stretch of chat on an endpoint to the ledger (no idle tail: the wake counted it once).
pub fn record_chat(cfg: &Value, t: &Target, busy_ms: f64, idle: bool) {
    let Some(ph) = t.per_hour else { return };
    let usd = estimate(ph, busy_ms, if idle { t.idle_seconds } else { 0.0 });
    let _ = record_use(&rent::ledger_dir(cfg), &t.name, usd, busy_ms, js::now_ms());
}

/// POST /api/serverless/use {id}: the main brain becomes this endpoint (models.bob = "serverless:<id>", and the
/// Rented brain slot). Only on this computer, with the service on.
pub fn post_use(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The main brain can only be changed on this computer itself.");
    }
    let id = js::string_or_empty(c.body.as_ref().and_then(|v| get(v, "id")));
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    let Some(mut st) = rent::rentals_of_pub(&s.cfg) else { return Reply::err(500, "The rented GPU settings could not be read.") };
    if !endpoints(&st).iter().any(|r| r["id"] == id.as_str()) {
        return Reply::err(404, "No such endpoint.");
    }
    if st["enabled"].get(SERVICE) != Some(&json!(true)) {
        return Reply::ok(json!({ "ok": false, "why": "RunPod (serverless) is off. Turn it on first." }));
    }
    st["current"] = json!(id);
    let mut models = js::spread(get(&s.cfg, "models"));
    models.insert("bob".into(), json!(format!("{PREFIX}{id}")));
    if let Err(e) = s.save(&json!({ "models": Value::Object(models), "rentals": st })) {
        return Reply::err(409, &e.to_string());
    }
    crate::logbook::log(&s.cfg, "settings", &format!("now using {PREFIX}{id}"));
    Reply::ok(json!({ "ok": true, "id": format!("{PREFIX}{id}") }))
}

// ---------------------------------------------------------------- routes

fn endpoints(st: &Value) -> Vec<Value> {
    st["list"].as_array().map(|l| l.iter().filter(|r| r["service"] == SERVICE).cloned().collect()).unwrap_or_default()
}

/// GET /api/serverless: the endpoints, their prices, this month's spending and limit. Never a key; asks nothing on
/// the web.
pub fn get_view(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let Some(st) = rent::rentals_of_pub(&cfg) else { return Reply::err(500, "The rented GPU settings could not be read.") };
    let spent = rent::month_spent_pub(b, &cfg);
    let key_found = !crate::rooms::rent_key(&cfg, &b.machine, &b.locked_box(), "RUNPOD_API_KEY").is_empty();
    let on = st["enabled"].get(SERVICE) == Some(&json!(true));
    let list: Vec<Value> = endpoints(&st)
        .iter()
        .map(|r| {
            json!({
                "id": r["id"], "name": r["name"], "model": r["model"], "endpointId": get(r, "endpointId").cloned().unwrap_or(json!("")),
                "address": base(r).unwrap_or_default(), "card": r["card"], "cardName": rent::card_name_pub(&js::string(get(r, "card"))),
                "perHour": per_hour(r), "storagePerMonth": storage_per_month(r), "price": cost_line(r),
                "inSlot": cfg.pointer("/models/bob").and_then(Value::as_str) == Some(format!("{PREFIX}{}", js::string(get(r, "id"))).as_str()),
            })
        })
        .collect();
    let storage: f64 = endpoints(&st).iter().filter_map(storage_per_month).sum();
    Reply::ok(json!({
        "on": on, "keyFound": key_found, "endpoints": list, "caps": st["caps"],
        "spent": (spent * 100.0).round() / 100.0, "spentText": rent::money_text(spent),
        "storageText": if storage > 0.0 { format!("{} a month for storage", rent::money_text(storage)) } else { String::new() },
    }))
}

fn pick(b: &Brain, c: &Call) -> Result<(Value, Value, Target), Reply> {
    if !c.local {
        return Err(Reply::err(403, "Rented GPUs can only be used from this computer itself."));
    }
    let cfg = b.cfg();
    let st = rent::rentals_of_pub(&cfg).ok_or_else(|| Reply::err(500, "The rented GPU settings could not be read."))?;
    let id = c.body.as_ref().and_then(|bd| get(bd, "id")).cloned().unwrap_or(Value::Null);
    let r = endpoints(&st).into_iter().find(|r| r["id"] == id && !id.is_null()).ok_or_else(|| Reply::err(404, "No such endpoint."))?;
    let t = target(b, &cfg, &st, &r).map_err(|why| Reply::json(200, json!({ "ok": false, "why": why })))?;
    Ok((cfg, st, t))
}

/// POST /api/serverless/wake {id}: wakes the endpoint and waits until a worker answers (or the time limit). This
/// starts billing, so it checks the month's limit first. The answer comes when the wait ends.
pub fn post_wake(b: &Brain, c: &Call) -> Reply {
    let (cfg, st, t) = match pick(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    if let Err(why) = month_room(rent::month_spent_pub(b, &cfg), &st["caps"]) {
        return Reply::ok(json!({ "ok": false, "why": why }));
    }
    let mins = get(&st["caps"], "minutes").and_then(Value::as_f64).unwrap_or(0.0);
    let limit = if mins > 0.0 { Duration::from_secs((mins * 60.0) as u64) } else { WAKE_LIMIT };
    let started = js::now_ms();
    let woke = wake(b.outside.as_ref(), &t.base, &t.key, limit, &|d| std::thread::sleep(d), &mut |_, _| {});
    crate::logbook::log(&cfg, "settings", &format!("serverless endpoint woken: {} ({})", t.name, match &woke { Woke::Ready(_) => "ready", Woke::NotReady { .. } => "not ready" }));
    // The time spent starting is billed too (the worker runs while it loads).
    after_use(b, &cfg, &t, js::now_ms() - started);
    match woke {
        Woke::Ready(s) => Reply::ok(json!({ "ok": true, "state": "ready", "waited": s, "words": format!("Ready after {}.", minutes_text(s)) })),
        Woke::NotReady { why, waited } => Reply::ok(json!({ "ok": false, "state": "asleep", "waited": waited, "why": why })),
    }
}

/// POST /api/serverless/status {id}: one health ask, no waiting. May start a worker on RunPod's side (see `wake`).
pub fn post_status(b: &Brain, c: &Call) -> Reply {
    let (_cfg, _st, t) = match pick(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (state, words) = match ask_health(b.outside.as_ref(), &t.base, &t.key) {
        Health::Ready => ("ready", "Ready: a worker is up and billing.".to_string()),
        Health::Loading => ("loading", "Loading: a worker is up and loading the model.".to_string()),
        Health::Starting => ("starting", "Starting: RunPod is finding a card.".to_string()),
        Health::NoAnswer => ("unknown", "No answer from RunPod.".to_string()),
        Health::Refused(why) => ("refused", why),
    };
    Reply::ok(json!({ "ok": true, "state": state, "words": words }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Fake {
        answers: Mutex<Vec<Result<WebReply, String>>>,
        asked: Mutex<Vec<(String, Vec<(String, String)>)>>,
    }

    impl Outside for Fake {
        fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
            None
        }
        fn get(&self, url: &str, headers: &[(String, String)]) -> Result<WebReply, String> {
            self.asked.lock().unwrap().push((url.into(), headers.to_vec()));
            let mut a = self.answers.lock().unwrap();
            if a.len() > 1 {
                a.remove(0)
            } else {
                a[0].clone()
            }
        }
    }

    fn fake(answers: Vec<Result<WebReply, String>>) -> Fake {
        Fake { answers: Mutex::new(answers), asked: Mutex::new(vec![]) }
    }

    fn w(status: u16, body: &str) -> Result<WebReply, String> {
        Ok(WebReply { status, body: body.into() })
    }

    const KEY: &str = "made-up-key-0000";

    #[test]
    fn the_address_comes_only_from_a_plain_endpoint_id() {
        assert_eq!(base(&json!({ "endpointId": "abc123xyz" })).as_deref(), Some("https://abc123xyz.api.runpod.ai"));
        assert_eq!(chat_base(&json!({ "endpointId": "abc123xyz" })).as_deref(), Some("https://abc123xyz.api.runpod.ai/v1"));
        for bad in ["", "ab", "ABC123", "a_b_c_d", "evil.com/x", "-abcd", "abc 123"] {
            assert_eq!(base(&json!({ "endpointId": bad })), None, "{bad}");
        }
        assert_eq!(base(&json!({})), None);
    }

    #[test]
    fn health_reads_each_answer() {
        assert_eq!(health_of(&w(200, "{\"status\":\"healthy\"}")), Health::Ready);
        assert_eq!(health_of(&w(204, "")), Health::Loading);
        assert_eq!(health_of(&w(400, "{\"error\":\"no workers available\"}")), Health::Starting);
        assert_eq!(health_of(&w(200, "{\"error\":\"No workers available\"}")), Health::Starting);
        assert_eq!(health_of(&w(502, "")), Health::Starting);
        assert_eq!(health_of(&Err("fetch failed".into())), Health::NoAnswer);
        assert!(matches!(health_of(&w(401, "")), Health::Refused(s) if s.contains("key")));
        assert!(matches!(health_of(&w(404, "")), Health::Refused(s) if s.contains("endpoint")));
        assert!(matches!(health_of(&w(418, "")), Health::Refused(s) if s.contains("418")));
    }

    #[test]
    fn a_wake_waits_through_starting_and_loading() {
        let f = fake(vec![w(400, "no workers available"), w(400, "no workers available"), w(204, ""), w(200, "ok")]);
        let slept = Mutex::new(0u64);
        let mut heard = vec![];
        let r = wake(&f, "https://abcd1234.api.runpod.ai", KEY, WAKE_LIMIT, &|d| *slept.lock().unwrap() += d.as_secs(), &mut |h, s| heard.push((h.clone(), s)));
        assert_eq!(r, Woke::Ready(13));
        assert_eq!(*slept.lock().unwrap(), 13);
        assert_eq!(heard, vec![(Health::Starting, 0), (Health::Loading, 8), (Health::Ready, 13)]);
        let asked = f.asked.lock().unwrap();
        assert_eq!(asked.len(), 4);
        assert_eq!(asked[0].0, "https://abcd1234.api.runpod.ai/ping");
        assert_eq!(asked[0].1, vec![("Authorization".to_string(), format!("Bearer {KEY}"))]);
    }

    #[test]
    fn a_wake_stops_at_a_refusal_and_at_the_limit() {
        let f = fake(vec![w(401, "")]);
        let r = wake(&f, "https://abcd1234.api.runpod.ai", KEY, WAKE_LIMIT, &|_| {}, &mut |_, _| {});
        assert!(matches!(r, Woke::NotReady { ref why, waited: 0 } if why.contains("key")));
        assert_eq!(f.asked.lock().unwrap().len(), 1);

        let f = fake(vec![w(204, "")]);
        let r = wake(&f, "https://abcd1234.api.runpod.ai", KEY, Duration::from_secs(120), &|_| {}, &mut |_, _| {});
        match r {
            Woke::NotReady { why, waited } => {
                assert!(waited <= 120, "{waited}");
                assert!(why.contains("still loading"), "{why}");
            }
            r => panic!("{r:?}"),
        }

        let f = fake(vec![Err("fetch failed".into())]);
        let r = wake(&f, "https://abcd1234.api.runpod.ai", KEY, Duration::from_secs(30), &|_| {}, &mut |_, _| {});
        assert!(matches!(r, Woke::NotReady { ref why, .. } if why.contains("did not answer")));
    }

    #[test]
    fn a_key_never_shows_in_the_words() {
        let f = fake(vec![w(401, KEY), w(418, KEY)]);
        for _ in 0..2 {
            let r = wake(&f, "https://abcd1234.api.runpod.ai", KEY, WAKE_LIMIT, &|_| {}, &mut |_, _| {});
            assert!(matches!(r, Woke::NotReady { ref why, .. } if !why.contains(KEY)));
        }
    }

    #[test]
    fn prices_read_as_words_and_never_guess() {
        assert_eq!(cost_line(&json!({ "perHour": 6.99, "storagePerMonth": 7.77 })), "about $6.99 an hour while it works, plus $7.77 a month for storage");
        assert_eq!(cost_line(&json!({ "perHour": 6.99 })), "about $6.99 an hour while it works");
        assert!(cost_line(&json!({ "card": "141" })).starts_with("hourly price not set"));
        // Ten minutes up plus the 5 idle seconds at $7.20 an hour.
        let usd = estimate(7.2, 600_000.0, IDLE_SECONDS);
        assert!((usd - 1.21).abs() < 1e-9, "{usd}");
    }

    #[test]
    fn the_months_limit_stops_a_wake() {
        assert!(month_room(10.0, &json!({ "month": 0 })).is_ok());
        assert!(month_room(9.99, &json!({ "month": 10 })).is_ok());
        let e = month_room(10.0, &json!({ "month": 10 })).unwrap_err();
        assert!(e.contains("$10.00"), "{e}");
    }

    #[test]
    fn use_goes_in_the_ledger_as_an_estimate() {
        let dir = std::env::temp_dir().join(format!("ls-serverless-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("rentals-ledger.json"), r#"[{"at":1,"name":"old","usd":2}]"#).unwrap();
        record_use(&dir, "Flash-Next", 1.2345678, 90_000.0, 1_000.0).unwrap();
        let rows = js::read_json_strict(&dir.join("rentals-ledger.json")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(rows[0]["name"], "old");
        assert_eq!(rows[1], json!({ "at": 1000, "name": "Flash-Next", "service": SERVICE, "usd": 1.2346, "minutes": 1.5, "guessed": true }));
    }
    #[test]
    fn an_address_from_runpod_wins_over_the_id() {
        assert!(address_ok("https://ep-abc123.api.runpod.ai"));
        assert!(!address_ok("https://evil.example/runpod.ai"));
        assert!(!address_ok("http://ep.api.runpod.ai"));
        assert_eq!(base(&json!({ "endpointId": "ep_abc123", "address": "https://ep-abc123.api.runpod.ai/" })).as_deref(), Some("https://ep-abc123.api.runpod.ai"));
        assert_eq!(base(&json!({ "endpointId": "ep_abc123" })), None);
    }

    fn good_plan() -> Value {
        json!({ "name": "Flash Next", "image": "ghcr.io/owner/worker:1", "model": "Qwen3.8-Flash-Next", "modelPath": "/runpod-volume/flash.gguf", "card": "141", "perHour": 6.99, "storagePerMonth": 7.77, "volume": "vol_xyz" })
    }

    #[test]
    fn a_plan_needs_every_part_and_a_price() {
        assert!(plan_of(&good_plan()).is_ok());
        for (k, v) in [("name", json!("")), ("image", json!("")), ("model", json!("")), ("modelPath", json!("relative.gguf")), ("modelPath", json!("/a/../b")), ("card", json!("7")), ("perHour", json!(0)), ("volume", json!("a b"))] {
            let mut p = good_plan();
            p[k] = v.clone();
            assert!(plan_of(&p).is_err(), "{k}={v}");
        }
    }

    #[test]
    fn the_pool_comes_from_the_catalog_in_any_wrapping() {
        let names = vec!["NVIDIA H200".to_string()];
        let list = json!([{ "id": "NVIDIA L40", "pool": "ADA_48" }, { "id": "NVIDIA H200", "pool": "HOPPER_141" }]);
        assert_eq!(pool_for(&list, &names).as_deref(), Some("HOPPER_141"));
        assert_eq!(pool_for(&json!({ "gpus": list.clone() }), &names).as_deref(), Some("HOPPER_141"));
        assert_eq!(pool_for(&json!({ "gpus": [{ "id": "NVIDIA H200", "pool": "" }] }), &names), None);
        assert_eq!(pool_for(&json!({ "nothing": 1 }), &names), None);
        assert!(card_names("141").contains(&"NVIDIA H200".to_string()));
    }

    #[test]
    fn the_endpoint_runs_no_worker_until_asked() {
        let p = plan_of(&good_plan()).unwrap();
        let b = create_body(&p, "HOPPER_141", "hf_made_up");
        assert_eq!(b["type"], "LOAD_BALANCER");
        assert_eq!(b["scaling"], json!({ "type": "REQUEST_COUNT", "requestCount": 1 }));
        assert_eq!(b["workers"], json!({ "min": 0, "max": 1, "idleTimeout": 60 }));
        assert_eq!(b["gpu"], json!({ "pools": ["HOPPER_141"], "count": 1 }));
        assert_eq!(b["env"]["MODEL_PATH"], "/runpod-volume/flash.gguf");
        assert_eq!(b["env"]["PORT_HEALTH"], "8080", "Lamplight 50 answers RunPod itself");
        assert_eq!(b["env"]["HEALTH_CHECK_PATH"], "/health");
        assert_eq!(b["ports"], json!(["8080/http"]));
        assert_eq!(b["env"]["LAMPLIGHT_HEALTH_LOADING"], "204");
        assert_eq!(b["networkVolumes"], json!(["vol_xyz"]));
        assert_eq!(b["name"], "lightsmith-flash-next");
        assert!(b.get("env").unwrap().as_object().unwrap().keys().all(|k| !k.contains("KEY")), "no key goes to the endpoint");
    }

    #[test]
    fn a_hugging_face_model_is_cached_by_runpod() {
        let mut bd = good_plan();
        bd["hfModel"] = json!("MouseWurX/Qwen4-35B-A3B-GGUF");
        bd["modelPath"] = json!("Qwen4-35B-A3B-IQ4_XS.gguf");
        bd["volume"] = json!("");
        let p = plan_of(&bd).unwrap();
        assert_eq!(model_reference(&p.hf_model).unwrap(), "https://huggingface.co/MouseWurX/Qwen4-35B-A3B-GGUF:main");
        let b = create_body(&p, "ADA_48", "hf_made_up");
        assert_eq!(b["env"]["MODEL_DIR"], "/runpod-volume/huggingface-cache/hub/models--MouseWurX--Qwen4-35B-A3B-GGUF");
        assert_eq!(b["env"]["MODEL_FILE"], "Qwen4-35B-A3B-IQ4_XS.gguf");
        assert_eq!(b["env"]["HF_TOKEN"], "hf_made_up");
        assert!(b["env"].get("MODEL_PATH").is_none() && b.get("networkVolumes").is_none());
        assert!(create_body(&p, "ADA_48", "")["env"].get("HF_TOKEN").is_none());
        assert_eq!(model_reference("o/n:v2").unwrap(), "https://huggingface.co/o/n:v2");
        for bad in ["noslash", "o/n/extra", "../x", "o/", "o/n:", "o n/x"] {
            assert!(hf_repo(bad).is_none(), "{bad}");
        }
        bd["hfModel"] = json!("bad name");
        assert!(plan_of(&bd).is_err());
        bd["hfModel"] = json!("");
        assert!(plan_of(&bd).is_err(), "a bare file name needs a Hugging Face model");
    }

    #[test]
    fn attaching_the_model_keeps_the_endpoint_as_read() {
        let cfg = json!({ "id": "ep1", "name": "lightsmith-q", "templateId": "t1", "gpuIds": "ADA_48", "gpuCount": 1, "instanceIds": null, "workersMin": 0, "workersMax": 1, "locations": null, "networkVolumeId": null, "networkVolumeIds": [], "idleTimeout": 60, "scalerType": "REQUEST_COUNT", "scalerValue": 1, "executionTimeoutMs": 600000, "minCudaVersion": null, "flashBootType": null });
        let i = save_input("ep1", &cfg, "https://huggingface.co/o/n:main").unwrap();
        assert_eq!(i["modelReferences"], json!(["https://huggingface.co/o/n:main"]));
        assert_eq!(i["templateId"], "t1");
        assert_eq!(i["gpuIds"], "ADA_48");
        assert_eq!(i["workersMax"], 1);
        assert_eq!(i["flashBootType"], "OFF");
        assert!(i.get("locations").is_none());
        assert!(save_input("ep1", &json!({ "gpuIds": "" }), "r").is_err(), "never writes a config without its card choice");
    }

    #[test]
    fn runpods_answer_gives_the_id_and_address() {
        assert_eq!(made(&json!({ "id": "ep_abc123", "requestUrls": { "base": "https://ep-abc123.api.runpod.ai", "health": "https://ep-abc123.api.runpod.ai/ping" } })).unwrap(), ("ep_abc123".to_string(), "https://ep-abc123.api.runpod.ai".to_string()));
        assert_eq!(made(&json!({ "id": "abc123xyz" })).unwrap().1, "https://abc123xyz.api.runpod.ai");
        assert!(made(&json!({ "id": "ep_abc123" })).unwrap_err().contains("ep_abc123"));
        assert!(made(&json!({})).is_err());
        assert_eq!(api_error(401, "{}", KEY), "RunPod refused the key. Check the RUNPOD_API_KEY key in Settings.");
        assert!(!api_error(400, &format!("{{\"message\":\"bad {KEY}\"}}"), KEY).contains(KEY));
    }
    #[test]
    fn a_serverless_brain_is_lamplight_elsewhere() {
        let cfg = json!({ "rentals": { "enabled": { "runpod-serverless": true }, "list": [{ "id": "abcd1234", "service": "runpod-serverless", "model": "Flash-Next", "name": "Flash-Next", "card": "141", "perHour": 7.2, "endpointId": "abc123xyz" }] } });
        let (r, t) = remote_for(&cfg, "serverless:abcd1234", &|k| if k == "RUNPOD_API_KEY" { KEY.into() } else { String::new() }).unwrap();
        assert_eq!(r.base, "https://abc123xyz.api.runpod.ai/v1");
        assert_eq!(r.model, "Flash-Next");
        assert!(matches!(r.style, crate::agent::remote::Style::Lamplight));
        assert_eq!(t.base, "https://abc123xyz.api.runpod.ai");
        assert!(waking_line(&t).contains("$7.20 an hour"));
        assert!(remote_for(&cfg, "serverless:abcd1234", &|_| String::new()).unwrap_err().contains("RUNPOD_API_KEY"));
        assert!(remote_for(&cfg, "serverless:nope0000", &|_| KEY.into()).is_err());
        let mut off = cfg.clone();
        off["rentals"]["enabled"]["runpod-serverless"] = json!(false);
        assert!(remote_for(&off, "serverless:abcd1234", &|_| KEY.into()).unwrap_err().contains("off"));
        assert!(is_serverless("serverless:abcd1234") && !is_serverless("cloud:x/y"));
    }
}
