//! Rented GPUs: the settings, money, spending list and model lists behind Settings, Rented GPUs and the rental slot
//! (rental-routes.js, with those parts of rental.js). Starting, asking and stopping what is hired is rental_run.rs.
//!
//! A web call (the service's model list, for Find and Check the price) goes through `Outside`, or `Fetch` for a plain
//! http address, with the key in a header only; tests use fakes and never a real service.

use crate::config::Settings;
use crate::js::{self, get, truthy};
use crate::outside::Outside;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};

/// rental.js CARDS, SERVICES, CARD_COUNTS (data/forge-tables.json, crates/brain/tools/forge-tables.mjs).
fn table() -> &'static Value {
    &crate::forge::tables()["rent"]
}

pub(crate) fn services() -> &'static [Value] {
    table()["services"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// serviceOf(id): a strict match on a service's id, so only text finds one.
pub(crate) fn service_of(id: Option<&Value>) -> Option<&'static Value> {
    let id = id?.as_str()?;
    services().iter().find(|s| s["id"] == id)
}

fn s_str(s: &Value, k: &str) -> String {
    s.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The names every object answers to through its prototype: `CARDS[x]` or `prices[x]` is truthy for these.
const PROTO: [&str; 12] = ["constructor", "__proto__", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__", "hasOwnProperty", "isPrototypeOf", "propertyIsEnumerable", "toLocaleString", "toString", "valueOf"];

/// `CARDS[id]`: a card, a prototype's function (truthy, with only a name), or nothing.
enum Card {
    Real(&'static Value),
    Proto(&'static str),
}

fn card_of(id: &str) -> Option<Card> {
    if let Some(c) = table()["cards"].get(id) {
        return Some(Card::Real(c));
    }
    PROTO.iter().find(|p| **p == id).map(|p| Card::Proto(p))
}

/// `CARDS[id]?.name`: a function's own name for the prototype's names (Object for constructor; Object.prototype has none).
fn card_name(id: &str) -> Option<String> {
    match card_of(id)? {
        Card::Real(c) => c.get("name").and_then(Value::as_str).map(str::to_string),
        Card::Proto("constructor") => Some("Object".into()),
        Card::Proto("__proto__") => None,
        Card::Proto(p) => Some(p.to_string()),
    }
}

fn card_per_hour(id: &str) -> Option<f64> {
    match card_of(id)? {
        Card::Real(c) => c.get("perHour").and_then(Value::as_f64),
        Card::Proto(_) => None,
    }
}

/// `rental.card || '48'`.
fn card_id(r: &Value) -> String {
    let c = get(r, "card");
    if truthy(c) {
        js::string(c)
    } else {
        "48".into()
    }
}

fn card_counts() -> Vec<f64> {
    table()["cardCounts"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default()
}

/// cardsOf(rental).
pub(crate) fn cards_of(r: &Value) -> f64 {
    let n = js::number(get(r, "cards"));
    if card_counts().contains(&n) {
        n
    } else {
        1.0
    }
}

/// cardsText(rental).
pub(crate) fn cards_text(r: &Value) -> String {
    let n = cards_of(r);
    let name = card_name(&card_id(r)).filter(|s| !s.is_empty()).unwrap_or_else(|| "card".into());
    if n > 1.0 {
        format!("{} × {name} on one machine", js::num_text(n))
    } else {
        name
    }
}

/// money(n): '' for nothing, "under 1 cent", or dollars to the cent (toFixed(2)).
pub fn money(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) => money_f(js::number(Some(x))),
    }
}

fn money_f(n: f64) -> String {
    if n < 0.01 && n > 0.0 {
        return "under 1 cent".into();
    }
    let r = js::round(n * 100.0) / 100.0;
    let text = if !r.is_finite() || r.abs() >= 1e21 {
        js::num_text(r)
    } else {
        format!("{:.2}", if r == 0.0 { 0.0 } else { r })
    };
    format!("${text}")
}

// ---------- settings ----------

/// A JavaScript TypeError's words for reading a field of null, which Node answers as a 500.
fn null_read(field: &str) -> String {
    format!("Cannot read properties of null (reading '{field}')")
}

/// What Rust can't answer as Node does.
#[derive(Debug, PartialEq)]
pub enum Odd {
    /// Node's own error, answered 500 (its words).
    Thrown(String),
    /// Node answers with something random or from its memory (the words say what).
    NotPorted(String),
}

impl Odd {
    fn reply(self) -> Reply {
        match self {
            Odd::Thrown(e) => Reply::err(500, &e),
            Odd::NotPorted(why) => Reply::err(501, &format!("Not ported yet: {why}")),
        }
    }
}

/// cleanCaps(c): each limit a number from 0, to the cent, capped.
fn clean_caps(c: Option<&Value>) -> Result<Value, Odd> {
    if c == Some(&Value::Null) {
        return Err(Odd::Thrown(null_read("month")));
    }
    let num = |k: &str, max: f64| {
        let n = js::number(c.and_then(|c| get(c, k)));
        if n.is_finite() && n >= 0.0 {
            max.min(js::round(n * 100.0) / 100.0)
        } else {
            0.0
        }
    };
    Ok(json!({ "month": js::num(num("month", 10000.0)), "job": js::num(num("job", 10000.0)), "minutes": js::num(js::round(num("minutes", 24.0 * 60.0))) }))
}

fn key_name_ok(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_uppercase()) && (3..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn id_ok(s: &str) -> bool {
    (6..=12).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// `/^[\w-]{min,max}$/` on a value that must be text.
fn word_dash(v: Option<&Value>, min: usize, max: usize) -> Option<&Value> {
    v.filter(|x| x.as_str().is_some_and(|s| js::chars_ok(s, min, max, |c| js::word(c) || c == '-')))
}

/// Eight hex characters (crypto.randomBytes(4)), a new rental's id.
fn new_id() -> String {
    crate::agent::live::random_bytes(4).iter().map(|b| format!("{b:02x}")).collect()
}

/// cleanRental(r). `fresh` is the id Node would make with crypto.randomBytes for a rental without a good one: None
/// when Rust can't make it (a saved rental Node gives a new random id on every read).
fn clean_rental(r: &Value, fresh: Option<&str>) -> Result<Option<Value>, Odd> {
    if r.is_null() {
        return Err(Odd::Thrown(null_read("service")));
    }
    let Some(service) = service_of(get(r, "service")) else { return Ok(None) };
    let kind = s_str(service, "kind");
    let sid = s_str(service, "id");
    let mut out = Map::new();
    let id_v = get(r, "id");
    let id = if id_ok(&js::string_or_empty(id_v)) {
        id_v.unwrap().clone()
    } else {
        match fresh {
            Some(f) => json!(f),
            None => return Err(Odd::NotPorted("a saved rental without a good id (Node gives it a new random id each time it reads the settings)".into())),
        }
    };
    out.insert("id".into(), id);
    out.insert("service".into(), json!(sid));
    let model: String = js::string_or_empty(get(r, "model")).chars().filter(|c| !js::is_control(*c) && !js::is_js_space(*c)).collect();
    let model = js::slice(&model, 160);
    if !js::plain_name(&model, 160) {
        return Ok(None);
    }
    out.insert("model".into(), json!(model));
    let name: String = js::string_or_empty(get(r, "name")).chars().filter(|c| !js::is_control(*c) && !matches!(c, '<' | '>' | '{' | '}' | '"' | '`' | '\\')).collect();
    let name = js::slice(js::trim(&js::squash_space(&name)), 60);
    let name = if name.is_empty() { format!("{} on {}", model.rsplit('/').next().unwrap_or(""), s_str(service, "name")) } else { name };
    out.insert("name".into(), json!(name));
    if kind != "answer" {
        let c = js::string(get(r, "card"));
        out.insert("card".into(), json!(if card_of(&c).is_some() { c } else { "48".into() }));
    }
    let cards = js::number(get(r, "cards"));
    if kind == "machine" && card_counts().contains(&cards) && cards > 1.0 {
        out.insert("cards".into(), js::num(cards));
    }
    if sid == "runpod-serverless" {
        // Lightsmith's own: the endpoint's address as RunPod's API gave it when the app made the endpoint.
        let a = js::string_or_empty(get(r, "address"));
        if crate::serverless::address_ok(&a) {
            out.insert("address".into(), json!(a));
        }
    }
    if sid == "other" {
        let a = js::string_or_empty(get(r, "address"));
        let addr = js::trim(&a).trim_end_matches('/');
        let rest = addr.strip_prefix("https://").or_else(|| addr.strip_prefix("http://"));
        let ok = rest.is_some_and(|x| (3..=200).contains(&js::len16(x)) && x.chars().all(|c| !js::is_js_space(c) && !matches!(c, '"' | '\'' | '<' | '>')));
        if !ok {
            return Ok(None);
        }
        out.insert("address".into(), json!(addr));
        let k = get(r, "keyEnv");
        out.insert("keyEnv".into(), if key_name_ok(&js::string_or_empty(k)) { k.unwrap().clone() } else { json!("") });
    }
    // storagePerMonth and idleSeconds: Lightsmith's own, for serverless endpoints (serverless.rs); kept only when set.
    for k in ["inPerM", "outPerM", "perHour", "storagePerMonth", "idleSeconds"] {
        let n = js::number(get(r, k));
        if n.is_finite() && n >= 0.0 {
            out.insert(k.into(), js::num(n));
        }
    }
    if let Some(e) = word_dash(get(r, "endpointId"), 4, 40) {
        out.insert("endpointId".into(), e.clone());
    }
    if let Some(e) = word_dash(get(r, "region"), 2, 30) {
        out.insert("region".into(), e.clone());
    }
    Ok(Some(Value::Object(out)))
}

/// A value as a JavaScript Set tells values apart (text and numbers by value, objects and lists never the same).
fn set_key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(format!("s{s}")),
        Value::Number(n) => Some(format!("n{}", js::num_text(n.as_f64().unwrap_or(f64::NAN)))),
        Value::Bool(b) => Some(format!("b{b}")),
        Value::Null => Some("null".into()),
        _ => None,
    }
}

/// cleanRentals(v): switches, limits, up to 30 rentals with one each per id, and the slot.
fn clean_rentals(v: &Value) -> Result<Value, Odd> {
    let mut enabled = Map::new();
    let mut warned = Map::new();
    let entries = |k: &str| -> Vec<(String, Value)> {
        match get(v, k) {
            Some(Value::Object(o)) => {
                let mut o = Value::Object(o.clone());
                js::normalize(&mut o);
                o.as_object().unwrap().iter().map(|(a, b)| (a.clone(), b.clone())).collect()
            }
            _ => vec![],
        }
    };
    for (id, on) in entries("enabled") {
        if service_of(Some(&json!(id))).is_some() && on.is_boolean() {
            enabled.insert(id, on);
        }
    }
    for (id, on) in entries("warned") {
        if service_of(Some(&json!(id))).is_some() && on == json!(true) {
            warned.insert(id, json!(true));
        }
    }
    let caps = clean_caps(get(v, "caps"))?;
    let mut list = vec![];
    let mut seen: Vec<String> = vec![];
    for r in js::concat_list(get(v, "list")).iter().take(30) {
        if let Some(c) = clean_rental(r, None)? {
            match set_key(&c["id"]) {
                Some(k) if seen.contains(&k) => {}
                Some(k) => {
                    seen.push(k);
                    list.push(c);
                }
                None => list.push(c),
            }
        }
    }
    let current = match get(v, "current") {
        Some(Value::String(s)) if list.iter().any(|r| r["id"] == *s) => s.clone(),
        _ => String::new(),
    };
    Ok(json!({ "enabled": enabled, "caps": caps, "list": list, "current": current, "warned": warned }))
}

/// Whether cleanRentals throws on these saved rentals. Node then applies none of settings.json at start (loadConfig
/// catches mergeSettings and uses the defaults); config.rs does the same.
pub fn clean_throws(v: &Value) -> bool {
    matches!(clean_rentals(v), Err(Odd::Thrown(_)))
}

/// rentalsOf(cfg).
fn rentals_of(cfg: &Value) -> Result<Value, Odd> {
    let r = get(cfg, "rentals").filter(|x| truthy(Some(x))).cloned().unwrap_or_else(|| json!({}));
    clean_rentals(&r)
}

/// keyEnvFor(rental): the variable that holds its key.
pub(crate) fn key_env_for(r: &Value) -> Value {
    let Some(s) = service_of(get(r, "service")) else { return json!("") };
    if s["id"] == "other" {
        let k = get(r, "keyEnv");
        if key_name_ok(&js::string_or_empty(k)) {
            k.unwrap().clone()
        } else {
            json!("")
        }
    } else {
        s["keyEnv"].clone()
    }
}

/// The keys this computer has for rented brains (rental.js rentKeyEnv): `key(name)` is '' when there is none.
struct Keys<'a> {
    b: &'a Brain,
    cfg: &'a Value,
}

impl Keys<'_> {
    fn key(&self, name: &Value) -> String {
        let n = js::string(Some(name));
        if n.is_empty() {
            return String::new();
        }
        crate::rooms::rent_key(self.cfg, &self.b.machine, &self.b.locked_box(), &n)
    }
}

/// rentalReady(cfg, rental).
fn ready(st: &Value, r: &Value, keys: &Keys) -> Value {
    let s = service_of(get(r, "service")).cloned().unwrap_or(Value::Null);
    if !truthy(st["enabled"].get(js::string(get(r, "service")).as_str())) {
        return json!({ "ok": false, "why": format!("\"Let Bob hire from {}\" is off (Settings, Online services).", js::string(get(&s, "name"))) });
    }
    let k = key_env_for(r);
    if !truthy(Some(&k)) {
        return json!({ "ok": false, "why": "This rental has no key variable named. Edit it in Settings, Online services." });
    }
    if keys.key(&k).is_empty() {
        return json!({ "ok": false, "why": format!("No key yet: add a variable named {} on this replicant matrix.", js::string(Some(&k))) });
    }
    json!({ "ok": true })
}

fn num_or_null(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Null))
}

/// priceLine(rental).
pub(crate) fn price_line(r: &Value) -> String {
    let Some(s) = service_of(get(r, "service")) else { return String::new() };
    let kind = s_str(s, "kind");
    let n = |k: &str| {
        let v = get(r, k);
        if truthy(v) {
            js::number(v)
        } else {
            0.0
        }
    };
    if kind == "answer" {
        if num_or_null(get(r, "inPerM")) && num_or_null(get(r, "outPerM")) {
            return "price not read yet".into();
        }
        return format!("about {} per 100K words read, {} per 100K written", money_f(n("inPerM") / 10.0), money_f(n("outPerM") / 10.0));
    }
    let cards = cards_of(r);
    let ph = per_hour(r);
    let more = if cards > 1.0 { format!(" for {} cards", js::num_text(cards)) } else { String::new() };
    format!("about {} an hour{more}{}", money_f(ph), if kind == "machine" { " plus the minutes it takes to start" } else { ", only while it works" })
}

// ---------- for serverless.rs and rental_run.rs ----------

/// The rental's card row (CARDS), with the names each service knows the card by.
pub(crate) fn card_row(r: &Value) -> Option<&'static Value> {
    match card_of(&card_id(r))? {
        Card::Real(c) => Some(c),
        Card::Proto(_) => None,
    }
}

/// What a rental costs an hour: its own price, else the list price times its cards.
pub(crate) fn per_hour(r: &Value) -> f64 {
    match get(r, "perHour") {
        Some(v) if !v.is_null() => js::number(Some(v)),
        _ => card_per_hour(&card_id(r)).unwrap_or(2.0) * cards_of(r),
    }
}

/// This month's spending in the ledger, by the clock given.
pub(crate) fn month_spent_at(m: &crate::Machine, cfg: &Value, now: i64) -> f64 {
    month_spent(m, &ledger(cfg), now).unwrap_or(0.0)
}

/// The cleaned rentals, or None when they can't be read.
pub(crate) fn rentals_of_pub(cfg: &Value) -> Option<Value> {
    rentals_of(cfg).ok()
}

/// rental.js currentRental: the rented brain in its slot (Settings, Brains, Rented brain), if any. Err when the
/// settings can't be read (Node throws there).
pub fn current_rental(cfg: &Value) -> Result<Option<Value>, ()> {
    let st = rentals_of(cfg).map_err(|_| ())?;
    Ok(st["list"].as_array().into_iter().flatten().find(|r| r.get("id") == st.get("current")).cloned())
}

/// Adds a rental made by the app (serverless.rs Create endpoint), not put in the slot. Ok(its id).
pub(crate) fn add_made(b: &Brain, raw: &Value) -> Result<String, String> {
    let cfg = b.cfg();
    let mut st = rentals_of(&cfg).map_err(|_| "The rented GPU settings could not be read.".to_string())?;
    let id = new_id();
    let r = clean_rental(raw, Some(&id)).map_err(|_| "That endpoint could not be saved.".to_string())?.ok_or_else(|| "That endpoint could not be saved.".to_string())?;
    st["list"].as_array_mut().ok_or("That endpoint could not be saved.")?.push(r);
    save(b, &st).map_err(|_| "That endpoint could not be saved.".to_string())?;
    crate::logbook::log(&cfg, "settings", &format!("serverless endpoint made: {}", js::string(get(raw, "name"))));
    Ok(id)
}

/// This month's spending from the ledger (0 when a row can't be read).
pub(crate) fn month_spent_pub(b: &Brain, cfg: &Value) -> f64 {
    month_spent(&b.machine, &ledger(cfg), js::now_ms() as i64).unwrap_or(0.0)
}

pub(crate) fn card_name_pub(id: &str) -> String {
    card_name(id).unwrap_or_default()
}

/// Dollars in words, as Online services writes them.
pub(crate) fn money_text(n: f64) -> String {
    money_f(n)
}

/// The folder rentals-ledger.json lives in.
pub(crate) fn ledger_dir(cfg: &Value) -> std::path::PathBuf {
    let dir = [get(cfg, "dataDir"), get(cfg, "agentDir")].into_iter().find(|v| truthy(*v)).map(|v| js::string(v)).unwrap_or_else(|| ".".into());
    std::path::PathBuf::from(dir)
}

/// rent-choices.js capsFor: the limits a run needs to spend up to `cap`, raised where they are lower, never lowered, and
/// what was raised in words.
pub(crate) fn caps_for(caps: &Value, cap: f64, spent: f64, per_hour: f64, machine: bool) -> (Value, Vec<String>) {
    let mut c = clean_caps(Some(caps)).unwrap_or(json!({ "month": 0, "job": 0, "minutes": 0 }));
    let now = |c: &Value, k: &str| c[k].as_f64().unwrap_or(0.0);
    let mut said = vec![];
    if now(&c, "month") < spent + cap {
        let m = ((spent + cap) * 100.0).ceil() / 100.0;
        c["month"] = js::num(m);
        said.push(format!("this month's limit to {}", money_f(m)));
    }
    if now(&c, "job") < cap {
        c["job"] = js::num(cap);
        said.push(format!("the limit for one job to {}", money_f(cap)));
    }
    if machine {
        let min = (24.0 * 60.0_f64).min((cap / per_hour.max(0.1) * 60.0).ceil() + 10.0);
        if now(&c, "minutes") < min {
            c["minutes"] = js::num(min);
            said.push(format!("the longest a machine may run to {} minutes", js::num_text(min)));
        }
    }
    (c, said)
}

/// Saves the limits `caps_for` gave.
pub(crate) fn save_caps(b: &Brain, caps: &Value) -> Result<(), String> {
    let mut st = rentals_of(&b.cfg()).map_err(|_| "The Rented GPUs settings could not be read.".to_string())?;
    st["caps"] = caps.clone();
    save(b, &st).map_err(|_| "The limits in Settings could not be saved.".to_string())
}

// ---------- the ledger ----------

/// rentals-ledger.json in the data folder (Ledger.load): a list, or none.
fn ledger(cfg: &Value) -> Vec<Value> {
    match js::read_json_strict(&ledger_dir(cfg).join("rentals-ledger.json")) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    }
}

/// The list, or why it can't be read: for a limit that must hold (chat_heads.rs). No list yet is an empty one.
pub(crate) fn ledger_strict(cfg: &Value) -> Result<Vec<Value>, String> {
    read_rows(&ledger_dir(cfg).join("rentals-ledger.json"))
}

fn read_rows(file: &std::path::Path) -> Result<Vec<Value>, String> {
    let bad = || "The spending list (rentals-ledger.json in the data folder) can't be read, so nothing that costs money is sent.".to_string();
    match std::fs::read_to_string(file) {
        Ok(t) => serde_json::from_str::<Vec<Value>>(t.trim_start_matches('\u{feff}')).map_err(|_| bad()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(bad()),
    }
}

/// One write to the spending list at a time, whichever part of the app writes it.
static LEDGER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The rows kept: the newest 2000, and every row of the last 32 days, so a month's limits always see the whole month.
pub(crate) fn trim_rows(mut rows: Vec<Value>, now: i64) -> Vec<Value> {
    let old = rows.iter().take(rows.len().saturating_sub(2000)).take_while(|r| js::number(get(r, "at")) < (now - 32 * 86_400_000) as f64).count();
    rows.split_off(old)
}

/// Changes the spending list under its lock.
fn change_rows(file: &std::path::Path, now: i64, change: &dyn Fn(&mut Vec<Value>)) -> Result<(), String> {
    let _one = LEDGER.lock().unwrap_or_else(|e| e.into_inner());
    let mut rows = read_rows(file)?;
    change(&mut rows);
    crate::forge::write_json(file, &Value::Array(trim_rows(rows, now))).map_err(|e| e.to_string())
}

/// A row as it is, at the end of the list in this folder.
pub(crate) fn push_row(dir: &std::path::Path, row: Value, now: i64) -> Result<(), String> {
    change_rows(&dir.join("rentals-ledger.json"), now, &|rows| rows.push(row.clone()))
}

/// A row written before its request goes out, for `settle_row`: its id.
pub(crate) fn add_row(cfg: &Value, mut row: Value, now: i64) -> Result<String, String> {
    let id = crate::agent::live::new_uuid();
    row["at"] = json!(now);
    row["id"] = json!(id);
    push_row(&ledger_dir(cfg), row, now)?;
    Ok(id)
}

/// The held row gets what it really cost, or goes when nothing was billed.
pub(crate) fn settle_row(cfg: &Value, id: &str, with: Option<Value>) -> Result<(), String> {
    change_rows(&ledger_dir(cfg).join("rentals-ledger.json"), 0, &|rows| {
        let Some(i) = rows.iter().rposition(|r| r["id"] == id) else { return };
        match &with {
            None => {
                rows.remove(i);
            }
            Some(w) => {
                let (at, mut w) = (rows[i]["at"].clone(), w.clone());
                w["at"] = at;
                w["id"] = json!(id);
                rows[i] = w;
            }
        }
    })
}

/// The start of this month on the computer's own clock.
pub(crate) fn month_start(m: &crate::Machine, now: i64) -> f64 {
    let l = crate::days::local(m, now);
    crate::days::from_local(m, l.y, l.mo, 1, 0, 0) as f64
}

/// Ledger.monthSpent: what the rows since the start of this month on the computer's own clock add up to. Chat heads have
/// limits of their own (chat_heads.rs), so their rows don't count here.
fn month_spent(m: &crate::Machine, rows: &[Value], now: i64) -> Result<f64, Odd> {
    let from = month_start(m, now);
    let mut n = 0.0;
    for r in rows {
        if r.is_null() {
            return Err(Odd::Thrown(null_read("at")));
        }
        if js::number(r.as_object().and_then(|o| o.get("at"))) >= from && !r["rental"].as_str().is_some_and(|x| x.starts_with("head")) {
            let u = js::number(get(r, "usd"));
            n += if u.is_nan() || u == 0.0 { 0.0 } else { u };
        }
    }
    Ok(n)
}

// ---------- the view ----------

/// Rentals.view(): never a key.
fn view(b: &Brain) -> Result<Value, Odd> {
    let cfg = b.cfg();
    view_of(b, &cfg)
}

fn view_of(b: &Brain, cfg: &Value) -> Result<Value, Odd> {
    let st = rentals_of(cfg)?;
    let keys = Keys { b, cfg };
    let rows = ledger(cfg);
    let spent = month_spent(&b.machine, &rows, js::now_ms() as i64)?;
    let services: Vec<Value> = services()
        .iter()
        .map(|s| {
            let id = s_str(s, "id");
            json!({
                "id": id, "name": s["name"], "kind": s["kind"], "what": s["what"], "keyEnv": s["keyEnv"], "keyPage": s["keyPage"],
                "modelsPage": s.get("modelsPage").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("")),
                "plain": truthy(s.get("plain")),
                "enabled": st["enabled"].get(&id) == Some(&json!(true)),
                "warned": st["warned"].get(&id) == Some(&json!(true)),
                "keyFound": if id == "other" { Value::Null } else { json!(!keys.key(&s["keyEnv"]).is_empty()) },
            })
        })
        .collect();
    // What the chat desk holds in memory: nothing until the first message, or the first look at what is running.
    let held = b.agent.get().map(|d| (d.rentals().running(d.now()), d.rentals().leftover(), d.rentals().ok_until()));
    let (running, leftover, ok_until) = held.unwrap_or((vec![], vec![], Value::Null));
    let rentals: Vec<Value> = st["list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let s = service_of(get(r, "service")).unwrap();
            let mut o = r.as_object().unwrap().clone();
            o.insert("cards".into(), js::num(cards_of(r)));
            o.insert("cardsText".into(), json!(if s["kind"] == "answer" { String::new() } else { cards_text(r) }));
            o.insert("serviceName".into(), s["name"].clone());
            o.insert("kind".into(), s["kind"].clone());
            o.insert("price".into(), json!(price_line(r)));
            o.insert("ready".into(), ready(&st, r, &keys));
            o.insert("keyEnvName".into(), key_env_for(r));
            o.insert("running".into(), json!(running.iter().any(|x| Some(&x["rental"]) == get(r, "id"))));
            Value::Object(o)
        })
        .collect();
    let cards: Vec<Value> = table()["cards"].as_object().unwrap().iter().map(|(id, c)| json!({ "id": id, "name": c["name"], "say": c["say"], "perHour": c["perHour"] })).collect();
    let recent: Vec<Value> = rows
        .iter()
        .rev()
        .take(10)
        .map(|r| {
            let f = |k: &str| r.as_object().and_then(|o| o.get(k));
            let or_null = |k: &str| f(k).filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null);
            let mut o = Map::new();
            if let Some(at) = f("at") {
                o.insert("at".into(), at.clone());
            }
            if let Some(n) = f("name") {
                o.insert("name".into(), n.clone());
            }
            o.insert("usd".into(), json!(money(f("usd"))));
            o.insert("minutes".into(), or_null("minutes"));
            o.insert("tokensIn".into(), or_null("tokensIn"));
            o.insert("tokensOut".into(), or_null("tokensOut"));
            o.insert("guessed".into(), json!(truthy(f("guessed"))));
            Value::Object(o)
        })
        .collect();
    Ok(json!({
        "caps": st["caps"], "current": st["current"], "spent": js::num(js::round(spent * 100.0) / 100.0), "spentText": money_f(spent),
        "services": services, "rentals": rentals, "running": running, "leftover": leftover, "cards": cards, "cardCounts": table()["cardCounts"],
        "recent": recent, "okUntil": ok_until,
    }))
}

fn answer_view(b: &Brain) -> Reply {
    match view(b) {
        Ok(v) => Reply::ok(v),
        Err(e) => e.reply(),
    }
}

/// The view with more fields after it ({ ...rentals.view(), more }).
fn view_with(b: &Brain, more: Value) -> Reply {
    match view(b) {
        Ok(mut v) => {
            if let (Some(o), Some(m)) = (v.as_object_mut(), more.as_object()) {
                for (k, x) in m {
                    o.insert(k.clone(), x.clone());
                }
            }
            Reply::ok(v)
        }
        Err(e) => e.reply(),
    }
}

/// GET /api/rent.
pub fn get_rent(b: &Brain, _c: &Call) -> Reply {
    answer_view(b)
}

// ---------- the model lists ----------

/// rental.js machineModelProblem.
fn machine_model_problem(service: &Value, model: &str) -> String {
    if service["kind"] != "machine" {
        return String::new();
    }
    if model.to_ascii_lowercase().ends_with(".gguf") && !is_gguf_spec(model) {
        let file = model.rsplit('/').next().unwrap_or("");
        return format!("A machine can't find \"{file}\" on its own. Pick the brain from \"Pick a brain from Bob's list\", or type where it lives on Hugging Face: owner/repo/{file}.");
    }
    String::new()
}

/// modelSpec(model).kind === 'gguf': [hf:]owner/repo/<file>.gguf.
pub(crate) fn is_gguf_spec(m: &str) -> bool {
    let shape = |s: &str| {
        let mut it = s.splitn(3, '/');
        let (a, b, f) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
        !a.is_empty() && !b.is_empty() && f.len() > 5 && f.to_ascii_lowercase().ends_with(".gguf") && f.is_char_boundary(f.len() - 5) && !f[..f.len() - 5].is_empty() && !f.contains('\n') && !f.contains('\r') && !a.contains(['\n', '\r']) && !b.contains(['\n', '\r'])
    };
    let low = m.get(..3).map(str::to_ascii_lowercase);
    (low.as_deref() == Some("hf:") && shape(&m[3..])) || shape(m)
}

/// rental.js plainName.
fn plain_name(x: &str) -> String {
    let low = x.to_lowercase();
    let mut s = low.as_str();
    for suf in ["fp8", "bf16", "fp16", "mxfp8", "gguf", "awq", "gptq"] {
        if let Some(t) = s.strip_suffix(suf) {
            if t.ends_with(['-', '_']) {
                s = &t[..t.len() - 1];
                break;
            }
        }
    }
    s.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '.').collect()
}

fn pv(v: Option<&Value>) -> String {
    plain_name(&js::string_or_empty(v))
}

/// rental.js matchModel: exact first, then one that starts with the other.
fn match_model(list: &[Value], hf: &str, name: &str) -> Result<Option<Value>, String> {
    let want: Vec<String> = [plain_name(hf.rsplit('/').next().unwrap_or("")), plain_name(name)].into_iter().filter(|w| js::len16(w) >= 4).collect();
    let mut ids: Vec<(String, Vec<String>)> = vec![];
    for x in list {
        if x.is_null() {
            return Err(null_read("id"));
        }
        let o = x.as_object();
        let f = |k: &str| o.and_then(|o| o.get(k));
        let id = if truthy(f("id")) { js::string(f("id")) } else { js::string_or_empty(f("name")) };
        let first = plain_name(js::string_or_empty(f("id")).rsplit('/').next().unwrap_or(""));
        let keys: Vec<String> = [first, pv(f("name"))].into_iter().filter(|k| !k.is_empty()).collect();
        if !id.is_empty() {
            ids.push((id, keys));
        }
    }
    for w in &want {
        if let Some(h) = ids.iter().find(|x| x.1.contains(w)) {
            return Ok(Some(json!(h.0)));
        }
    }
    for w in &want {
        if let Some(h) = ids.iter().find(|x| x.1.iter().any(|k| js::len16(k) >= 6 && (k.starts_with(w.as_str()) || w.starts_with(k.as_str())))) {
            return Ok(Some(json!(h.0)));
        }
    }
    Ok(None)
}

/// Why a model-list call can't be answered as Node does: its words (a 400 or a price note), or not ported.
enum Ask {
    Said(String),
    Odd(Odd),
}

/// The ways to a service's model list: https as before, plain http through `Fetch`.
struct Web<'a> {
    out: &'a dyn Outside,
    fetch: &'a dyn crate::outside::Fetch,
}

impl<'a> Web<'a> {
    fn of(b: &'a Brain) -> Web<'a> {
        Web { out: b.outside.as_ref(), fetch: b.fetch.as_ref() }
    }
}

/// GETs a service's model list with the key in a header, and reads it as JSON (res.json()).
fn model_list(web: &Web, sname: &str, url: &str, key: &str) -> Result<Value, Ask> {
    let headers = if key.is_empty() { vec![] } else { vec![("authorization".to_string(), format!("Bearer {key}"))] };
    // A server on the user's own network answers at a plain http address, which only `Fetch` asks; the key goes on
    // curl's standard input there too.
    let r = if url.starts_with("https://") {
        web.out.get(url, &headers)
    } else {
        crate::rental_run::ask(web.fetch, "GET", url, &headers, &[], std::time::Duration::from_secs(15)).map(|(status, body)| crate::outside::WebReply { status, body })
    }
    .map_err(Ask::Said)?;
    if !(200..300).contains(&r.status) {
        return Err(Ask::Said(format!("{sname} answered {} when asked for its model list", r.status)));
    }
    serde_json::from_str::<Value>(&r.body).map_err(|_| Ask::Odd(Odd::NotPorted("a model list that isn't JSON (Node gives V8's own words)".into())))
}

/// `Array.isArray(j) ? j : j.data || j.models || []`, then the list as a list (Err is the TypeError's words).
fn list_of(j: &Value, method: &str) -> Result<Vec<Value>, String> {
    if let Value::Array(a) = j {
        return Ok(a.clone());
    }
    if j.is_null() {
        return Err(null_read("data"));
    }
    let o = j.as_object();
    let l = o.and_then(|o| o.get("data")).filter(|v| truthy(Some(v))).or_else(|| o.and_then(|o| o.get("models")).filter(|v| truthy(Some(v))));
    match l {
        None => Ok(vec![]),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(_) => Err(format!("{method} is not a function")),
    }
}

/// rental.js findModel.
fn find_model(web: &Web, s: &Value, hf: &str, name: &str, address: &str, key: &str) -> Result<Option<Value>, Ask> {
    let base = if address.is_empty() { s_str(s, "baseUrl") } else { address.to_string() };
    let url = format!("{}/models", base.strip_suffix('/').unwrap_or(&base));
    if !url.starts_with("https://") {
        return Ok(None);
    }
    let j = model_list(web, &s_str(s, "name"), &url, key)?;
    let list = list_of(&j, "(list || []).map").map_err(Ask::Said)?;
    match_model(&list, hf, name).map_err(Ask::Said)
}

/// What readPrice gives: dollars per million words in and out, and the memory size.
struct Price {
    in_per_m: Option<f64>,
    out_per_m: Option<f64>,
    context: Value,
}

/// rental.js readPrice.
fn read_price(web: &Web, r: &Value, key: &str) -> Result<Option<Price>, Ask> {
    let Some(s) = service_of(get(r, "service")) else { return Ok(None) };
    if s["kind"] != "answer" {
        return Ok(None);
    }
    let model = js::string(get(r, "model"));
    if !truthy(get(r, "address")) {
        if let Some(prices) = s.get("prices") {
            if let Some(k) = prices.get(&model) {
                let n = |f: &str| k.get(f).and_then(Value::as_f64);
                return Ok(Some(Price { in_per_m: n("inPerM"), out_per_m: n("outPerM"), context: k.get("context").filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null) }));
            }
            if PROTO.contains(&model.as_str()) {
                return Ok(Some(Price { in_per_m: None, out_per_m: None, context: Value::Null }));
            }
        }
    }
    let base = if truthy(get(r, "address")) { js::string(get(r, "address")) } else { s_str(s, "baseUrl") };
    let url = format!("{}/models", base.strip_suffix('/').unwrap_or(&base));
    let sname = s_str(s, "name");
    let j = model_list(web, &sname, &url, key)?;
    let list = list_of(&j, "list.find").map_err(Ask::Said)?;
    let mut hit = None;
    for x in &list {
        if x.is_null() {
            return Err(Ask::Said(null_read("id")));
        }
        let o = x.as_object();
        let f = |k: &str| o.and_then(|o| o.get(k)).and_then(Value::as_str);
        if f("id") == Some(model.as_str()) || f("name") == Some(model.as_str()) || f("id") == Some(format!("models/{model}").as_str()) {
            hit = Some(x);
            break;
        }
    }
    let Some(m) = hit else { return Err(Ask::Said(format!("{sname} has no model called \"{model}\". Check the name on its model list."))) };
    let p = m.get("pricing").filter(|v| truthy(Some(v)));
    let pf = |k: &str| p.and_then(|p| p.as_object()).and_then(|o| o.get(k)).filter(|v| !v.is_null());
    let mf = |k: &str| m.get(k).filter(|v| !v.is_null());
    let mp = |k: &str| m.get("pricing").and_then(|p| p.as_object()).and_then(|o| o.get(k)).filter(|v| !v.is_null());
    let per_m = |v: Option<&Value>| -> Option<f64> {
        let n = js::number(Some(v?));
        let n = if n < 0.01 { n * 1e6 } else { n };
        n.is_finite().then_some(n)
    };
    let in_per_m = per_m(pf("prompt").or_else(|| pf("input")).or_else(|| mf("input_price")).or_else(|| mp("input")));
    let out_per_m = per_m(pf("completion").or_else(|| pf("output")).or_else(|| mf("output_price")).or_else(|| mp("output")));
    let context = m.get("context_length").filter(|v| truthy(Some(v))).or_else(|| m.get("context_window").filter(|v| truthy(Some(v)))).cloned().unwrap_or(Value::Null);
    Ok(Some(Price { in_per_m, out_per_m, context }))
}

/// `if (pr.inPerM != null) r.inPerM = pr.inPerM; ...`.
fn put_price(r: &mut Value, p: &Price) {
    if let Some(o) = r.as_object_mut() {
        if let Some(n) = p.in_per_m {
            o.insert("inPerM".into(), js::num(n));
        }
        if let Some(n) = p.out_per_m {
            o.insert("outPerM".into(), js::num(n));
        }
    }
}

// ---------- the routes ----------

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn not_local() -> Reply {
    Reply::err(403, "Rented brains can only be changed on this replicant matrix itself.")
}

fn broadcast(b: &Brain, ev: Value) {
    if let Some(d) = b.agent.get() {
        d.broadcast(ev);
    }
}

/// save(st): saveSettings(cfg, { rentals: st }) (which cleans them again) and the settings-changed event.
fn save(b: &Brain, st: &Value) -> Result<(), Reply> {
    let clean = clean_rentals(st).map_err(Odd::reply)?;
    Settings::open(&b.home, &b.machine).save(&json!({ "rentals": clean })).map_err(|e| Reply::err(500, &e.to_string()))?;
    broadcast(b, json!({ "type": "settings-changed" }));
    Ok(())
}

/// `st.list.find((r) => r.id === id)`, strict: objects and lists never match.
fn same_id(a: &Value, b: Option<&Value>) -> bool {
    match b {
        Some(x) if !matches!(x, Value::Array(_) | Value::Object(_)) => a == x,
        _ => false,
    }
}

/// The start of every write: this computer only, the body, and the cleaned rentals.
fn start(b: &Brain, c: &Call) -> Result<(Value, Value, Value), Reply> {
    if !c.local {
        return Err(not_local());
    }
    let cfg = b.cfg();
    let st = rentals_of(&cfg).map_err(Odd::reply)?;
    Ok((body(c), st, cfg))
}

/// POST /api/rent/answer: the Hire it card, answered once (Desk::answer_rent).
pub fn post_answer(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    Reply::ok(b.desk().answer_rent(&js::string_or_empty(get(&bd, "id")), get(&bd, "yes") == Some(&json!(true))))
}

/// privacy-services.js turningOn for /api/rent/settings: the kinds of rented brain this change switches on.
fn turning_on(bd: &Value, st: &Value) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    if let Some(Value::Object(o)) = get(bd, "enabled") {
        let mut o = Value::Object(o.clone());
        js::normalize(&mut o);
        for (id, on) in o.as_object().unwrap() {
            let Some(s) = service_of(Some(&json!(id))) else { continue };
            if *on == json!(true) && st["enabled"].get(id) != Some(&json!(true)) {
                let kind = match s["kind"].as_str() {
                    Some("machine") => "rent-machine",
                    Some("serverless") => "rent-serverless",
                    _ => "rent-answer",
                };
                if !out.contains(&kind) {
                    out.push(kind);
                }
            }
        }
    }
    out
}

/// POST /api/rent/settings: switches per service, the limits, the slot, the warning cards read. Switching a service
/// on shows its privacy card first (428), before even the "only on this computer" check, as in Node.
pub fn post_settings(b: &Brain, c: &Call) -> Reply {
    {
        let cfg = b.cfg();
        let st = match rentals_of(&cfg) {
            Ok(st) => st,
            Err(e) => return e.reply(),
        };
        let ok: Vec<&str> = c.privacy_ok.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        if let Some(stop) = crate::settings_write::privacy_stop(turning_on(&body(c), &st), &ok) {
            return stop;
        }
    }
    let (bd, mut st, cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    for (field, only_true) in [("enabled", false), ("warned", true)] {
        if let Some(Value::Object(o)) = get(&bd, field) {
            let mut o = Value::Object(o.clone());
            js::normalize(&mut o);
            for (id, on) in o.as_object().unwrap() {
                if service_of(Some(&json!(id))).is_some() && (if only_true { *on == json!(true) } else { on.is_boolean() }) {
                    st[field][id.as_str()] = on.clone();
                }
            }
        }
    }
    if let Some(caps) = get(&bd, "caps").filter(|v| truthy(Some(v)) && (v.is_object() || v.is_array())) {
        let mut m = js::spread(Some(&st["caps"]));
        m.extend(js::spread(Some(caps)));
        st["caps"] = match clean_caps(Some(&Value::Object(m))) {
            Ok(v) => v,
            Err(e) => return e.reply(),
        };
    }
    if let Some(Value::String(cur)) = get(&bd, "current") {
        let ok = st["list"].as_array().unwrap().iter().any(|r| r["id"] == *cur);
        st["current"] = json!(if ok { cur.clone() } else { String::new() });
    }
    if let Err(r) = save(b, &st) {
        return r;
    }
    let mut keys = bd.clone();
    js::normalize(&mut keys);
    let names: Vec<&str> = keys.as_object().unwrap().keys().map(String::as_str).collect();
    crate::logbook::log(&cfg, "settings", &format!("rented brains: {}", names.join(", ")));
    if bd.get("current").is_some() {
        let name = st["list"].as_array().unwrap().iter().find(|r| r["id"] == st["current"]).map(|r| r["name"].clone()).filter(|n| truthy(Some(n))).unwrap_or(json!(""));
        broadcast(b, json!({ "type": "rent", "action": "slot", "rental": name }));
    }
    answer_view(b)
}

/// POST /api/rent/add: a new rental, its price read from the service when a key is here.
pub fn post_add(b: &Brain, c: &Call) -> Reply {
    let (bd, mut st, cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mut raw = js::spread(Some(&bd));
    raw.shift_remove("id");
    let id = new_id();
    let mut r = match clean_rental(&Value::Object(raw), Some(&id)) {
        Err(e) => return e.reply(),
        Ok(None) => {
            let other = if get(&bd, "service") == Some(&json!("other")) { ", and give its web address (https://…)" } else { "" };
            return Reply::err(400, &format!("That rental isn't complete: pick a service, type the model's name as the service lists it{other}."));
        }
        Ok(Some(r)) => r,
    };
    let s = service_of(get(&r, "service")).unwrap();
    let why = machine_model_problem(s, r["model"].as_str().unwrap_or(""));
    if !why.is_empty() {
        return Reply::err(400, &why);
    }
    let mut price_note = String::new();
    if s["kind"] == "answer" {
        let key = Keys { b, cfg: &cfg }.key(&key_env_for(&r));
        if !key.is_empty() {
            match read_price(&Web::of(b), &r, &key) {
                Ok(Some(p)) => put_price(&mut r, &p),
                Ok(None) => {}
                Err(Ask::Said(e)) => price_note = scrub(&e, &key),
                Err(Ask::Odd(o)) => return o.reply(),
            }
        } else {
            price_note = format!("No key for {} yet, so the price wasn't read. Add the key and press Check the price.", s_str(s, "name"));
        }
    }
    let name = r["name"].clone();
    st["list"].as_array_mut().unwrap().push(r);
    let slotted = !truthy(Some(&st["current"])) && get(&bd, "use") != Some(&json!(false));
    if slotted {
        st["current"] = json!(id);
    }
    if let Err(e) = save(b, &st) {
        return e;
    }
    if slotted {
        broadcast(b, json!({ "type": "rent", "action": "slot", "rental": name }));
    }
    crate::logbook::log(&cfg, "settings", &format!("rented brain added: {} ({})", js::string(Some(&name)), s_str(s, "name")));
    view_with(b, json!({ "added": id, "priceNote": price_note }))
}

/// A key never comes back in words: Node's errors here never carry it, and this keeps it so.
fn scrub(text: &str, key: &str) -> String {
    if key.len() >= 8 {
        text.replace(key, "[key]")
    } else {
        text.to_string()
    }
}

/// POST /api/rent/find: a brain from Bob's list on a pay-per-answer service's model list.
pub fn post_find(b: &Brain, c: &Call) -> Reply {
    let (bd, st, cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let s = service_of(Some(&json!(js::string_or_empty(get(&bd, "service")))));
    let Some(s) = s.filter(|s| s["kind"] == "answer") else { return Reply::err(400, "Only a pay-per-answer service has a model list to look in.") };
    let sid = s_str(s, "id");
    let sname = s_str(s, "name");
    if st["enabled"].get(&sid) != Some(&json!(true)) {
        return Reply::err(400, &format!("Switch on Let Bob hire from {sname} first."));
    }
    let other = sid == "other";
    let kname = if other { json!(js::string_or_empty(get(&bd, "keyEnv"))) } else { s["keyEnv"].clone() };
    let key = Keys { b, cfg: &cfg }.key(&kname);
    if !other && key.is_empty() {
        return Reply::err(400, &format!("No key for {sname} yet."));
    }
    let hf = js::slice(&js::string_or_empty(get(&bd, "hf")), 200);
    let name = js::slice(&js::string_or_empty(get(&bd, "name")), 100);
    let address = if other { js::string_or_empty(get(&bd, "address")) } else { String::new() };
    match find_model(&Web::of(b), s, &hf, &name, &address, &key) {
        Ok(Some(m)) => Reply::ok(json!({ "model": m })),
        Ok(None) => {
            let page = s.get("modelsPage").and_then(Value::as_str).filter(|p| !p.is_empty()).unwrap_or("its website");
            Reply::ok(json!({ "model": "", "why": format!("{sname} doesn't list it. Its model list is at {page}.") }))
        }
        Err(Ask::Said(e)) => Reply::err(400, &scrub(&e, &key)),
        Err(Ask::Odd(o)) => o.reply(),
    }
}

/// POST /api/rent/price: Check the price.
pub fn post_price(b: &Brain, c: &Call) -> Reply {
    let (bd, mut st, cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let Some(i) = st["list"].as_array().unwrap().iter().position(|x| same_id(&x["id"], get(&bd, "id"))) else { return Reply::err(404, "No such rental.") };
    let r = st["list"][i].clone();
    let key = Keys { b, cfg: &cfg }.key(&key_env_for(&r));
    if key.is_empty() {
        let name = service_of(get(&r, "service")).map(|s| s_str(s, "name")).unwrap_or_default();
        return Reply::err(400, &format!("No key for {name} yet."));
    }
    let p = match read_price(&Web::of(b), &r, &key) {
        Ok(p) => p,
        Err(Ask::Said(e)) => return Reply::err(400, &scrub(&e, &key)),
        Err(Ask::Odd(o)) => return o.reply(),
    };
    let r = &mut st["list"][i];
    if let Some(p) = &p {
        put_price(r, p);
    }
    if let Some(n) = get(&bd, "perHour").filter(|v| v.is_number()) {
        r["perHour"] = n.clone();
    }
    if let Err(e) = save(b, &st) {
        return e;
    }
    let context = p.map(|p| p.context).filter(|v| truthy(Some(v))).unwrap_or(Value::Null);
    view_with(b, json!({ "context": context }))
}

/// POST /api/rent/edit: a rental changed (its id and service stay).
pub fn post_edit(b: &Brain, c: &Call) -> Reply {
    let (bd, mut st, _cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let Some(i) = st["list"].as_array().unwrap().iter().position(|x| same_id(&x["id"], get(&bd, "id"))) else { return Reply::err(404, "No such rental.") };
    let old = st["list"][i].clone();
    let mut m = js::spread(Some(&old));
    m.extend(js::spread(Some(&bd)));
    m.insert("id".into(), old["id"].clone());
    m.insert("service".into(), old["service"].clone());
    let r = match clean_rental(&Value::Object(m), None) {
        Err(e) => return e.reply(),
        Ok(None) => return Reply::err(400, "That change isn't allowed."),
        Ok(Some(r)) => r,
    };
    let why = machine_model_problem(service_of(get(&r, "service")).unwrap(), r["model"].as_str().unwrap_or(""));
    if !why.is_empty() {
        return Reply::err(400, &why);
    }
    st["list"][i] = r;
    if let Err(e) = save(b, &st) {
        return e;
    }
    answer_view(b)
}

/// POST /api/rent/remove: a rental taken off the list; its machine, if one runs, is stopped first.
pub fn post_remove(b: &Brain, c: &Call) -> Reply {
    let (bd, mut st, cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let id = get(&bd, "id");
    let Some(r) = st["list"].as_array().unwrap().iter().find(|x| same_id(&x["id"], id)).cloned() else { return Reply::err(404, "No such rental.") };
    if let Some(d) = b.agent.get() {
        d.rentals().stop_rental(d, &js::string(id), "the rental was removed");
    }
    st["list"].as_array_mut().unwrap().retain(|x| !same_id(&x["id"], id));
    let was_slot = same_id(&st["current"], id);
    if was_slot {
        st["current"] = json!("");
    }
    if let Err(e) = save(b, &st) {
        return e;
    }
    if was_slot {
        broadcast(b, json!({ "type": "rent", "action": "slot", "rental": "" }));
    }
    crate::logbook::log(&cfg, "settings", &format!("rented brain removed: {}", js::string(get(&r, "name"))));
    answer_view(b)
}

/// POST /api/rent/stop: Stop everything: the machines running now and the ones left from before.
pub fn post_stop(b: &Brain, c: &Call) -> Reply {
    let bd = match start(b, c) {
        Ok(x) => x.0,
        Err(r) => return r,
    };
    let why = Some(js::slice(&js::string_or_empty(get(&bd, "why")), 200)).filter(|w| !w.is_empty()).unwrap_or_else(|| "you pressed Stop".into());
    let (stopped, failed) = b.agent.get().map_or((0, 0), |d| d.rentals().stop_all(d, &why));
    view_with(b, json!({ "stopped": stopped, "failed": failed }))
}

/// POST /api/rent/stop-leftover: one machine left running, by its id. 502 when the service didn't stop it.
pub fn post_stop_leftover(b: &Brain, c: &Call) -> Reply {
    let bd = match start(b, c) {
        Ok(x) => x.0,
        Err(r) => return r,
    };
    match b.agent.get().and_then(|d| d.rentals().stop_left(d, &js::string_or_empty(get(&bd, "id")))) {
        None => Reply::err(404, "That machine isn't on the list any more."),
        Some(ok) => {
            let mut r = view_with(b, json!({ "stopped": ok }));
            if !ok {
                r.status = 502;
            }
            r
        }
    }
}

/// POST /api/rent/check: look again for machines left running. Asks each machine service that is
/// switched on and has its key here.
pub fn post_check(b: &Brain, c: &Call) -> Reply {
    let (_bd, st, cfg) = match start(b, c) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let keys = Keys { b, cfg: &cfg };
    let asks = services().iter().any(|s| s["kind"] == "machine" && st["enabled"].get(s_str(s, "id").as_str()) == Some(&json!(true)) && !keys.key(&s["keyEnv"]).is_empty());
    if asks {
        let d = b.desk();
        d.rentals().find_left(d);
    }
    answer_view(b)
}

/// POST /api/rent/forget: the chat page's Rented GPU switch went off, so the next hire asks again.
pub fn post_forget(b: &Brain, c: &Call) -> Reply {
    if let Err(r) = start(b, c) {
        return r;
    }
    if let Some(d) = b.agent.get() {
        d.rentals().forget();
    }
    Reply::ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::WebReply;
    use std::sync::Mutex;

    /// One web call the fake was asked: the address and its headers.
    type Asked = (String, Vec<(String, String)>);

    /// A model list server that is only a function: it never leaves this process.
    struct Fake {
        status: u16,
        body: String,
        asked: Mutex<Vec<Asked>>,
    }

    impl Outside for Fake {
        fn run(&self, _file: &str, _args: &[String], _timeout: std::time::Duration) -> Option<String> {
            None
        }
        fn get(&self, url: &str, headers: &[(String, String)]) -> Result<WebReply, String> {
            self.asked.lock().unwrap().push((url.to_string(), headers.to_vec()));
            if self.status == 0 {
                return Err("fetch failed".into());
            }
            Ok(WebReply { status: self.status, body: self.body.clone() })
        }
    }

    /// A plain http address goes this way, with the same answers.
    impl crate::outside::Fetch for Fake {
        fn open(&self, _m: &str, _u: &str, _h: &[(String, String)], _c: &std::sync::Arc<crate::outside::Cut>) -> Result<crate::outside::Opened, String> {
            Err("not used".into())
        }
        fn send_web(&self, _m: &str, url: &str, headers: &[(String, String)], _b: &[u8], _c: &std::sync::Arc<crate::outside::Cut>) -> Result<crate::outside::Opened, String> {
            let r = self.get(url, headers)?;
            Ok(crate::outside::Opened { status: r.status, headers: vec![], body: Box::new(std::io::Cursor::new(r.body.into_bytes())) })
        }
    }

    impl Fake {
        fn web(&self) -> Web<'_> {
            Web { out: self, fetch: self }
        }
    }

    #[test]
    fn a_model_list_at_a_plain_http_address_is_read() {
        let f = fake(200, json!({ "data": [{ "id": "my-model", "pricing": { "input": 0.5, "output": 1.5 } }] }));
        let p = read_price(&f.web(), &json!({ "service": "other", "address": "http://192.168.1.20:8000/v1", "model": "my-model" }), "").ok().flatten().unwrap();
        assert_eq!((p.in_per_m, p.out_per_m), (Some(0.5), Some(1.5)));
        let asked = f.asked.lock().unwrap();
        assert_eq!(asked[0].0, "http://192.168.1.20:8000/v1/models");
        assert!(asked[0].1.is_empty(), "no key, no header");
    }

    fn fake(status: u16, body: Value) -> Fake {
        Fake { status, body: body.to_string(), asked: Mutex::new(vec![]) }
    }

    const KEY: &str = "made-up-key-0000000000";

    #[test]
    fn money_reads_as_node_writes_it() {
        assert_eq!(money(None), "");
        assert_eq!(money(Some(&json!(null))), "");
        assert_eq!(money(Some(&json!(0))), "$0.00");
        assert_eq!(money(Some(&json!(0.005))), "under 1 cent");
        assert_eq!(money(Some(&json!(1.005))), "$1.00");
        assert_eq!(money(Some(&json!(0.29))), "$0.29");
        assert_eq!(money(Some(&json!("abc"))), "$NaN");
        assert_eq!(money(Some(&json!(true))), "$1.00");
        assert_eq!(money(Some(&json!(-0.001))), "$0.00");
        assert_eq!(money(Some(&json!(-5))), "$-5.00");
    }

    #[test]
    fn a_rental_is_cleaned_as_node_cleans_it() {
        let r = clean_rental(&json!({ "service": "runpod", "id": "abc123", "model": " Owner/Repo ", "name": "  my <big>\n  brain ", "card": "constructor", "cards": "4", "perHour": null, "region": "eu-1", "endpointId": "x" }), None).unwrap().unwrap();
        assert_eq!(r, json!({ "id": "abc123", "service": "runpod", "model": "Owner/Repo", "name": "my big brain", "card": "constructor", "cards": 4, "perHour": 0, "region": "eu-1" }));
        assert_eq!(cards_text(&r), "4 × Object on one machine");
        assert_eq!(price_line(&r), "about $0.00 an hour for 4 cards plus the minutes it takes to start");
        let o = clean_rental(&json!({ "service": "other", "id": 1234567, "model": "m", "address": " https://x.example/v1// ", "keyEnv": "MY_KEY" }), None).unwrap().unwrap();
        assert_eq!(o, json!({ "id": 1234567, "service": "other", "model": "m", "name": "m on Another service (address and key)", "address": "https://x.example/v1", "keyEnv": "MY_KEY" }));
        assert_eq!(clean_rental(&json!({ "service": "other", "id": "abcdef", "model": "m", "address": "ftp://x" }), None).unwrap(), None);
        assert_eq!(clean_rental(&json!({ "service": "nope", "model": "m" }), None).unwrap(), None);
        assert!(matches!(clean_rental(&json!({ "service": "together", "model": "m" }), None), Err(Odd::NotPorted(_))));
        assert_eq!(clean_rental(&json!(null), None), Err(Odd::Thrown("Cannot read properties of null (reading 'service')".into())));
    }

    #[test]
    fn a_gguf_spec_is_owner_repo_file() {
        assert!(is_gguf_spec("a/b/c.gguf"));
        assert!(is_gguf_spec("HF:a/b/dir/c.GGUF"));
        assert!(!is_gguf_spec("b/c.gguf"));
        assert!(!is_gguf_spec("a/b/.gguf"));
        let m = &json!({ "kind": "machine" });
        assert!(machine_model_problem(m, "gpt-oss-20b.gguf").starts_with("A machine can't find \"gpt-oss-20b.gguf\""));
        assert_eq!(machine_model_problem(m, "a/b/c.gguf"), "");
        assert_eq!(machine_model_problem(&json!({ "kind": "answer" }), "x.gguf"), "");
    }

    #[test]
    fn find_it_matches_names_as_node_does() {
        let list = vec![json!({ "id": "meta/Llama-3.3-70B-Instruct-FP8" }), json!({ "id": "qwen/qwen3-235b-a22b", "name": "Qwen3 235B" }), json!(5)];
        assert_eq!(match_model(&list, "Qwen/Qwen3-235B-A22B", "").unwrap(), Some(json!("qwen/qwen3-235b-a22b")));
        assert_eq!(match_model(&list, "", "llama-3.3-70b-instruct").unwrap(), Some(json!("meta/Llama-3.3-70B-Instruct-FP8")));
        assert_eq!(match_model(&list, "", "llama-3.3").unwrap(), Some(json!("meta/Llama-3.3-70B-Instruct-FP8")));
        assert_eq!(match_model(&list, "", "abc").unwrap(), None);
        assert_eq!(match_model(&[json!(null)], "", "abcd"), Err("Cannot read properties of null (reading 'id')".into()));
        let s = service_of(Some(&json!("openrouter"))).unwrap();
        let f = fake(200, json!({ "data": list }));
        assert_eq!(find_model(&f.web(), s, "Qwen/Qwen3-235B-A22B", "", "", KEY).ok().flatten(), Some(json!("qwen/qwen3-235b-a22b")));
        let asked = f.asked.lock().unwrap();
        assert_eq!(asked[0].0, "https://openrouter.ai/api/v1/models");
        assert_eq!(asked[0].1, vec![("authorization".to_string(), format!("Bearer {KEY}"))]);
        let none = fake(200, json!({}));
        assert!(matches!(find_model(&none.web(), s, "", "", "http://127.0.0.1:9", KEY), Ok(None)));
        assert!(none.asked.lock().unwrap().is_empty(), "a plain address is never asked");
        let bad = fake(401, json!({}));
        assert!(matches!(find_model(&bad.web(), s, "a", "", "", KEY), Err(Ask::Said(e)) if e == "OpenRouter answered 401 when asked for its model list"));
        let odd = fake(200, json!({ "data": { "x": 1 } }));
        assert!(matches!(find_model(&odd.web(), s, "a", "", "", KEY), Err(Ask::Said(e)) if e == "(list || []).map is not a function"));
    }

    #[test]
    fn the_price_is_read_from_the_service() {
        let r = json!({ "id": "abcdef", "service": "openrouter", "model": "x/y" });
        let f = fake(200, json!({ "data": [{ "id": "x/y", "pricing": { "prompt": "0.000003", "completion": "0.000015" }, "context_length": 131072 }] }));
        let p = read_price(&f.web(), &r, KEY).ok().flatten().unwrap();
        assert_eq!((p.in_per_m, p.out_per_m, p.context), (Some(0.000003 * 1e6), Some(0.000015 * 1e6), json!(131072)));
        let t = fake(200, json!([{ "id": "x/y", "pricing": { "input": 0.88, "output": "abc" } }]));
        let p = read_price(&t.web(), &r, KEY).ok().flatten().unwrap();
        assert_eq!((p.in_per_m, p.out_per_m, p.context), (Some(0.88), None, json!(null)));
        let gone = fake(200, json!({ "data": [] }));
        assert!(matches!(read_price(&gone.web(), &r, KEY), Err(Ask::Said(e)) if e == "OpenRouter has no model called \"x/y\". Check the name on its model list."));
        let down = fake(0, json!({}));
        assert!(matches!(read_price(&down.web(), &r, KEY), Err(Ask::Said(e)) if e == "fetch failed"));
        // Google's list price is Bob's own; nothing is asked.
        let g = fake(500, json!({}));
        let p = read_price(&g.web(), &json!({ "service": "gemini", "model": "gemini-4-neon" }), KEY).ok().flatten().unwrap();
        assert_eq!((p.in_per_m, p.out_per_m, p.context), (Some(3.0), Some(15.0), json!(1048576)));
        assert!(g.asked.lock().unwrap().is_empty());
    }

    #[test]
    fn caps_and_lists_are_cleaned() {
        let st = clean_rentals(&json!({ "enabled": { "openrouter": true, "nope": true, "vast": "yes" }, "warned": { "vast": true, "runpod": 1 }, "caps": { "month": "12.345", "job": -1, "minutes": 99999 }, "list": [{ "service": "openrouter", "id": "aaaaaa", "model": "m" }, { "service": "openrouter", "id": "aaaaaa", "model": "n" }], "current": "aaaaaa" })).unwrap();
        assert_eq!(st["enabled"], json!({ "openrouter": true }));
        assert_eq!(st["warned"], json!({ "vast": true }));
        assert_eq!(st["caps"], json!({ "month": 12.35, "job": 0, "minutes": 1440 }));
        assert_eq!(st["list"].as_array().unwrap().len(), 1);
        assert_eq!(st["current"], "aaaaaa");
        assert_eq!(clean_rentals(&json!({ "caps": null })), Err(Odd::Thrown("Cannot read properties of null (reading 'month')".into())));
    }
}
