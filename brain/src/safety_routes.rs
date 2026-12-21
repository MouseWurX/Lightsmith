// The safety pages' writes, group "safety-writes" (a cut-over group: Node holds the lock's key and windows, the locked
// box and the settings in its memory, so these answer only once Node no longer runs). safety.rs has the reads.
//
//   POST /api/quarantine/settings { on }   quarantine-routes.js: "Let the reviewer quarantine" (off by default)
//   POST /api/quarantine/release           let the assistant act again (its work and the logbook were never touched)
//   POST /api/lock { enabled, idleMinutes, encrypt, passcode, newPasscode, current }   lock.js Lock.change
//   POST /api/lock/now                     lock every window now
//   GET|POST /api/secrets                  secret-settings.js: Locked secrets' view, and keys added or removed
//   POST /api/private-web                  private-web-routes.js: the switches and the route
//
// The door itself (the lock page, POST /unlock, the cookie each window carries) is the shell's at the switch-over: it
// asks `DoorLock` here (allowed, unlock, grant), which holds Node's lock.js state, and the passcode's key goes to
// vault.rs as Node's setKey does.
//
// Not ported here, with why (docs/handoffs/rust-safety.md): the passcode reset and spare keys (/api/lock/reset,
// /api/spares, /api/lock/spare/*: they go over Bob-Net and send codes by e-mail or Discord), phone access
// (/api/phone-access*: Lightsmith's core answers this computer only, so there is no door for a phone yet), switching
// Locked secrets on or off and starting a new box (the box is Node's until the cut-over).

use crate::js;
use crate::{vault, Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

fn not_here(msg: &str) -> Reply {
    Reply::err(403, msg)
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn save_settings(b: &Brain, patch: &Value) -> Result<(), String> {
    crate::config::Settings::open(&b.home, &b.machine).save(patch).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- Quarantine

/// POST /api/quarantine/settings: the switch, then the page's view.
pub fn post_quarantine_settings(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Quarantine can only be changed on this computer itself.");
    }
    let on = body(c).get("on") == Some(&Value::Bool(true));
    if let Err(e) = save_settings(b, &json!({ "quarantine": { "on": on } })) {
        return Reply::err(500, &e);
    }
    crate::logbook::log(&b.cfg(), "quarantine", &format!("\"Let the reviewer quarantine\" switched {}", if on { "on" } else { "off" }));
    crate::safety::get_quarantine(b, c)
}

/// POST /api/quarantine/release: 200 with the name released, or 404 when nobody was in quarantine.
pub fn post_quarantine_release(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Quarantine can only be changed on this computer itself.");
    }
    let cfg = b.cfg();
    let was = crate::agent::quarantine::release(&cfg, &b.home.data_dir, js::now_ms() as i64);
    if was.is_some() {
        b.desk().broadcast(json!({ "type": "quarantine", "active": null }));
    }
    let view = crate::safety::get_quarantine(b, c);
    let mut out = json!({ "released": was.as_ref().map(|w| w["name"].clone()).unwrap_or(Value::Null) });
    for (k, v) in view.body.as_object().cloned().unwrap_or_default() {
        out[k] = v;
    }
    Reply::json(if was.is_some() { 200 } else { 404 }, out)
}

/// Any other /api/quarantine/... : not found (quarantine-routes.js).
pub fn quarantine_other(_b: &Brain, c: &Call) -> Reply {
    if c.method == "POST" && !c.local {
        return not_here("Quarantine can only be changed on this computer itself.");
    }
    Reply::err(404, "not found")
}

// ---------------------------------------------------------------- the passcode lock (lock.js)

/// lock.js MIN_LEN and MAX_IDLE.
pub const MIN_LEN: usize = 4;
pub const MAX_IDLE: i64 = 24 * 60;

/// Who is let in (lock.js Lock): a random token per window that typed the passcode, with when it was last used, and
/// the wrong tries of the last minute. Held in memory only, one per home, so a restart always asks again.
#[derive(Default)]
pub struct DoorLock {
    tokens: HashMap<String, i64>,
    tries: Vec<i64>,
}

fn doors() -> &'static Mutex<HashMap<PathBuf, DoorLock>> {
    static D: std::sync::OnceLock<Mutex<HashMap<PathBuf, DoorLock>>> = std::sync::OnceLock::new();
    D.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The door's state for this home, to read or change.
pub fn with_door<T>(b: &Brain, f: impl FnOnce(&mut DoorLock) -> T) -> T {
    let mut all = doors().lock().unwrap();
    f(all.entry(b.home.data_dir.clone()).or_default())
}

/// lock.js idleMinutes.
fn idle_minutes(cfg: &Value) -> i64 {
    let n = js::round(js::number(js::at(cfg, &["lock", "idleMinutes"])));
    if n.is_finite() && n > 0.0 {
        (n as i64).min(MAX_IDLE)
    } else {
        0
    }
}

impl DoorLock {
    pub fn windows(&self) -> usize {
        self.tokens.len()
    }

    /// lock.js allowed: the lock is off, or the token is known and hasn't gone idle.
    pub fn allowed(&mut self, cfg: &Value, token: &str, now: i64) -> bool {
        if !crate::safety::lock_on(cfg) {
            return true;
        }
        let Some(at) = self.tokens.get(token).copied() else { return false };
        let idle = idle_minutes(cfg);
        if idle > 0 && now - at > idle * 60_000 {
            self.tokens.remove(token);
            return false;
        }
        true
    }

    /// lock.js touch.
    pub fn touch(&mut self, token: &str, now: i64) {
        if let Some(t) = self.tokens.get_mut(token) {
            *t = now;
        }
    }

    /// lock.js tryCode: five wrong tries a minute at most. Ok(key), or Err((words, status)).
    pub fn try_code(&mut self, cfg: &Value, code: &str, now: i64) -> Result<[u8; 32], (String, u16)> {
        self.tries.retain(|t| now - t <= 60_000);
        if self.tries.len() >= 5 {
            return Err(("Too many tries. Wait a minute.".into(), 429));
        }
        self.tries.push(now);
        match vault::unwrap(cfg, code) {
            Some(k) => {
                self.tries.clear();
                Ok(k)
            }
            None => Err(("That passcode isn't right.".into(), 401)),
        }
    }

    /// lock.js unlock: the key held (vault.rs) and a token for the window.
    pub fn unlock(&mut self, cfg: &Value, code: &str, now: i64) -> Result<String, (String, u16)> {
        let key = self.try_code(cfg, code, now)?;
        vault::set_key(cfg, Some(key));
        Ok(self.grant(now))
    }

    /// lock.js grant.
    pub fn grant(&mut self, now: i64) -> String {
        let token: String = vault::random_bytes(24).iter().map(|b| format!("{b:02x}")).collect();
        self.tokens.insert(token.clone(), now);
        token
    }

    /// lock.js lockNow.
    pub fn lock_now(&mut self) {
        self.tokens.clear();
    }
}

/// lock.js cookie.
pub fn cookie(token: &str) -> String {
    format!("bob_lock={token}; HttpOnly; SameSite=Strict; Path=/")
}

/// lock.js lockView, with how many windows are in.
fn lock_view(b: &Brain, cfg: &Value) -> Value {
    let here = with_door(b, |d| d.windows());
    json!({
        "enabled": crate::safety::lock_on(cfg),
        "passcodeSet": js::truthy(js::at(cfg, &["lock", "wrapped"])),
        "idleMinutes": idle_minutes(cfg),
        "encrypt": vault::vault_on(cfg),
        "open": vault::has_key(cfg),
        "minLength": MIN_LEN,
        "here": here,
    })
}

/// lock.js saveLock: config.json's `lock`, merged, written whole (an unreadable config.json stops the save).
fn save_lock(b: &Brain, patch: &serde_json::Map<String, Value>) -> Result<(), String> {
    let f = &b.home.config_file;
    let text = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if !raw.is_object() {
        return Err("config.json isn't an object".into());
    }
    let mut lock = raw.get("lock").and_then(Value::as_object).cloned().unwrap_or_default();
    for (k, v) in patch {
        lock.insert(k.clone(), v.clone());
    }
    raw["lock"] = Value::Object(lock);
    crate::saving::save_json(f, &raw, 2).map_err(|e| e.to_string())
}

/// lock.js Lock.change: Ok((view, changed)) or Err(words).
fn change(b: &Brain, body: &Value, now: i64) -> Result<(Value, usize), String> {
    let cfg = b.cfg();
    let cur = cfg.get("lock").cloned().unwrap_or(json!({}));
    let mut out = serde_json::Map::new();
    if let Some(v) = body.get("idleMinutes") {
        let n = js::round(js::number(Some(v)));
        if !n.is_finite() || n < 0.0 || n > MAX_IDLE as f64 {
            return Err(format!("Pick 0 to {MAX_IDLE} minutes."));
        }
        out.insert("idleMinutes".into(), json!(n as i64));
    }
    if body.get("newPasscode").is_some() {
        let code = js::string_or_empty(body.get("newPasscode").filter(|v| js::truthy(Some(v))));
        let len = js::len16(&code);
        if len < MIN_LEN {
            return Err(format!("The passcode needs at least {MIN_LEN} characters."));
        }
        if len > 200 {
            return Err("That passcode is too long.".into());
        }
        let data_key: [u8; 32] = if js::truthy(cur.get("wrapped")) {
            let current = js::string_or_empty(body.get("current").filter(|v| js::truthy(Some(v))));
            vault::unwrap(&cfg, &current).ok_or("Type the passcode you have now first.")?
        } else {
            vault::random_bytes(32).try_into().unwrap()
        };
        if crate::chat_export::needs_nfc(&code) {
            return Err("A passcode with combining marks can't be used yet. Pick one without them.".into());
        }
        let (salt, wrapped) = vault::wrap(&code, &data_key);
        out.insert("salt".into(), json!(salt));
        out.insert("wrapped".into(), json!(wrapped));
        vault::set_key(&cfg, Some(data_key));
    }
    let has_code = out.contains_key("wrapped") || js::truthy(cur.get("wrapped"));
    let enabled = match body.get("enabled") {
        Some(v) => v == &Value::Bool(true),
        None => cur.get("enabled") == Some(&Value::Bool(true)),
    };
    let was_encrypt = cur.get("encrypt") == Some(&Value::Bool(true));
    let mut encrypt = match body.get("encrypt") {
        Some(v) => v == &Value::Bool(true),
        None => was_encrypt,
    };
    if crate::safety::lock_on(&cfg) && !enabled {
        // Turning it off: the passcode that turned it on, nothing else.
        let code = js::string_or_empty(body.get("passcode").filter(|v| js::truthy(Some(v))));
        if code.is_empty() {
            return Err("Type your passcode to turn the lock off.".into());
        }
        match with_door(b, |d| d.try_code(&cfg, &code, now)) {
            Ok(k) => vault::set_key(&cfg, Some(k)),
            Err((_, 401)) => return Err("That passcode isn't right. The lock stays on.".into()),
            Err((w, _)) => return Err(w),
        }
        encrypt = false;
    }
    if enabled && !has_code {
        return Err("Make a passcode first.".into());
    }
    if !enabled && was_encrypt && encrypt {
        return Err("Turn off Lock my chats and memory first, so they're put back to plain files.".into());
    }
    if encrypt && !enabled {
        return Err("Turn on Ask for a passcode first: the passcode is what opens your locked chats.".into());
    }
    if encrypt != was_encrypt && !vault::has_key(&cfg) {
        return Err("Type the passcode again (lock the app and open it) before changing this.".into());
    }
    out.insert("enabled".into(), json!(enabled));
    out.insert("encrypt".into(), json!(encrypt));
    let turning = encrypt != was_encrypt;
    let new_code = out.contains_key("wrapped");
    save_lock(b, &out)?;
    let after = b.cfg();
    vault::note(&after);
    let mut changed = 0;
    if turning {
        match vault::convert_all(&after, encrypt) {
            Ok(n) => changed = n,
            Err(e) => {
                let mut back = serde_json::Map::new();
                back.insert("encrypt".into(), json!(was_encrypt));
                back.insert("enabled".into(), json!(cur.get("enabled") == Some(&Value::Bool(true))));
                let _ = save_lock(b, &back);
                vault::note(&b.cfg());
                return Err(format!("Couldn't {} every file ({e}). Nothing was switched.", if encrypt { "lock" } else { "unlock" }));
            }
        }
    }
    if !enabled {
        with_door(b, |d| d.lock_now());
    }
    let idle = idle_minutes(&after);
    let files = if turning { format!(" ({changed} file{} {})", if changed == 1 { "" } else { "s" }, if encrypt { "locked" } else { "unlocked" }) } else { String::new() };
    crate::logbook::log(&after, "settings", &format!("passcode lock: {}{}{}{}{files}", if enabled { "on" } else { "off" }, if idle > 0 { format!(", again after {idle} min") } else { String::new() }, if encrypt { ", chats and memory locked" } else { "" }, if new_code { ", new passcode" } else { "" }));
    Ok((lock_view(b, &after), changed))
}

/// POST /api/lock: the change, then the view with how many files changed. The window that switched the lock on stays
/// in (a token in its cookie).
pub fn post_lock(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("The passcode lock can only be changed on this computer itself.");
    }
    let was_on = crate::safety::lock_on(&b.cfg());
    let now = js::now_ms() as i64;
    match change(b, &body(c), now) {
        Err(e) => Reply::err(400, &e),
        Ok((mut view, changed)) => {
            view["changed"] = json!(changed);
            let reply = Reply::ok(view);
            if !was_on && crate::safety::lock_on(&b.cfg()) {
                let token = with_door(b, |d| d.grant(now));
                return reply.header("set-cookie", &cookie(&token));
            }
            reply
        }
    }
}

/// POST /api/lock/now: every window is locked out (the passcode opens them again).
pub fn post_lock_now(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !c.local || !crate::safety::lock_on(&cfg) {
        return Reply::err(400, "The passcode lock is off.");
    }
    with_door(b, |d| d.lock_now());
    crate::logbook::log(&cfg, "settings", "passcode lock: locked now (your click)");
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- Locked secrets (secret-settings.js)

/// secret-box.js keepers' labels.
fn box_label(how: &str) -> String {
    match how {
        "dpapi" => "Windows (DPAPI, this Windows account only)".into(),
        "keychain" => "the Mac Keychain".into(),
        "libsecret" => "the Linux key keeper (Secret Service)".into(),
        "file" => "a key file only your account can read".into(),
        "none" => "no key keeper".into(),
        other => other.into(),
    }
}

/// secretsView: the switch, the box, the names of the keys saved (never a key).
fn secrets_view(b: &Brain) -> Value {
    let cfg = b.cfg();
    let bx = b.locked_box();
    json!({
        "on": cfg.get("lockSecrets") != Some(&Value::Bool(false)),
        "ready": bx.ready(),
        "stuck": bx.stuck,
        "how": bx.how,
        "label": box_label(&bx.how),
        "keys": crate::secret_box::key_names(&b.home.data_dir),
        "platform": b.machine.platform,
    })
}

pub fn get_secrets(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Locked secrets can only be changed on this computer itself.");
    }
    Reply::ok(secrets_view(b))
}

/// secret-box.js saveKey for the owner: keys.json written whole, each value locked while Locked secrets is on (a
/// plain value isn't written while the box is stuck).
fn save_key(b: &Brain, name: &str, value: &str) -> Result<(), String> {
    let cfg = b.cfg();
    let mut all = crate::secret_box::load_keys(&b.home.data_dir);
    let v = js::trim(value).to_string();
    if v.is_empty() {
        all.remove(name);
    } else {
        all.insert(name.into(), json!(v));
    }
    let lock = cfg.get("lockSecrets") != Some(&Value::Bool(false));
    let bx = b.locked_box();
    if lock {
        for (_, x) in all.iter_mut() {
            if let Value::String(s) = x {
                if s.is_empty() || crate::secret_box::is_locked(s) {
                    continue;
                }
                if !bx.ready() {
                    return Err(format!("The locked box is stuck ({}), so a key can't be saved plainly. Start a new locked box first.", box_label(&bx.how)));
                }
                let iv: [u8; 12] = vault::random_bytes(12).try_into().unwrap();
                *s = bx.seal_with_iv(s, iv).unwrap_or_default();
            }
        }
    }
    let f = b.home.data_dir.join("keys.json");
    crate::saving::save_json(&f, &Value::Object(all), 1).map_err(|e| e.to_string())
}

/// POST /api/secrets { addKey: { name, value } } | { removeKey: name }. Switching the box on or off and starting a new
/// box stay with Node for now (see the top of this file).
pub fn post_secrets(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Locked secrets can only be changed on this computer itself.");
    }
    let body = body(c);
    let fail = |e: &str| {
        let mut v = secrets_view(b);
        v["error"] = json!(e);
        Reply::json(400, v)
    };
    if body.get("on").is_some() || body.get("freshBox") == Some(&Value::Bool(true)) {
        return fail("Switching Locked secrets on or off, and starting a new locked box, aren't available in this version yet. Nothing changed.");
    }
    let cfg = b.cfg();
    if let Some(add) = body.get("addKey").filter(|v| js::truthy(Some(v))) {
        let name = js::trim(&js::string_or_empty(add.get("name").filter(|v| js::truthy(Some(v))))).to_uppercase();
        let value = js::trim(&js::string_or_empty(add.get("value").filter(|v| js::truthy(Some(v))))).to_string();
        if !crate::secret_box::key_name_ok(&name) {
            return fail("A key name is capital letters, digits and _, like HF_TOKEN or OPENROUTER_API_KEY.");
        }
        if value.is_empty() || js::len16(&value) > 4000 {
            return fail("Paste the key itself.");
        }
        if let Err(e) = save_key(b, &name, &value) {
            return fail(&e);
        }
        crate::logbook::log(&cfg, "settings", &format!("locked secrets: saved the key {name}"));
    }
    if let Some(name) = body.get("removeKey").filter(|v| js::truthy(Some(v))) {
        let name = js::trim(&js::string(Some(name))).to_string();
        if crate::secret_box::key_names(&b.home.data_dir).contains(&name) {
            if let Err(e) = save_key(b, &name, "") {
                return fail(&e);
            }
            crate::logbook::log(&cfg, "settings", &format!("locked secrets: removed the key {name}"));
        }
    }
    Reply::ok(secrets_view(b))
}

// ---------------------------------------------------------------- Private web (private-web-routes.js)

/// private-web.js routeName: its kind only, never the address.
fn route_name(route: &str) -> &'static str {
    if route.is_empty() {
        "none"
    } else if route.len() >= 5 && route[..5].eq_ignore_ascii_case("socks") {
        "a SOCKS route (like Tor)"
    } else {
        "an HTTP proxy"
    }
}

/// POST /api/private-web: { on } { otherSources } { humanCheck } { route } { test }. The route address never goes in
/// the log.
pub fn post_private_web(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Private web is set on this computer itself.");
    }
    let body = body(c);
    let cfg = b.cfg();
    let mut next = crate::config::clean_private_web(cfg.get("privateWeb"));
    for k in ["on", "otherSources", "humanCheck"] {
        if let Some(Value::Bool(v)) = body.get(k) {
            next[k] = json!(v);
        }
    }
    if let Some(Value::String(r)) = body.get("route") {
        let r = js::trim(r);
        if !r.is_empty() && !crate::config::route_ok(r) {
            return Reply::err(400, "That isn't an address that can be used. Like socks5://127.0.0.1:9050 (Tor) or http://127.0.0.1:8080.");
        }
        next["route"] = json!(r);
    }
    let clean = crate::config::clean_private_web(Some(&next));
    if let Err(e) = save_settings(b, &json!({ "privateWeb": clean })) {
        return Reply::err(500, &e);
    }
    if let Some(Value::Bool(v)) = body.get("on") {
        crate::logbook::log(&cfg, "settings", &format!("Private web {}", if *v { "on" } else { "off" }));
    }
    if let Some(Value::Bool(v)) = body.get("humanCheck") {
        crate::logbook::log(&cfg, "settings", &format!("Let me finish robot checks {}", if *v { "on" } else { "off" }));
    }
    if body.get("route").is_some_and(Value::is_string) {
        crate::logbook::log(&cfg, "settings", &format!("Private web route: {}", route_name(clean["route"].as_str().unwrap_or(""))));
    }
    let view = crate::safety::get_private_web(b, c);
    if body.get("test") == Some(&Value::Bool(true)) {
        // testRoute: the web tools here don't go through a proxy yet (house.rs), so the test says so plainly.
        let says = if clean["route"].as_str().unwrap_or("").is_empty() {
            "Put a route in the box first, like socks5://127.0.0.1:9050 for Tor."
        } else {
            "Web requests through a proxy are not supported yet, so the route wasn't tested."
        };
        crate::logbook::log(&cfg, "settings", "Private web route tested: did not work");
        let mut v = view.body;
        v["test"] = json!({ "ok": false, "says": says });
        return Reply::ok(v);
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_wrong_tries_a_minute_then_wait() {
        let (salt, wrapped) = vault::wrap("1234", &[1u8; 32]);
        let cfg = json!({ "dataDir": "/tmp/ls-door-test", "lock": { "enabled": true, "salt": salt, "wrapped": wrapped, "idleMinutes": 1 } });
        let mut d = DoorLock::default();
        for _ in 0..5 {
            assert_eq!(d.try_code(&cfg, "0000", 0).unwrap_err().1, 401);
        }
        assert_eq!(d.try_code(&cfg, "1234", 1).unwrap_err().1, 429);
        let t = d.unlock(&cfg, "1234", 61_000).unwrap();
        assert!(vault::has_key(&cfg));
        assert!(d.allowed(&cfg, &t, 61_000 + 59_000));
        // Idle past a minute: out again.
        assert!(!d.allowed(&cfg, &t, 61_000 + 59_000 + 61_000));
        assert!(!d.allowed(&cfg, "nope", 0));
        vault::set_key(&cfg, None);
    }
}
