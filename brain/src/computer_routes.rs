// Group "everyday-writes" and "backup-writes": the writes of Settings' everyday helpers and This computer, as Bob's
// src/everyday-routes.js, server.js and checkins.js answer them:
//   POST /api/everyday/spending { remove }       take a line off the spending sheet (sealed with Bob's locked box)
//   POST /api/everyday/seen { dot }              the tray dot: the app shell's own business, answered ok
//   POST /api/everyday/focus { minutes } | { stop }  start or stop the focus timer
//   POST /api/everyday/profiles { add, passcode? } | { remove } | { rename, name } | { codeAsked } | { setCode } |
//        { clearCode }                           people on a shared computer (profiles.js), as the owner
//   POST /api/users/switch { who, code }         Switch user
//   POST /api/checkins { enabled, how, at, hours, own, checks } | { runNow }
//   POST /api/backup { backup }                  the automatic backup's settings
//   POST /api/backup/restart                     start again for a restore
//
// What isn't ported answers a plain 501 that names it, before anything changes:
// - switching to another person (their own folder for chats, memory and keys while they are in), since every read
//   would have to follow them. Rust answers only while no people are set up (Brain::may_answer), so the owner is the
//   one in;
// - running a check-in now (its checks and the small brain);
// - picking a folder or file in the window (backup browse, save, pick with no file), and making, reading or restoring
//   a backup zip (backup.js makeBackup, readBackup, stageRestore).
// The focus timer counts here; holding check-ins and reminders back while it runs, and its summary in the chat, are
// the chat desk's, not wired yet.

use crate::config::Settings;
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

fn data(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir")))
}

fn body(c: &Call) -> Value {
    match &c.body {
        Some(v @ Value::Object(_)) => v.clone(),
        _ => json!({}),
    }
}

fn not_ported(what: &str) -> Reply {
    Reply::err(501, &format!("not ported yet: {what}"))
}

fn everyday_not_here() -> Reply {
    Reply::err(403, "Everyday helpers only open on this replicant matrix itself.")
}

fn log(cfg: &Value, kind: &str, text: &str) {
    crate::logbook::log(cfg, kind, text);
}

fn random_hex(n: usize) -> String {
    crate::agent::live::random_bytes(n).iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------- the spending sheet (receipts.js)

/// POST /api/everyday/spending { remove }: removeRow, then saveSheet sealed with Bob's locked box.
pub fn post_spending(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    let cfg = b.cfg();
    let id = js::string_or_empty(body(c).get("remove").filter(|v| truthy(Some(v))));
    let rows = match crate::everyday::load_sheet(b, &cfg) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let left: Vec<Value> = rows.iter().filter(|r| r.get("id").and_then(Value::as_str) != Some(id.as_str())).cloned().collect();
    if left.len() == rows.len() {
        return Reply::err(400, "That line isn't on the sheet.");
    }
    if let Err(e) = save_sheet(b, &cfg, &left) {
        return Reply::err(500, &e);
    }
    log(&cfg, "settings", "spending sheet: a line taken off (your click)");
    Reply::ok(json!({ "count": left.len() }))
}

/// receipts.js saveSheet: the newest 5000 lines, never kept plain.
fn save_sheet(b: &Brain, cfg: &Value, rows: &[Value]) -> Result<(), String> {
    let bx = b.locked_box();
    if !bx.ready() {
        return Err("Bob's locked box isn't open, so the sheet wasn't saved (it's never kept plain).".into());
    }
    let list: Vec<Value> = rows.iter().take(5000).cloned().collect();
    let iv: [u8; 12] = crate::agent::live::random_bytes(12).try_into().unwrap();
    let sealed = bx.seal_with_iv(&crate::saving::compact(&json!(list)), iv).ok_or("Bob's locked box isn't open, so the sheet wasn't saved (it's never kept plain).")?;
    let file = data(cfg).join("spending.json");
    let part = data(cfg).join("spending.json.part");
    std::fs::create_dir_all(data(cfg)).map_err(|e| e.to_string())?;
    std::fs::write(&part, crate::saving::compact(&json!({ "format": 1, "sheet": sealed }))).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &file).map_err(|e| e.to_string())
}

/// POST /api/everyday/seen { dot }: the window says whether something came in while nobody looked. The tray dot is
/// the app shell's.
pub fn post_seen(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- the focus timer (everyday.js Focus)

const MAX_FOCUS: f64 = 240.0;

#[derive(Clone)]
struct FocusRun {
    minutes: i64,
    until: f64,
}

fn focus_runs() -> &'static Mutex<HashMap<PathBuf, FocusRun>> {
    static F: std::sync::OnceLock<Mutex<HashMap<PathBuf, FocusRun>>> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

/// Focus.view at `now`. A timer whose time is up ends when it is next looked at (Node's tick every few seconds).
pub fn focus_view(cfg: &Value, now: f64) -> Value {
    let mut all = focus_runs().lock().unwrap();
    let key = data(cfg);
    if all.get(&key).is_some_and(|r| now >= r.until) {
        all.remove(&key);
    }
    match all.get(&key) {
        None => json!({ "on": false }),
        Some(r) => json!({ "on": true, "minutes": r.minutes, "until": js::iso_time(r.until), "leftSeconds": js::num(((r.until - now) / 1000.0).round().max(0.0)), "held": 0 }),
    }
}

/// POST /api/everyday/focus { minutes } | { stop: true }.
pub fn post_focus(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    let cfg = b.cfg();
    let body = body(c);
    let now = js::now_ms();
    if body.get("stop") == Some(&Value::Bool(true)) {
        focus_runs().lock().unwrap().remove(&data(&cfg));
        log(&cfg, "settings", "focus timer: stopped early (your click)");
        return Reply::ok(focus_view(&cfg, now));
    }
    if cfg.get("focusTimer") != Some(&Value::Bool(true)) {
        return Reply::err(400, "The focus timer is off. It's in Settings, 🗓 Everyday helpers.");
    }
    let m = js::round(js::number(body.get("minutes")));
    if !m.is_finite() || !(1.0..=MAX_FOCUS).contains(&m) {
        return Reply::err(400, &format!("Pick 1 to {MAX_FOCUS} minutes."));
    }
    focus_runs().lock().unwrap().insert(data(&cfg), FocusRun { minutes: m as i64, until: now + m * 60000.0 });
    log(&cfg, "settings", &format!("focus timer: {m} minutes (your click)"));
    Reply::ok(focus_view(&cfg, now))
}

// ---------------------------------------------------------------- people (profiles.js), as the owner

const MAX_PROFILES: usize = 8;
const MIN_LEN: usize = 4;

/// listOf: the people saved in config.json, only well-formed ones.
fn list_of(cfg: &Value) -> Vec<Value> {
    match js::at(cfg, &["profiles", "list"]) {
        Some(Value::Array(a)) => a
            .iter()
            .filter(|p| {
                let id_ok = p.get("id").and_then(Value::as_str).is_some_and(|i| i.len() == 12 && i.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
                id_ok && p.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty())
            })
            .cloned()
            .collect(),
        _ => vec![],
    }
}

fn keyed(p: &Value) -> bool {
    truthy(p.get("wrapped")) && truthy(p.get("salt"))
}

/// cleanName: letters, numbers, spaces and ' . - only, one space between words, 30 at most.
fn clean_name(v: Option<&Value>) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let kept: String = s.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '\'' | '.' | '-')).collect();
    js::slice(js::trim(&js::squash_space(&kept)), 30)
}

/// Profiles.view with the owner in (Rust never has anyone else in).
pub fn profiles_view(cfg: &Value) -> Value {
    let owner = js::slice(&js::string_or_empty(cfg.get("userName")), 30);
    let lock = crate::safety::lock_on(cfg);
    let list: Vec<Value> = list_of(cfg).iter().map(|p| json!({ "id": p["id"], "name": p["name"], "passcode": keyed(p) })).collect();
    json!({
        "on": cfg.get("profilesOn") == Some(&Value::Bool(true)),
        "ownerName": if owner.is_empty() { "Owner".to_string() } else { owner },
        "lockOn": lock,
        "ownerLocked": lock && js::at(cfg, &["lock", "encrypt"]) == Some(&Value::Bool(true)),
        "list": list,
        "current": "main",
        "currentPasscode": false,
        "currentCodeAsked": false,
        "currentName": "",
        "guest": false,
        "max": MAX_PROFILES,
        "minLength": MIN_LEN,
    })
}

/// lock.js wrapKey: the data key locked with scrypt(passcode, salt). (salt, wrapped), both base64.
pub fn wrap_key(code: &str, key: &[u8; 32], salt: &[u8], iv: &[u8; 12]) -> (String, String) {
    use unicode_normalization::UnicodeNormalization;
    let code: String = code.nfc().collect();
    let kek: [u8; 32] = crate::crypto::scrypt(code.as_bytes(), salt, 1 << 14, 8, 1, 32).try_into().unwrap();
    let (ct, tag) = crate::crypto::gcm_seal(&kek, iv, &[], key);
    let mut all = iv.to_vec();
    all.extend_from_slice(&tag);
    all.extend_from_slice(&ct);
    (crate::refs::base64(salt), crate::refs::base64(&all))
}

/// Profiles #badCode: "" when the passcode may be used. Err for a passcode Rust can't compare (combining marks).
fn bad_code(cfg: &Value, c: &str) -> Result<String, String> {
    let n = js::len16(c);
    if n < MIN_LEN {
        return Ok(format!("A passcode needs at least {MIN_LEN} characters."));
    }
    if n > 200 {
        return Ok("That passcode is too long.".into());
    }
    let opens = |p: &Value| crate::secret_box::unwrap_key(c, &js::string_or_empty(p.get("salt")), &js::string_or_empty(p.get("wrapped"))).map(|k| k.is_some());
    if let Some(lock) = cfg.get("lock").filter(|l| truthy(l.get("wrapped"))) {
        if opens(lock)? {
            return Ok("Pick a passcode that isn't the owner's.".into());
        }
    }
    for p in list_of(cfg).iter().filter(|p| keyed(p)) {
        if opens(p)? {
            return Ok("Someone else has that passcode. Pick another.".into());
        }
    }
    Ok(String::new())
}

/// saveList: config.json's own profiles list (never settings.json). An unreadable config.json stops the save.
fn save_list(cfg: &Value, list: Vec<Value>) -> Result<(), String> {
    let file = PathBuf::from(js::string_or_empty(get(cfg, "configFile")));
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if !raw.is_object() {
        return Err("config.json isn't an object".into());
    }
    raw["profiles"] = json!({ "list": list });
    let tmp = PathBuf::from(format!("{}.tmp", file.to_string_lossy()));
    std::fs::write(&tmp, crate::saving::spaced(&raw, 2)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
}

fn profile_dir(cfg: &Value, id: &str) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "innDir"))).join("profiles").join(id)
}

/// Err(answer) for each refusal; Ok(()) once saved.
fn add_person(b: &Brain, cfg: &Value, name: Option<&Value>, code: Option<&Value>) -> Result<(), Reply> {
    let bad = |m: &str| Err(Reply::err(400, m));
    let n = clean_name(name);
    if n.is_empty() {
        return bad("Give the person a name.");
    }
    let list = list_of(cfg);
    if list.len() >= MAX_PROFILES {
        return bad(&format!("{MAX_PROFILES} people at most."));
    }
    if list.iter().any(|p| js::string_or_empty(p.get("name")).to_lowercase() == n.to_lowercase()) {
        return bad("There's already someone with that name.");
    }
    let c = match code {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    if !c.is_empty() {
        match bad_code(cfg, &c) {
            Err(e) => return Err(Reply::err(501, &e)),
            Ok(why) if !why.is_empty() => return bad(&why),
            Ok(_) => {}
        }
    }
    let id = random_hex(6);
    let mut p = json!({ "id": id, "name": n });
    if !c.is_empty() {
        let key: [u8; 32] = crate::agent::live::random_bytes(32).try_into().unwrap();
        let iv: [u8; 12] = crate::agent::live::random_bytes(12).try_into().unwrap();
        let (salt, wrapped) = wrap_key(&c, &key, &crate::agent::live::random_bytes(16), &iv);
        p["salt"] = json!(salt);
        p["wrapped"] = json!(wrapped);
    }
    std::fs::create_dir_all(profile_dir(cfg, &id).join("sessions")).map_err(|e| Reply::err(500, &e.to_string()))?;
    let mut all = list;
    all.push(p);
    save_list(cfg, all).map_err(|e| Reply::err(500, &e))?;
    log(cfg, "settings", &format!("users: added {n}{}", if c.is_empty() { ", no passcode" } else { ", with a passcode" }));
    let _ = b;
    Ok(())
}

fn rename_person(cfg: &Value, id: &str, name: Option<&Value>) -> Result<(), Reply> {
    let bad = |m: &str| Err(Reply::err(400, m));
    let list = list_of(cfg);
    let Some(p) = list.iter().find(|x| x["id"] == id) else { return bad("That person isn't on the list.") };
    let n = clean_name(name);
    if n.is_empty() {
        return bad("Give the person a name.");
    }
    if list.iter().any(|x| x["id"] != id && js::string_or_empty(x.get("name")).to_lowercase() == n.to_lowercase()) {
        return bad("There's already someone with that name.");
    }
    let old = js::string_or_empty(p.get("name"));
    let next: Vec<Value> = list
        .iter()
        .map(|x| {
            let mut x = x.clone();
            if x["id"] == id {
                x["name"] = json!(n);
            }
            x
        })
        .collect();
    save_list(cfg, next).map_err(|e| Reply::err(500, &e))?;
    log(cfg, "settings", &format!("users: renamed {old} to {n}"));
    Ok(())
}

fn remove_person(cfg: &Value, id: &str) -> Result<(), Reply> {
    let list = list_of(cfg);
    let Some(p) = list.iter().find(|x| x["id"] == id) else { return Err(Reply::err(400, "That person isn't on the list.")) };
    // user-email.js forgetUserEmail: their e-mail password, when one is saved, is a write to the key store.
    let email_key = format!("BOB_EMAIL_PASSWORD_{}", id.to_uppercase());
    if crate::secret_box::key_names(&data(cfg)).contains(&email_key) {
        return Err(not_ported("removing a person who saved an e-mail password (the key store's write)"));
    }
    let dir = profile_dir(cfg, id);
    if dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            return Err(Reply::err(400, &format!("Couldn't delete their folder ({e}).")));
        }
    }
    save_list(cfg, list.iter().filter(|x| x["id"] != id).cloned().collect()).map_err(|e| Reply::err(500, &e))?;
    log(cfg, "settings", &format!("users: removed {} and their chats and memory", js::string_or_empty(p.get("name"))));
    Ok(())
}

/// POST /api/everyday/profiles.
pub fn post_profiles(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return everyday_not_here();
    }
    let cfg = b.cfg();
    let body = body(c);
    let s = |k: &str| body.get(k).and_then(Value::as_str);
    let r = if s("add").is_some() {
        add_person(b, &cfg, body.get("add"), body.get("passcode"))
    } else if let Some(id) = s("remove") {
        remove_person(&cfg, id)
    } else if let Some(id) = s("rename") {
        rename_person(&cfg, id, body.get("name"))
    } else if body.get("codeAsked") == Some(&Value::Bool(true)) {
        Err(Reply::err(400, "Only a person who is in can answer that."))
    } else if s("setCode").is_some() {
        Err(Reply::err(400, "Only a user sets their own passcode here. The owner's is 🔒 Passcode lock."))
    } else if s("clearCode").is_some() {
        Err(Reply::err(400, "There's no passcode to take off."))
    } else {
        Err(Reply::err(400, "Nothing to do."))
    };
    match r {
        Err(r) => r,
        Ok(()) => Reply::ok(profiles_view(&b.cfg())),
    }
}

/// POST /api/users/switch { who, code }: the owner is always the one in here.
pub fn post_switch(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Users can only be switched on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    if cfg.get("profilesOn") != Some(&Value::Bool(true)) {
        return Reply::err(400, "Users is off. It's in Settings, 🗓 Everyday helpers.");
    }
    let who = body(c).get("who").and_then(Value::as_str).unwrap_or("").to_string();
    if who == "main" {
        return Reply::ok(json!({ "ok": true, "view": profiles_view(&cfg) }));
    }
    not_ported("switching to another person (their own chats, memory and keys while they are in)")
}

// ---------------------------------------------------------------- check-ins (checkins.js CheckIns.change)

fn checkins_file(cfg: &Value) -> PathBuf {
    data(cfg).join("checkins.json")
}

fn checkins_state(cfg: &Value) -> Map<String, Value> {
    match std::fs::read_to_string(checkins_file(cfg)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

fn save_checkins_state(cfg: &Value, st: &Map<String, Value>) {
    let f = checkins_file(cfg);
    let _ = std::fs::create_dir_all(data(cfg));
    let tmp = data(cfg).join(format!("checkins.json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, crate::saving::spaced(&Value::Object(st.clone()), 2)).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// POST /api/checkins: change the settings (switching on, or a new time, counts from now), or Run now.
pub fn post_checkins(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Check-ins can only be changed on this replicant matrix itself.");
    }
    let body = body(c);
    if truthy(body.get("runNow")) {
        return not_ported("running a check-in now (its checks and the small brain)");
    }
    let cfg = b.cfg();
    let before = crate::everyday::clean_checkins(cfg.get("checkins").filter(|v| truthy(Some(v))).unwrap_or(&json!({})));
    let mut merged = before.as_object().cloned().unwrap_or_default();
    for k in ["enabled", "how", "at", "hours", "own", "checks"] {
        if let Some(v) = body.get(k) {
            merged.insert(k.into(), v.clone());
        }
    }
    let mut checks = before["checks"].as_object().cloned().unwrap_or_default();
    if let Some(Value::Object(p)) = body.get("checks") {
        for (k, v) in p {
            checks.insert(k.clone(), v.clone());
        }
    }
    merged.insert("checks".into(), Value::Object(checks));
    let next = crate::everyday::clean_checkins(&Value::Object(merged));
    let mut s = Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&json!({ "checkins": next })) {
        return Reply::err(409, &e.to_string());
    }
    let cfg = s.cfg.clone();
    let now = js::now_ms();
    let timing = ["enabled", "how", "at", "hours"].iter().any(|k| before[*k] != next[*k]);
    let on = next["enabled"] == true;
    if timing && on {
        let mut st = checkins_state(&cfg);
        st.insert("enabledAt".into(), json!(js::iso_time(now)));
        st.insert("ownWaiting".into(), Value::Null);
        save_checkins_state(&cfg, &st);
    } else if on {
        // view's nextDue: switched on with no start time yet counts from now, once.
        let mut st = checkins_state(&cfg);
        let parsed = |k: &str| st.get(k).filter(|v| truthy(Some(v))).map(|v| crate::everyday::date_parse(&b.machine, &js::string(Some(v)))).filter(|t| t.is_finite() && *t != 0.0);
        if parsed("lastRun").is_none() && parsed("enabledAt").is_none() {
            st.insert("enabledAt".into(), json!(js::iso_time(now)));
            save_checkins_state(&cfg, &st);
        }
    }
    if before["enabled"] != next["enabled"] {
        let says = crate::everyday::checkins_view(&cfg, &b.machine, now)["says"].as_str().unwrap_or("").to_string();
        log(&cfg, "check-in", &if on { format!("check-ins on ({says})") } else { "check-ins off".into() });
    }
    Reply::ok(crate::everyday::checkins_view(&cfg, &b.machine, now))
}

// ---------------------------------------------------------------- backups (backup.js)

fn backup_here(b: &Brain, c: &Call) -> Option<Reply> {
    if !c.local {
        return Some(Reply::err(403, "Backups are made and restored on this replicant matrix itself."));
    }
    // Inside Bob's window Node can start Bob again for a restore (canRestart), which Rust can't tell (app.rs).
    if b.machine.env("BOB_APP_DIR").is_some() {
        return Some(not_ported("Back up and move inside Bob's window (whether it can start Bob again)"));
    }
    None
}

/// backup.js isInsideDir: the same folder or one inside it, letter case ignored.
pub fn is_inside_dir(root: &str, target: &str) -> bool {
    if root.is_empty() || target.is_empty() {
        return false;
    }
    let r = js::ps(&js::resolve(Path::new(root))).to_lowercase();
    let t = js::ps(&js::resolve(Path::new(target))).to_lowercase();
    t == r || t.starts_with(&format!("{r}{}", std::path::MAIN_SEPARATOR))
}

/// POST /api/backup { backup }: the automatic backup's settings.
pub fn post_backup(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = backup_here(b, c) {
        return r;
    }
    let cfg = b.cfg();
    let mut merged = js::spread(cfg.get("backup").filter(|v| truthy(Some(v))));
    for (k, v) in js::spread(body(c).get("backup").filter(|v| truthy(Some(v)))) {
        merged.insert(k, v);
    }
    let next = crate::config::clean_backup(Some(&Value::Object(merged)));
    let folder = js::string_or_empty(next.get("folder"));
    if !folder.is_empty() && is_inside_dir(&js::string_or_empty(cfg.get("innDir")), &folder) {
        return Reply::err(400, "Pick a folder outside Bob's inn folder, so a backup never ends up inside the next one.");
    }
    if next["auto"] == true && folder.is_empty() {
        return Reply::err(400, "Pick a folder for the automatic backups first.");
    }
    let mut s = Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&json!({ "backup": next })) {
        return Reply::ok(json!({ "ok": false, "error": e.to_string() }));
    }
    let said = if next["auto"] == true { format!("on, every {}, keeps {}", js::string(next.get("every")), js::string(next.get("keep"))) } else { "off".into() };
    log(&s.cfg, "settings", &format!("automatic backup: {said} (your click)"));
    crate::app::get_backup(b, c)
}

/// POST /api/backup/restart: Rust can't start Bob again by itself.
pub fn post_backup_restart(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = backup_here(b, c) {
        return r;
    }
    Reply::ok(json!({ "ok": false, "error": "Close Bob and start him again: the restore goes in as he starts." }))
}

/// POST /api/backup/browse, /save, /pick, /now, /restore: the window's pickers and the backup zip.
pub fn post_backup_other(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = backup_here(b, c) {
        return r;
    }
    match c.path.as_str() {
        "/api/backup/browse" | "/api/backup/save" => not_ported("picking a folder for a backup (the window's folder picker) and making the backup zip"),
        "/api/backup/pick" => not_ported("reading a backup zip (backup.js readBackup)"),
        "/api/backup/now" => not_ported("making a backup zip now (backup.js makeBackup)"),
        "/api/backup/restore" => not_ported("restoring a backup (backup.js stageRestore)"),
        _ => Reply::err(404, "not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_letters_and_a_little_punctuation() {
        assert_eq!(clean_name(Some(&json!("  Ann-Marie   O'Neil!! "))), "Ann-Marie O'Neil");
        assert_eq!(clean_name(Some(&json!("Zoë 2"))), "Zoë 2");
        assert_eq!(clean_name(None), "");
        assert_eq!(clean_name(Some(&json!("x".repeat(40)))).len(), 30);
    }

    #[test]
    fn a_wrapped_key_opens_with_its_passcode_only() {
        let key = [7u8; 32];
        let (salt, wrapped) = wrap_key("hunter22", &key, &[1u8; 16], &[2u8; 12]);
        assert_eq!(crate::secret_box::unwrap_key("hunter22", &salt, &wrapped).unwrap(), Some(key));
        assert_eq!(crate::secret_box::unwrap_key("hunter23", &salt, &wrapped).unwrap(), None);
    }

    #[test]
    fn only_well_formed_people_count() {
        let cfg = json!({ "profiles": { "list": [{ "id": "0123456789ab", "name": "Ann" }, { "id": "short", "name": "Bo" }, { "id": "0123456789ac", "name": "" }, null] } });
        assert_eq!(list_of(&cfg).len(), 1);
        assert_eq!(profiles_view(&cfg)["list"], json!([{ "id": "0123456789ab", "name": "Ann", "passcode": false }]));
    }

    #[test]
    fn inside_the_inn_is_refused() {
        assert!(is_inside_dir("/home/a/inn", "/home/a/inn"));
        assert!(is_inside_dir("/home/a/inn", "/home/a/INN/backups"));
        assert!(!is_inside_dir("/home/a/inn", "/home/a/inn2"));
        assert!(!is_inside_dir("", "/x"));
    }

    #[test]
    fn a_focus_timer_ends_when_its_time_is_up() {
        let cfg = json!({ "dataDir": "/nowhere/focus-test" });
        focus_runs().lock().unwrap().insert(data(&cfg), FocusRun { minutes: 1, until: 1000.0 + 60000.0 });
        assert_eq!(focus_view(&cfg, 1000.0)["leftSeconds"], json!(60));
        assert_eq!(focus_view(&cfg, 61000.0), json!({ "on": false }));
    }

    fn brain(name: &str) -> (PathBuf, Brain) {
        let dir = std::env::temp_dir().join(format!("ls-computer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home").join("inn").join("bob")).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"userName":"Pat"}"#).unwrap();
        std::fs::write(dir.join("home/inn/bob/settings.json"), r#"{"profilesOn":true}"#).unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        (dir, Brain::with_machine(home, crate::config::Machine::test()))
    }

    #[test]
    fn people_are_added_renamed_and_removed_by_the_owner() {
        let (dir, b) = brain("people");
        let r = post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "Sam", "passcode": "open-sesame" })));
        assert_eq!(r.status, 200, "{:?}", r.body);
        let p = r.body["list"][0].clone();
        assert_eq!((p["name"].as_str(), p["passcode"].as_bool()), (Some("Sam"), Some(true)));
        let id = p["id"].as_str().unwrap().to_string();
        assert!(dir.join("home/inn/profiles").join(&id).join("sessions").is_dir());
        // Saved in config.json, never settings.json, with the key locked by the passcode.
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
        let saved = &raw["profiles"]["list"][0];
        assert!(crate::secret_box::unwrap_key("open-sesame", saved["salt"].as_str().unwrap(), saved["wrapped"].as_str().unwrap()).unwrap().is_some());
        assert_eq!(post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "sam" }))).body["error"], "There's already someone with that name.");
        assert_eq!(post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "Lee", "passcode": "open-sesame" }))).body["error"], "Someone else has that passcode. Pick another.");
        let r = post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "rename": id, "name": "Sammy" })));
        assert_eq!(r.body["list"][0]["name"], "Sammy");
        assert_eq!(post_switch(&b, &Call::post("/api/users/switch", json!({ "who": id }))).status, 501, "switching people isn't ported");
        assert_eq!(post_switch(&b, &Call::post("/api/users/switch", json!({ "who": "main" }))).body["ok"], true);
        let r = post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "remove": id })));
        assert_eq!(r.body["list"], json!([]));
        assert!(!dir.join("home/inn/profiles").join(&id).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_isnt_ported_says_so_before_changing_anything() {
        let (dir, b) = brain("not-ported");
        for p in ["/api/backup/browse", "/api/backup/save", "/api/backup/pick", "/api/backup/now", "/api/backup/restore"] {
            let r = post_backup_other(&b, &Call::post(p, json!({})));
            assert_eq!(r.status, 501, "{p}");
            assert!(r.body["error"].as_str().unwrap().starts_with("not ported yet: "));
        }
        assert_eq!(post_checkins(&b, &Call::post("/api/checkins", json!({ "runNow": true }))).status, 501);
        let mut far = Call::post("/api/backup", json!({}));
        far.local = false;
        assert_eq!(post_backup(&b, &far).status, 403);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
