// "Forgot it?" on the lock screen (Bob's lock-reset.js and lock-reset-routes.js). Two ways back in, both off until the
// owner sets them up in Settings:
//
// 1. A spare key kept by another of the owner's devices. It gives everything back, encrypted chats too. This computer
//    makes a recovery key (config.json lock.spare, locked with the box) and a spare: the chats' key encrypted with that
//    recovery key. Another device picks the spare up once, over the Mesh, and this computer then holds no copy.
//    Neither half opens anything alone. To reset, the lock screen asks (15 minutes), the owner presses "Let it reset"
//    on the other device, and a new passcode is made here for the same key.
// 2. A code by email or Discord message: 8 digits, once, 10 minutes, five tries, sent only to the owner's own email
//    account or their own Discord messages. It opens the lock screen only. Encrypted chats and memory can't be opened
//    with it: they are set aside, still encrypted, with the lock they had.
//
// The formats (the spare's bytes, its check, config.json's lock.spare and lock.reset, spare-keys.json, the calls between
// devices) are Bob's, so a spare works between Bob and Lightsmith either way round.
//
//   GET  /api/lock/reset                     what is set up (never a key or a code)
//   POST /api/lock/reset { offer | cancel | drop | email, discord }
//   GET  /api/spares                         the spares this computer keeps for other devices, and which are asking
//   POST /api/spares { pickup: address | letReset: id | forget: id }
//   POST /api/lock/spare/pickup { name }     from another device: the waiting spare, once
//   GET  /api/lock/spare/asking              from another device: is this one waiting for a yes?
//   POST /api/lock/spare/give { key, name }  from the device that keeps the spare: "Let it reset"
//   GET  /unlock/forgot, POST /unlock/spare-ask, spare-new, send-code, code   the lock screen (bob-core routes.rs)

use crate::crypto::{base64_decode, gcm_open, gcm_seal, hmac_sha256};
use crate::js::{self, truthy};
use crate::outside::Cut;
use crate::{people, vault, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const MINUTE: i64 = 60_000;
const ASK: i64 = 15 * MINUTE;
const OFFER: i64 = 15 * MINUTE;
const CODE: i64 = 10 * MINUTE;
const MAX_KEEP: usize = 12;
const SPARE_AAD: &[u8] = b"bob-spare-key-1";
/// How long another device may take to start its answer.
const WAIT: Duration = Duration::from_secs(8);

// ---------------------------------------------------------------- the spare

/// makeSpare: the chats' key encrypted with the recovery key.
fn make_spare(key: &[u8; 32], rec: &[u8; 32]) -> String {
    let iv: [u8; 12] = vault::random_bytes(12).try_into().unwrap();
    let (body, tag) = gcm_seal(rec, &iv, SPARE_AAD, key);
    crate::refs::base64(&[&iv[..], &tag, &body].concat())
}

/// openSpare: the chats' key, or None when this isn't a spare for that recovery key.
fn open_spare(spare: &str, rec: &[u8; 32]) -> Option<[u8; 32]> {
    let b = base64_decode(spare);
    if b.len() < 29 {
        return None;
    }
    gcm_open(rec, b[..12].try_into().ok()?, SPARE_AAD, &b[28..], &b[12..28])?.try_into().ok()
}

/// keyCheck: names a key without giving it away.
fn key_check(key: &[u8; 32]) -> String {
    crate::hash::hex(&hmac_sha256(key, &[b"bob-spare-check"]))[..32].to_string()
}

fn code_hash(code: &str) -> [u8; 32] {
    crate::hash::sha256(format!("bob-reset-code:{code}").as_bytes())
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// cleanName, for a device's name as another device sends it.
fn clean_name(v: Option<&Value>) -> String {
    let s: String = js::string_or_empty(v).chars().filter(|c| c.is_alphanumeric() || " '._-".contains(*c)).collect();
    let s = js::slice(js::trim(&s), 40);
    if s.is_empty() {
        "another device".into()
    } else {
        s
    }
}

// ---------------------------------------------------------------- what is held in memory

#[derive(Default)]
struct Held {
    /// The spare waiting to be picked up, and until when.
    offer: Option<(String, i64)>,
    ask: Option<Asked>,
    code: Option<Code>,
    /// When codes were sent (one a minute, five an hour), and spares given back (five a minute).
    sent: Vec<i64>,
    gives: Vec<i64>,
}

struct Asked {
    until: i64,
    /// The key the other device's spare opened, and that device's name.
    yes: Option<([u8; 32], String)>,
}

struct Code {
    hash: [u8; 32],
    until: i64,
    tries: u32,
    via: &'static str,
    to: String,
}

fn with_held<T>(b: &Brain, f: impl FnOnce(&mut Held) -> T) -> T {
    static H: OnceLock<Mutex<HashMap<PathBuf, Held>>> = OnceLock::new();
    f(H.get_or_init(Default::default).lock().unwrap().entry(b.home.data_dir.clone()).or_default())
}

// ---------------------------------------------------------------- sending a code

/// How a code reaches the owner: always the owner's own account, whoever is signed in. Tests pass their own.
trait Send {
    fn email_ready(&self) -> bool;
    fn discord_ready(&self) -> bool;
    /// Sends it; the address as the lock screen may show it.
    fn email(&self, text: &str) -> Result<String, String>;
    fn discord(&self, text: &str) -> Result<(), String>;
}

struct Real<'a>(&'a Brain);

impl Real<'_> {
    /// (host, port, address, app password) of the owner's account.
    fn account(&self) -> (String, u16, String, String) {
        let b = self.0;
        let (host, port, user) = crate::rooms::sending(&owner_cfg(b));
        let password = crate::secret_box::owner_key(&b.home.data_dir, &b.machine, &b.locked_box(), crate::more_tools::EMAIL_KEY);
        (host, port, user, password)
    }
}

impl Send for Real<'_> {
    fn email_ready(&self) -> bool {
        let (host, _, user, password) = self.account();
        !host.is_empty() && !user.is_empty() && !password.is_empty()
    }
    fn discord_ready(&self) -> bool {
        self.0.bots.of(self.0).discord.dm_ready()
    }
    fn email(&self, text: &str) -> Result<String, String> {
        let (host, port, user, password) = self.account();
        crate::email_send::to_self(&crate::email_send::Real, &host, port, &user, &password, "Lightsmith: passcode reset code", text, js::now_ms() as i64)?;
        Ok(crate::email_send::mask(&user))
    }
    fn discord(&self, text: &str) -> Result<(), String> {
        self.0.bots.of(self.0).discord.dm_now(text)
    }
}

// ---------------------------------------------------------------- the settings

/// The owner's settings, also while someone else is signed in.
fn owner_cfg(b: &Brain) -> Value {
    crate::config::load_owner(&b.home, &b.machine)
}

/// lock.spare, from config.json itself: the settings leave every secret field out, this key too.
fn spare_of(b: &Brain) -> Value {
    let raw = js::read_json(&b.home.config_file).unwrap_or(Value::Null);
    raw.pointer("/lock/spare").filter(|s| s.is_object()).cloned().unwrap_or_else(|| json!({}))
}

fn kept_by(spare: &Value) -> Vec<Value> {
    spare["keptBy"].as_array().cloned().unwrap_or_default()
}

fn way_on(cfg: &Value, way: &str) -> bool {
    cfg.pointer(&format!("/lock/reset/{way}")) == Some(&json!(true))
}

/// recKey: this computer's half.
fn rec_key(b: &Brain, spare: &Value) -> Option<[u8; 32]> {
    let kept = spare["key"].as_str().filter(|k| !k.is_empty())?;
    base64_decode(&b.locked_box().open(kept)).try_into().ok()
}

fn save(b: &Brain, patch: Value) -> Result<(), String> {
    let Value::Object(p) = patch else { return Ok(()) };
    crate::safety_routes::save_lock(b, &p)
}

fn log(b: &Brain, text: &str) {
    crate::logbook::log(&b.cfg(), "settings", &format!("passcode reset: {text}"));
}

/// view: what Settings shows.
fn view(b: &Brain, w: &dyn Send, now: i64) -> Value {
    let cfg = owner_cfg(b);
    let s = spare_of(b);
    let until = with_held(b, |h| h.offer.as_ref().map_or(0, |o| o.1));
    json!({
        "spareReady": truthy(s.get("key")),
        "keptBy": kept_by(&s).iter().map(|k| json!({ "name": k["name"], "at": k["at"] })).collect::<Vec<_>>(),
        "offerUntil": if until > now { until } else { 0 },
        "email": way_on(&cfg, "email"), "discord": way_on(&cfg, "discord"),
        "emailReady": w.email_ready(), "discordReady": w.discord_ready(),
    })
}

/// offerSpare: the spare waits 15 minutes for another device to pick it up.
fn offer(b: &Brain, now: i64) -> Result<(), String> {
    let cfg = owner_cfg(b);
    if !crate::safety::lock_on(&cfg) {
        return Err("Turn on Passcode lock first.".into());
    }
    let key = vault::key(&cfg).ok_or("Lock the app and unlock it with your passcode first.")?;
    let s = spare_of(b);
    let rec = match rec_key(b, &s).filter(|_| s["check"] == key_check(&key)) {
        Some(r) => r,
        None => {
            // A new recovery key: spares made with an older one stop fitting.
            let rec: [u8; 32] = vault::random_bytes(32).try_into().unwrap();
            let plain = crate::refs::base64(&rec);
            let kept = if crate::mesh::lock_secrets(&cfg) {
                let bx = b.locked_box();
                bx.seal(&plain).filter(|_| bx.ready()).ok_or("Encrypted secrets can't be opened on this computer, so the recovery key couldn't be saved.")?
            } else {
                plain
            };
            save(b, json!({ "spare": { "key": kept, "check": key_check(&key), "keptBy": [] } }))?;
            rec
        }
    };
    with_held(b, |h| h.offer = Some((make_spare(&key, &rec), now + OFFER)));
    log(b, "a spare key is ready to be picked up (15 minutes)");
    Ok(())
}

fn set_ways(b: &Brain, body: &Value, w: &dyn Send) -> Result<(), String> {
    let cfg = owner_cfg(b);
    let next = |k: &str| body.get(k).map_or(way_on(&cfg, k), |v| *v == json!(true));
    let (email, discord) = (next("email"), next("discord"));
    if email && !way_on(&cfg, "email") && !w.email_ready() {
        return Err("Set up Email account in Settings first.".into());
    }
    if discord && !way_on(&cfg, "discord") && !w.discord_ready() {
        return Err("Connect Discord in Settings and turn on its direct messages first.".into());
    }
    save(b, json!({ "reset": { "email": email, "discord": discord } }))?;
    let on = |x: bool| if x { "on" } else { "off" };
    log(b, &format!("codes by email {}, by Discord {}", on(email), on(discord)));
    Ok(())
}

const HERE_ONLY: &str = "This can only be changed on this computer itself.";

pub fn get_reset(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    Reply::ok(view(b, &Real(b), js::now_ms() as i64))
}

pub fn post_reset(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    change(b, &body_of(c), &Real(b), js::now_ms() as i64)
}

fn body_of(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn change(b: &Brain, body: &Value, w: &dyn Send, now: i64) -> Reply {
    if people::current(&b.home.data_dir).is_some() {
        return Reply::err(400, people::OWNER_ONLY_LOCK);
    }
    let r = if truthy(body.get("offer")) {
        offer(b, now)
    } else if truthy(body.get("cancel")) {
        with_held(b, |h| h.offer = None);
        Ok(())
    } else if truthy(body.get("drop")) {
        // Every spare stops fitting (a lost phone, say): the next one is made with a new recovery key.
        save(b, json!({ "spare": null })).map(|()| {
            with_held(b, |h| h.offer = None);
            log(b, "every spare key stopped working");
        })
    } else {
        set_ways(b, body, w)
    };
    match r {
        Ok(()) => Reply::ok(view(b, w, now)),
        Err(e) => Reply::err(400, &e),
    }
}

// ---------------------------------------------------------------- the calls other devices make

const DEVICES_ONLY: &str = "Spare keys go between your devices, over the Mesh.";

pub fn post_spare_pickup(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, DEVICES_ONLY);
    }
    pickup(b, body_of(c).get("name"), js::now_ms() as i64)
}

fn pickup(b: &Brain, name: Option<&Value>, now: i64) -> Reply {
    let Some((spare, _)) = with_held(b, |h| h.offer.take()).filter(|o| o.1 >= now) else {
        return Reply::err(404, "There's no spare key waiting. On that computer, press Get a spare key ready first.");
    };
    let mut s = spare_of(b);
    let name = clean_name(name);
    let mut kept: Vec<Value> = kept_by(&s).into_iter().filter(|k| k["name"] != name.as_str()).collect();
    kept.push(json!({ "name": name, "at": js::iso_time(now as f64) }));
    let extra = kept.len().saturating_sub(MAX_KEEP);
    s["keptBy"] = json!(kept[extra..]);
    let check = s["check"].clone();
    if let Err(e) = save(b, json!({ "spare": s })) {
        return Reply::err(500, &e);
    }
    log(b, &format!("{name} picked up a spare key"));
    Reply::ok(json!({ "key": spare, "check": check }))
}

fn asking(b: &Brain, now: i64) -> bool {
    with_held(b, |h| h.ask.as_ref().is_some_and(|a| a.until > now && a.yes.is_none()))
}

pub fn get_spare_asking(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, DEVICES_ONLY);
    }
    Reply::ok(json!({ "asking": asking(b, js::now_ms() as i64) }))
}

pub fn post_spare_give(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, DEVICES_ONLY);
    }
    let body = body_of(c);
    give(b, body["key"].as_str().unwrap_or(""), body.get("name"), js::now_ms() as i64)
}

fn give(b: &Brain, spare: &str, name: Option<&Value>, now: i64) -> Reply {
    let may = with_held(b, |h| {
        h.gives.retain(|t| now - t < MINUTE);
        h.gives.push(now);
        h.gives.len() <= 5
    });
    if !may {
        return Reply::err(429, "Too many tries. Wait a minute.");
    }
    if !asking(b, now) {
        return Reply::err(409, "Nobody asked to reset that computer. On its lock screen, press Forgot it?, then Ask my other device.");
    }
    let s = spare_of(b);
    let Some(key) = rec_key(b, &s).and_then(|r| open_spare(spare, &r)).filter(|k| s["check"] == key_check(k)) else {
        return Reply::err(400, "That spare key doesn't fit that computer any more. Get a new one ready on it once you're back in.");
    };
    let name = clean_name(name);
    with_held(b, |h| {
        if let Some(a) = h.ask.as_mut() {
            a.yes = Some((key, name.clone()));
        }
    });
    log(b, &format!("{name} allowed this computer to reset its passcode"));
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- the lock screen

/// screen: what the lock screen may offer.
fn screen(b: &Brain, w: &dyn Send, now: i64) -> Value {
    let cfg = owner_cfg(b);
    let s = spare_of(b);
    let kept: Vec<Value> = kept_by(&s).iter().map(|k| k["name"].clone()).collect();
    let asking = asking(b, now);
    let (by, code) = with_held(b, |h| {
        let by = h.ask.as_ref().filter(|a| a.until > now).and_then(|a| a.yes.as_ref()).map(|y| y.1.clone());
        (by, h.code.as_ref().filter(|c| c.until > now).map(|c| (c.via, c.to.clone())))
    });
    json!({
        "spare": truthy(s.get("key")) && !kept.is_empty(), "keptBy": kept, "asking": asking,
        "approved": by.is_some(), "by": by.unwrap_or_default(),
        "email": way_on(&cfg, "email") && w.email_ready(), "discord": way_on(&cfg, "discord") && w.discord_ready(),
        "codeSent": code.is_some(), "via": code.as_ref().map_or("", |c| c.0), "to": code.as_ref().map_or("", |c| c.1.as_str()),
        "encrypt": vault::owner_vault_on(&cfg), "minLength": crate::safety_routes::MIN_LEN,
    })
}

/// badCode: why these two can't be the new passcode.
fn new_code(next: &str, again: &str) -> Result<(), String> {
    crate::safety_routes::code_ok(next)?;
    if next != again {
        return Err("The two new passcodes don't match.".into());
    }
    Ok(())
}

/// The lock screen's own calls: GET /unlock/forgot and POST /unlock/<step>. bob-core lets them past the lock, from this
/// computer only. The new passcode's answer carries the lock's cookie, as POST /unlock does.
pub fn at_the_door(b: &Brain, method: &str, path: &str, body: &Value) -> Reply {
    step(b, method, path, body, &Real(b), js::now_ms() as i64)
}

fn step(b: &Brain, method: &str, path: &str, body: &Value, w: &dyn Send, now: i64) -> Reply {
    if !crate::safety::lock_on(&owner_cfg(b)) {
        return Reply::err(400, "The passcode lock is off.");
    }
    let t = |k: &str| body[k].as_str().unwrap_or("").to_string();
    let r = match (method, path) {
        ("GET", "/unlock/forgot") => Ok(None),
        ("POST", "/unlock/spare-ask") => ask_spare(b, now).map(|()| None).map_err(|e| (400, e)),
        ("POST", "/unlock/spare-new") => spare_new(b, &t("next"), &t("again"), now).map(Some),
        ("POST", "/unlock/send-code") => send_code(b, &t("via"), w, now).map(|()| None).map_err(|e| (400, e)),
        ("POST", "/unlock/code") => use_code(b, &t("code"), &t("next"), &t("again"), now).map(Some),
        _ => return Reply::err(404, "Not here."),
    };
    match r {
        Ok(None) => Reply::ok(screen(b, w, now)),
        Ok(Some(aside)) => {
            let token = crate::safety_routes::with_door(b, |d| {
                d.lock_now();
                d.grant(now)
            });
            if let Some(d) = b.agent.get() {
                d.person_changed();
            }
            Reply::ok(json!({ "ok": true, "aside": aside, "view": people::view(&b.cfg()) })).header("set-cookie", &crate::safety_routes::cookie(&token))
        }
        Err((status, e)) => {
            let mut r = Reply::err(status, &e);
            r.body["locked"] = json!(true);
            r
        }
    }
}

fn ask_spare(b: &Brain, now: i64) -> Result<(), String> {
    let s = spare_of(b);
    if !truthy(s.get("key")) || kept_by(&s).is_empty() {
        return Err("No other device keeps a spare key for this computer.".into());
    }
    with_held(b, |h| h.ask = Some(Asked { until: now + ASK, yes: None }));
    log(b, "asked the other device to allow a reset (15 minutes)");
    Ok(())
}

type Refused = (u16, String);

/// finishSpare: the new passcode locks the same key, so nothing is lost.
fn spare_new(b: &Brain, next: &str, again: &str, now: i64) -> Result<String, Refused> {
    let no = |e: String| (400, e);
    let key = with_held(b, |h| h.ask.as_ref().filter(|a| a.until > now).and_then(|a| a.yes.as_ref()).map(|y| y.0)).ok_or_else(|| no("Your other device hasn't allowed it yet, or it took longer than 15 minutes.".into()))?;
    new_code(next, again).map_err(no)?;
    people::back_to_owner(b)?;
    let (salt, wrapped) = vault::wrap(next, &key);
    save(b, json!({ "salt": salt, "wrapped": wrapped })).map_err(|e| (500, e))?;
    vault::set_key(&owner_cfg(b), Some(key));
    with_held(b, |h| h.ask = None);
    log(b, "new passcode made with the spare key; encrypted chats and memory kept");
    Ok(String::new())
}

fn send_code(b: &Brain, via: &str, w: &dyn Send, now: i64) -> Result<(), String> {
    let cfg = owner_cfg(b);
    let via = match via {
        "email" if way_on(&cfg, via) && w.email_ready() => "email",
        "discord" if way_on(&cfg, via) && w.discord_ready() => "discord",
        _ => return Err("That way isn't set up.".into()),
    };
    // Counted before it is sent, so two presses at once send one code.
    with_held(b, |h| {
        h.sent.retain(|t| now - t < 60 * MINUTE);
        if h.sent.last().is_some_and(|t| now - t < MINUTE) {
            return Err("A code was just sent. Wait a minute before asking for another.".to_string());
        }
        if h.sent.len() >= 5 {
            return Err("Five codes an hour is the most. Try again later.".into());
        }
        h.sent.push(now);
        Ok(())
    })?;
    let code = eight_digits();
    let text = format!("Your code to reset Lightsmith's passcode: {code}\n\nIt works once, for {} minutes, on Lightsmith's lock screen. If you didn't ask for it, someone at your computer did. You can ignore this message, and nothing changes.", CODE / MINUTE);
    match if via == "email" { w.email(&text) } else { w.discord(&text).map(|()| String::new()) } {
        Ok(to) => {
            with_held(b, |h| h.code = Some(Code { hash: code_hash(&code), until: now + CODE, tries: 0, via, to }));
            log(b, &format!("a code was sent by {via}"));
            Ok(())
        }
        Err(e) => {
            with_held(b, |h| h.sent.retain(|t| *t != now));
            log(b, &format!("couldn't send a code by {via} ({e})"));
            Err(format!("Couldn't send it: {e}."))
        }
    }
}

/// Eight digits, each code as likely as the next.
fn eight_digits() -> String {
    const N: u32 = 90_000_000;
    loop {
        let n = u32::from_le_bytes(vault::random_bytes(4).try_into().unwrap());
        if n < u32::MAX - u32::MAX % N {
            return (10_000_000 + n % N).to_string();
        }
    }
}

/// useCode: past the lock with a new key. The name of the folder the encrypted files were set aside in, "" when there
/// were none.
fn use_code(b: &Brain, code: &str, next: &str, again: &str, now: i64) -> Result<String, Refused> {
    let no = |e: &str| (400, e.to_string());
    with_held(b, |h| match h.code.as_ref() {
        Some(c) if c.until > now && c.tries < 5 => Ok(()),
        c => {
            let e = if c.is_some_and(|c| c.until > now) { "Too many wrong codes. Ask for a new one." } else { "That code has run out. Ask for a new one." };
            h.code = None;
            Err(no(e))
        }
    })?;
    new_code(next, again).map_err(|e| no(&e))?;
    let typed = code_hash(&code.split_whitespace().collect::<String>());
    let via = with_held(b, |h| {
        let c = h.code.as_mut()?;
        c.tries += 1;
        same(&typed, &c.hash).then_some(c.via)
    })
    .ok_or_else(|| no("That code isn't right."))?;
    // A running reply would go on saving with the old key.
    people::not_while_busy(b).map_err(said)?;
    people::back_to_owner(b)?;
    let cfg = owner_cfg(b);
    let aside = set_aside(&cfg, now).map_err(|e| (500, format!("The encrypted chats couldn't be set aside ({e}), so nothing was changed.")))?;
    let key: [u8; 32] = vault::random_bytes(32).try_into().unwrap();
    let (salt, wrapped) = vault::wrap(next, &key);
    if let Err(e) = save(b, json!({ "salt": salt, "wrapped": wrapped, "spare": null })) {
        put_back(&aside.moved);
        return Err((500, format!("The new passcode couldn't be saved ({e}), so nothing was changed.")));
    }
    vault::set_key(&owner_cfg(b), Some(key));
    with_held(b, |h| (h.code, h.offer, h.ask) = (None, None, None));
    log(b, &format!("new passcode made with a code by {via}{}", if aside.name.is_empty() { String::new() } else { format!("; encrypted chats and memory set aside in {}", aside.name) }));
    Ok(aside.name)
}

pub(crate) fn said(r: Reply) -> Refused {
    (r.status, r.body["error"].as_str().unwrap_or("That didn't work.").to_string())
}

#[derive(Default)]
struct Aside {
    name: String,
    /// (where it was, where it is).
    moved: Vec<(PathBuf, PathBuf)>,
}

fn put_back(moved: &[(PathBuf, PathBuf)]) {
    for (from, to) in moved.iter().rev() {
        let _ = std::fs::rename(to, from);
    }
}

/// setAside: the encrypted files go to a folder of their own with the lock they had (old-lock.json), so nothing is lost
/// or written over. All of them, or none.
fn set_aside(cfg: &Value, now: i64) -> Result<Aside, String> {
    let locked: Vec<PathBuf> = vault::vault_files(cfg).into_iter().filter(|f| std::fs::read(f).is_ok_and(|t| vault::is_sealed(&t))).collect();
    if locked.is_empty() {
        return Ok(Aside::default());
    }
    let data = PathBuf::from(js::string_or_empty(cfg.get("dataDir")));
    let stamp = js::iso_time(now as f64).replace([':', 'T'], "-");
    let base = format!("locked-before-reset-{}", &stamp[..16]);
    let name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|n| !data.join(n).exists()).unwrap_or(base);
    let dir = data.join(&name);
    let mut out = Aside { name, moved: Vec::new() };
    let work = |moved: &mut Vec<(PathBuf, PathBuf)>| -> std::io::Result<()> {
        std::fs::create_dir_all(dir.join("sessions"))?;
        let mut old = Map::new();
        for k in ["salt", "wrapped"] {
            old.insert(k.into(), cfg["lock"][k].clone());
        }
        old.insert("note".into(), json!("The lock these files had. The old passcode opens it."));
        crate::saving::save_json(&dir.join("old-lock.json"), &Value::Object(old), 2)?;
        for f in locked {
            let file = f.file_name().unwrap_or_default();
            let to = if f.parent() == Some(data.join("sessions").as_path()) { dir.join("sessions").join(file) } else { dir.join(file) };
            std::fs::rename(&f, &to)?;
            moved.push((f, to));
        }
        Ok(())
    };
    match work(&mut out.moved) {
        Ok(()) => Ok(out),
        Err(e) => {
            put_back(&out.moved);
            Err(e.to_string())
        }
    }
}

// ---------------------------------------------------------------- the spares this computer keeps for other devices

fn spares_file(b: &Brain) -> PathBuf {
    b.home.data_dir.join("spare-keys.json")
}

/// SpareKeeper.load: { id, bob, address, key, at } each, the keys opened.
fn spares(b: &Brain) -> Vec<Value> {
    let raw = js::read_json(&spares_file(b)).unwrap_or(Value::Null);
    let bx = b.locked_box();
    let mut list = raw["list"].as_array().cloned().unwrap_or_default();
    for x in &mut list {
        x["key"] = json!(bx.open(x["key"].as_str().unwrap_or("")));
    }
    list.retain(|x| truthy(x.get("id")) && truthy(x.get("key")));
    list
}

fn save_spares(b: &Brain, mut list: Vec<Value>) -> Result<(), String> {
    if crate::mesh::lock_secrets(&b.cfg()) {
        let bx = b.locked_box();
        for x in &mut list {
            let shut = bx.seal(x["key"].as_str().unwrap_or("")).filter(|_| bx.ready()).ok_or("Encrypted secrets can't be opened on this computer, so the spare key wasn't saved.")?;
            x["key"] = json!(shut);
        }
    }
    let extra = list.len().saturating_sub(MAX_KEEP);
    crate::saving::save_json(&spares_file(b), &json!({ "list": list[extra..] }), 2).map_err(|e| e.to_string())
}

/// One call to a device: its status and JSON.
fn call(b: &Brain, address: &str, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value, String), String> {
    let link = b.mesh_link();
    let d = link.device(address).ok_or("That device isn't on your Mesh list any more.")?;
    let name = d.label().to_string();
    let r = link.call(&d, method, path, body, WAIT, &Cut::new()).map_err(|e| format!("Couldn't reach {name} ({e})."))?;
    let status = r.status;
    Ok((status, crate::mesh_link::json_of(r), name))
}

fn refused(status: u16, v: &Value, name: &str) -> String {
    v["error"].as_str().map_or_else(|| format!("{name} refused ({status})."), str::to_string)
}

fn spares_view(b: &Brain) -> Value {
    let kept = spares(b);
    let asking: Vec<bool> = std::thread::scope(|s| {
        let all: Vec<_> = kept.iter().map(|k| s.spawn(|| call(b, k["address"].as_str().unwrap_or(""), "GET", "/api/lock/spare/asking", None).is_ok_and(|r| r.1["asking"] == true))).collect();
        all.into_iter().map(|t| t.join().unwrap_or(false)).collect()
    });
    json!({
        "kept": kept.iter().zip(asking).map(|(k, a)| json!({ "id": k["id"], "bob": k["bob"], "address": k["address"], "at": k["at"], "asking": a })).collect::<Vec<_>>(),
        "bobs": b.mesh_link().devices().iter().map(|d| json!({ "name": d.label(), "address": d.address })).collect::<Vec<_>>(),
    })
}

pub fn get_spares(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    Reply::ok(spares_view(b))
}

pub fn post_spares(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    if people::current(&b.home.data_dir).is_some() {
        return Reply::err(400, people::OWNER_ONLY_LOCK);
    }
    let body = body_of(c);
    let t = |k: &str| body[k].as_str().filter(|s| !s.is_empty());
    let r = if let Some(at) = t("pickup") {
        keep_spare(b, at)
    } else if let Some(id) = t("letReset") {
        let_reset(b, id)
    } else if let Some(id) = t("forget") {
        save_spares(b, spares(b).into_iter().filter(|x| x["id"] != id).collect()).map(|()| json!({ "ok": true }))
    } else {
        Err("Nothing to do.".into())
    };
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

/// SpareKeeper.pickup: the spare another device has ready, kept here.
fn keep_spare(b: &Brain, address: &str) -> Result<Value, String> {
    let me = crate::mesh_pair::my_name(b);
    let (status, v, name) = call(b, address, "POST", "/api/lock/spare/pickup", Some(&json!({ "name": me })))?;
    let Some(key) = v["key"].as_str().filter(|k| status == 200 && !k.is_empty()) else { return Err(refused(status, &v, &name)) };
    let mut list: Vec<Value> = spares(b).into_iter().filter(|x| x["address"] != address).collect();
    let id: String = crate::hash::hex(&vault::random_bytes(6));
    list.push(json!({ "id": id, "bob": clean_name(Some(&json!(name))), "address": address, "key": key, "at": js::iso_time(js::now_ms()) }));
    save_spares(b, list)?;
    log(b, &format!("keeping a spare key for {name}"));
    Ok(json!({ "ok": true }))
}

/// "Let it reset", pressed in this computer's own Settings.
fn let_reset(b: &Brain, id: &str) -> Result<Value, String> {
    let s = spares(b).into_iter().find(|x| x["id"] == id).ok_or("That spare key isn't here any more.")?;
    let me = crate::mesh_pair::my_name(b);
    let (status, v, name) = call(b, s["address"].as_str().unwrap_or(""), "POST", "/api/lock/spare/give", Some(&json!({ "key": s["key"], "name": me })))?;
    if status != 200 {
        return Err(refused(status, &v, &name));
    }
    log(b, &format!("allowed {name} to reset its passcode (your click)"));
    Ok(json!({ "ok": true, "bob": name }))
}

/// Whether the lock screen's own calls include this one (bob-core asks before the lock).
pub fn is_step(method: &str, path: &str) -> bool {
    match path.strip_prefix("/unlock/") {
        Some("forgot") => method == "GET",
        Some("spare-ask" | "spare-new" | "send-code" | "code") => method == "POST",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_link::{self, tests as fake};
    use std::sync::Arc;

    #[derive(Default)]
    struct Post {
        sent: Mutex<Vec<String>>,
        down: bool,
    }
    impl Send for Post {
        fn email_ready(&self) -> bool {
            true
        }
        fn discord_ready(&self) -> bool {
            false
        }
        fn email(&self, text: &str) -> Result<String, String> {
            if self.down {
                return Err("the mail server hung up".into());
            }
            self.sent.lock().unwrap().push(text.into());
            Ok("m...@example.com".into())
        }
        fn discord(&self, _: &str) -> Result<(), String> {
            unreachable!("Discord isn't set up")
        }
    }
    impl Post {
        fn code(&self) -> String {
            let all = self.sent.lock().unwrap();
            all.last().unwrap().split_once("passcode: ").unwrap().1[..8].to_string()
        }
    }

    const T0: i64 = 1_797_930_000_000;

    /// A home with the lock on, its chats encrypted, one chat and a memory file, and the passcode "first-code".
    fn home(tag: &str) -> (PathBuf, Brain) {
        let dir = std::env::temp_dir().join(format!("ls-lock-reset-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bob = dir.join("home/inn/bob");
        std::fs::create_dir_all(bob.join("sessions")).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"lockSecrets":false}"#).unwrap();
        std::fs::write(bob.join("settings.json"), r#"{"profilesOn":true}"#).unwrap();
        std::fs::write(bob.join("sessions/main.json"), r#"[{"role":"user","content":"hello there"}]"#).unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        let b = Brain::with_machine(home, crate::config::Machine::test());
        std::fs::write(b.cfg()["memoryFile"].as_str().unwrap(), "- likes tea\n").unwrap();
        let r = crate::safety_routes::post_lock(&b, &Call::post("/api/lock", json!({ "enabled": true, "encrypt": true, "newPasscode": "first-code" })));
        assert_eq!(r.status, 200, "{:?}", r.body);
        (dir, b)
    }
    fn chat(b: &Brain) -> Option<String> {
        vault::read_text(&b.cfg(), &b.home.data_dir.join("sessions/main.json")).ok().flatten()
    }
    fn at(b: &Brain, w: &Post, path: &str, body: Value, now: i64) -> Reply {
        step(b, if path == "forgot" { "GET" } else { "POST" }, &format!("/unlock/{path}"), &body, w, now)
    }

    #[test]
    fn a_spare_opens_only_with_its_own_half() {
        let (key, rec) = ([3u8; 32], [4u8; 32]);
        let s = make_spare(&key, &rec);
        assert_eq!(open_spare(&s, &rec), Some(key));
        assert_eq!(open_spare(&s, &[5u8; 32]), None);
        assert_eq!(open_spare("bm8=", &rec), None);
        // Made with Bob's lock-reset.js (4ac3ae6): makeSpare and keyCheck for these two keys.
        assert_eq!(key_check(&key), "9e884df6ac1964cbf6bc6193dccb3259");
        assert_eq!(open_spare("KVjs6RqzBBURf9vDGSpLAgp3YzcjMx52LYbeiagJ246wHHoK2rioQTN9XN8OoVny/EmlY8JG1zhqzzKm", &rec), Some(key));
        assert!((0..200).all(|_| eight_digits().len() == 8));
    }

    #[test]
    fn a_spare_key_gives_everything_back() {
        let (dir, b) = home("spare");
        let w = Post::default();
        let own = |body: Value, now: i64| change(&b, &body, &w, now);
        assert_eq!(at(&b, &w, "spare-ask", json!({}), T0).status, 400, "nobody keeps one yet");
        assert_eq!(pickup(&b, None, T0).status, 404);
        assert_eq!(own(json!({ "offer": true }), T0).body["offerUntil"], T0 + OFFER);
        assert_eq!(pickup(&b, None, T0 + OFFER + 1).status, 404, "it waits 15 minutes");
        own(json!({ "offer": true }), T0);
        let got = pickup(&b, Some(&json!("Den <laptop>")), T0 + 1);
        let spare = got.body["key"].as_str().unwrap().to_string();
        assert_eq!(pickup(&b, None, T0 + 2).status, 404, "once only");
        assert!(!std::fs::read_to_string(dir.join("config.json")).unwrap().contains(&spare), "no copy is kept here");

        // The app starts again, locked.
        vault::set_key(&b.cfg(), None);
        assert_eq!(give(&b, &spare, None, T0 + 3).status, 409, "only when the lock screen asked");
        let s = at(&b, &w, "spare-ask", json!({}), T0 + 4);
        assert_eq!((&s.body["asking"], &s.body["keptBy"]), (&json!(true), &json!(["Den laptop"])), "{:?}", s.body);
        assert_eq!(at(&b, &w, "spare-new", json!({ "next": "second-code", "again": "second-code" }), T0 + 5).status, 400);
        assert_eq!(give(&b, "bm8=", None, T0 + 6).status, 400);
        assert_eq!(give(&b, &spare, Some(&json!("Den")), T0 + 7).status, 200);
        assert_eq!(at(&b, &w, "forgot", json!({}), T0 + 8).body["by"], "Den");
        assert_eq!(at(&b, &w, "spare-new", json!({ "next": "second-code", "again": "other" }), T0 + 9).status, 400);
        let r = at(&b, &w, "spare-new", json!({ "next": "second-code", "again": "second-code" }), T0 + 10);
        assert_eq!((r.status, &r.body["aside"]), (200, &json!("")), "{:?}", r.body);
        assert!(r.raw.unwrap().headers.iter().any(|(k, v)| k == "set-cookie" && v.starts_with("bob_lock=")));
        assert!(chat(&b).unwrap().contains("hello there"));
        assert_eq!((people::unlock(&b, "main", "first-code").status, people::unlock(&b, "main", "second-code").status), (401, 200));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_code_opens_the_lock_and_sets_the_encrypted_chats_aside() {
        let (dir, b) = home("code");
        let w = Post::default();
        assert_eq!(at(&b, &w, "send-code", json!({ "via": "email" }), T0).status, 400, "off until it is switched on");
        assert_eq!(change(&b, &json!({ "discord": true }), &w, T0).status, 400);
        assert_eq!(change(&b, &json!({ "email": true }), &w, T0).body["email"], true);
        vault::set_key(&b.cfg(), None);
        let s = at(&b, &w, "send-code", json!({ "via": "email" }), T0);
        assert_eq!((&s.body["codeSent"], &s.body["to"], &s.body["encrypt"]), (&json!(true), &json!("m...@example.com"), &json!(true)), "{:?}", s.body);
        assert!(!s.body.to_string().contains(&w.code()), "the lock screen never says it");
        assert_eq!(at(&b, &w, "send-code", json!({ "via": "email" }), T0 + 1000).status, 400, "one a minute");
        let use_it = |code: &str, now: i64| at(&b, &w, "code", json!({ "code": code, "next": "second-code", "again": "second-code" }), now);
        for i in 0..5 {
            assert_eq!(use_it("00000000", T0 + 2000 + i).body["error"], "That code isn't right.");
        }
        assert_eq!(use_it(&w.code(), T0 + 3000).body["error"], "Too many wrong codes. Ask for a new one.");
        at(&b, &w, "send-code", json!({ "via": "email" }), T0 + MINUTE);
        assert_eq!(use_it(&w.code(), T0 + MINUTE + CODE).status, 400, "ten minutes");
        let later = T0 + 20 * MINUTE;
        at(&b, &w, "send-code", json!({ "via": "email" }), later);
        let r = use_it(&w.code(), later + 1);
        assert_eq!(r.status, 200, "{:?}", r.body);
        assert_eq!(use_it(&w.code(), later + 2).status, 400, "once only");

        // Everything encrypted is in a folder of its own, still encrypted, and opens with the old passcode.
        let aside = b.home.data_dir.join(r.body["aside"].as_str().unwrap());
        assert_eq!(chat(&b), None);
        let old: Value = js::read_json(&aside.join("old-lock.json")).unwrap();
        let key = crate::secret_box::unwrap_key("first-code", old["salt"].as_str().unwrap(), old["wrapped"].as_str().unwrap()).unwrap();
        assert!(vault::unseal_with(&std::fs::read(aside.join("sessions/main.json")).unwrap(), key.as_ref()).unwrap().contains("hello there"));
        assert!(vault::unseal_with(&std::fs::read(aside.join("bob-memory.md")).unwrap(), key.as_ref()).unwrap().contains("likes tea"));
        // New chats are encrypted with the new key, and the new passcode opens them.
        vault::write_text(&b.cfg(), &b.home.data_dir.join("sessions/main.json"), "[]").unwrap();
        vault::set_key(&b.cfg(), None);
        assert_eq!(people::unlock(&b, "main", "second-code").status, 200);
        assert_eq!(chat(&b).as_deref(), Some("[]"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_code_that_cant_be_sent_says_why_and_may_be_asked_for_again() {
        let (dir, b) = home("down");
        let w = Post { down: true, ..Post::default() };
        change(&b, &json!({ "email": true }), &w, T0);
        assert_eq!(at(&b, &w, "send-code", json!({ "via": "email" }), T0).body["error"], "Couldn't send it: the mail server hung up.");
        assert_eq!(at(&b, &w, "send-code", json!({ "via": "email" }), T0 + 1).body["error"], "Couldn't send it: the mail server hung up.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn someone_else_who_is_in_changes_nothing_and_is_signed_out_by_a_reset() {
        let (dir, b) = home("person");
        let w = Post::default();
        change(&b, &json!({ "email": true }), &w, T0);
        crate::computer_routes::post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "Sam" })));
        let id = b.cfg()["profiles"]["list"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(people::switch(&b, &id, "").status, 200);
        assert_eq!(change(&b, &json!({ "email": false }), &w, T0).body["error"], people::OWNER_ONLY_LOCK);
        assert_eq!(post_spares(&b, &Call::post("/api/spares", json!({ "forget": "x" }))).status, 400);
        at(&b, &w, "send-code", json!({ "via": "email" }), T0);
        let r = at(&b, &w, "code", json!({ "code": w.code(), "next": "second-code", "again": "second-code" }), T0 + 1);
        assert_eq!((r.status, &r.body["view"]["current"]), (200, &json!("main")), "{:?}", r.body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_spare_for_another_device_is_kept_and_given_back_on_a_click() {
        let (dir, b) = home("keeper");
        let cfg = json!({ "share": { "borrow": { "bobs": [{ "name": "Den", "address": "100.64.0.2:7777" }] } } });
        let made = Arc::new(fake::Made { cfg: Mutex::new(cfg), home: vec![] });
        let net = Arc::new(fake::Fake {
            answer: Box::new(|_, _, path, _, body| {
                let v = match path {
                    "/api/lock/spare/pickup" => json!({ "key": "c3BhcmU=", "check": "x" }),
                    "/api/lock/spare/asking" => json!({ "asking": true }),
                    "/api/lock/spare/give" if String::from_utf8_lossy(body).contains("c3BhcmU=") => json!({ "ok": true }),
                    _ => return Ok((400, vec![], br#"{"error":"no"}"#.to_vec())),
                };
                Ok((200, vec![], v.to_string().into_bytes()))
            }),
            trips: Default::default(),
            seen: Mutex::default(),
        });
        let _ = b.mesh.set(Arc::new(mesh_link::Link::new(Box::new(made), Arc::new(net))));
        let post = |v: Value| post_spares(&b, &Call::post("/api/spares", v));
        assert_eq!(post(json!({ "pickup": "100.64.0.9:7777" })).status, 400, "not on the list");
        assert_eq!(post(json!({ "pickup": "100.64.0.2:7777" })).status, 200);
        let v = get_spares(&b, &Call::get("/api/spares")).body;
        assert_eq!((&v["kept"][0]["bob"], &v["kept"][0]["asking"], &v["bobs"][0]["name"]), (&json!("Den"), &json!(true), &json!("Den")));
        assert!(!v.to_string().contains("c3BhcmU="), "the page never gets the key");
        let id = v["kept"][0]["id"].clone();
        assert_eq!(post(json!({ "letReset": id })).body["bob"], "Den");
        assert_eq!(post(json!({ "forget": id })).status, 200);
        assert_eq!(get_spares(&b, &Call::get("/api/spares")).body["kept"], json!([]));
        let far = Call { local: false, ..Call::post("/api/spares", json!({ "forget": id })) };
        assert_eq!(post_spares(&b, &far).status, 403);
        assert_eq!(post_spare_pickup(&b, &Call::post("/api/lock/spare/pickup", json!({}))).status, 403, "never this computer's own window");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
