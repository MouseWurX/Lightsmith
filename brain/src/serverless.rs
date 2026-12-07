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

/// The endpoint's own address, or None when the rental names no good endpoint id.
pub fn base(r: &Value) -> Option<String> {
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
    let mut waited = 0u64;
    let mut last: Option<Health> = None;
    let mut i = 0usize;
    loop {
        let h = ask_health(out, base, key);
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
                "inSlot": st["current"] == r["id"],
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
}
