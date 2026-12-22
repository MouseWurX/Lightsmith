// People on one computer (Bob's profiles.js, user-email.js and the per-person half of secret-box.js): who is in, and
// everything that follows them while they are.
//
// Each person added in Settings has a folder of their own (inn/profiles/<id>) with their chats, memory, spending
// sheet, topics, coding agents, e-mail account and keys. With a passcode those files are kept scrambled with a key
// only that passcode opens (vault.rs); without one they are kept apart but readable. "Guest" is where Sign out lands:
// an empty person whose folder is wiped when anyone signs in or out, and when the app starts.
//
// Who is in is held in memory only, one per home, so a restart is always the owner (behind the passcode lock when it
// is on). `overlay` lays the person over the settings every `config::load` gives (profileNow, profileKeyed,
// profileDir, sessionsDir, memoryFile and their e-mail account), so whatever reads those follows them. Code that holds
// only the data folder asks `own_dir` or `sessions_dir` here. Keys follow them in secret_box.rs.
//
// Switching is refused while a reply is being written, so an answer never lands in someone else's chats. A job that
// waits belongs to whoever sent it and runs only while they are in (agent/live.rs).

use crate::js::{self, get, truthy};
use crate::secret_box::LockedBox;
use crate::{vault, Brain, Reply};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_PROFILES: usize = 8;
pub const MIN_LEN: usize = 4;
pub const MAIN: &str = "main";
pub const GUEST: &str = "guest";
/// secret-box.js OWNER_KEYS: the chat bots run for the owner whoever is in.
pub const OWNER_KEYS: &[&str] = &["BOB_DISCORD_TOKEN", "BOB_TELEGRAM_TOKEN"];
pub const OWNER_ONLY_BACKUP: &str = "Only the owner backs up or restores. Switch back to the owner first.";
pub const OWNER_ONLY_LOCK: &str = "Only the owner can change the passcode lock. Switch back to the owner first.";
const BUSY: &str = "A reply is still being written. Wait for it or stop it, then switch.";

/// The person who is in (never the owner).
#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub id: String,
    /// They have a passcode, so their files are kept scrambled.
    pub keyed: bool,
    pub dir: PathBuf,
}

fn ins() -> &'static Mutex<HashMap<PathBuf, Who>> {
    static W: std::sync::OnceLock<Mutex<HashMap<PathBuf, Who>>> = std::sync::OnceLock::new();
    W.get_or_init(Default::default)
}

/// The person who is in at this home (its data folder), or None for the owner.
pub fn current(data_dir: &Path) -> Option<Who> {
    ins().lock().unwrap().get(data_dir).cloned()
}

fn data_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir")))
}

/// Where the files of whoever is in are kept: their own folder, or the data folder for the owner.
pub fn own_dir(data_dir: &Path) -> PathBuf {
    current(data_dir).map(|w| w.dir).unwrap_or_else(|| data_dir.to_path_buf())
}

/// The chats of whoever is in.
pub fn sessions_dir(data_dir: &Path) -> PathBuf {
    own_dir(data_dir).join("sessions")
}

/// The same two from settings (`cfg`, which may be a test's own with profileDir set).
pub fn own_dir_of(cfg: &Value) -> PathBuf {
    match get(cfg, "profileDir").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => data_dir(cfg),
    }
}

pub fn sessions_dir_of(cfg: &Value) -> PathBuf {
    own_dir_of(cfg).join("sessions")
}

/// The id of whoever is in, "" for the owner (cfg.profileNow).
pub fn now_id(data_dir: &Path) -> String {
    current(data_dir).map(|w| w.id).unwrap_or_default()
}

/// Whether a name saved with a job is a person's (an id, or guest) rather than the owner's.
pub fn is_person_id(s: &str) -> bool {
    s == GUEST || id_ok(s)
}

fn id_ok(i: &str) -> bool {
    i.len() == 12 && i.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The person laid over the settings, as Profiles.use leaves cfg. Nothing changes while the owner is in.
pub fn overlay(cfg: &mut Value) {
    let Some(w) = current(&data_dir(cfg)) else { return };
    let ps = |p: &Path| json!(js::ps(p));
    cfg["profileNow"] = json!(w.id);
    cfg["profileKeyed"] = json!(w.keyed);
    cfg["profileDir"] = ps(&w.dir);
    cfg["sessionsDir"] = ps(&w.dir.join("sessions"));
    cfg["memoryFile"] = ps(&w.dir.join("bob-memory.md"));
    // user-email.js: the mail tools and the account page use their account, never the owner's.
    let a = clean_account(&load_account(cfg).unwrap_or(json!({})));
    if !cfg.get("moreTools").is_some_and(Value::is_object) {
        cfg["moreTools"] = json!({});
    }
    for (to, from) in [("emailHost", "host"), ("emailPort", "port"), ("emailUser", "user"), ("emailFolder", "folder"), ("emailSendHost", "sendHost"), ("emailSendPort", "sendPort")] {
        cfg["moreTools"][to] = a[from].clone();
    }
}

// ---------------------------------------------------------------- the list (config.json's own, never settings.json)

/// listOf: the people saved in config.json, only well-formed ones.
pub fn list_of(cfg: &Value) -> Vec<Value> {
    match js::at(cfg, &["profiles", "list"]) {
        Some(Value::Array(a)) => a.iter().filter(|p| p.get("id").and_then(Value::as_str).is_some_and(id_ok) && p.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty())).cloned().collect(),
        _ => vec![],
    }
}

pub fn keyed(p: &Value) -> bool {
    truthy(p.get("wrapped")) && truthy(p.get("salt"))
}

pub fn on(cfg: &Value) -> bool {
    cfg.get("profilesOn") == Some(&Value::Bool(true))
}

pub fn profile_dir(cfg: &Value, id: &str) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "innDir"))).join("profiles").join(id)
}

/// The names the lock screen offers. Empty while the switch is off.
pub fn people(cfg: &Value) -> Value {
    if !on(cfg) {
        return json!([]);
    }
    list_of(cfg).iter().map(|p| json!({ "id": p["id"], "name": p["name"], "passcode": keyed(p) })).collect()
}

/// Profiles.view.
pub fn view(cfg: &Value) -> Value {
    let owner = js::slice(&js::string_or_empty(cfg.get("userName")), 30);
    let lock = crate::safety::lock_on(cfg);
    let list = list_of(cfg);
    let cur = js::string_or_empty(cfg.get("profileNow"));
    let cur = if cur.is_empty() { MAIN.to_string() } else { cur };
    let p = list.iter().find(|p| p["id"] == cur.as_str());
    json!({
        "on": on(cfg),
        "ownerName": if owner.is_empty() { "Owner".to_string() } else { owner },
        "lockOn": lock,
        "ownerLocked": lock && js::at(cfg, &["lock", "encrypt"]) == Some(&Value::Bool(true)),
        "list": list.iter().map(|p| json!({ "id": p["id"], "name": p["name"], "passcode": keyed(p) })).collect::<Vec<_>>(),
        "current": cur,
        "currentPasscode": p.is_some_and(keyed),
        "currentCodeAsked": p.is_some_and(|p| p.get("codeAsked") == Some(&Value::Bool(true))),
        "currentName": if cur == GUEST { json!("Guest") } else { p.map(|p| p["name"].clone()).unwrap_or(json!("")) },
        "guest": cur == GUEST,
        "max": MAX_PROFILES,
        "minLength": MIN_LEN,
    })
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

fn new_wrap(code: &str, key: &[u8; 32]) -> (String, String) {
    let iv: [u8; 12] = vault::random_bytes(12).try_into().unwrap();
    wrap_key(code, key, &vault::random_bytes(16), &iv)
}

fn opens(p: &Value, code: &str) -> Result<Option<[u8; 32]>, String> {
    crate::secret_box::unwrap_key(code, &js::string_or_empty(p.get("salt")), &js::string_or_empty(p.get("wrapped")))
}

/// Profiles #badCode: "" when the passcode may be used. Err for one that can't be compared (combining marks).
fn bad_code(cfg: &Value, c: &str) -> Result<String, String> {
    let n = js::len16(c);
    if n < MIN_LEN {
        return Ok(format!("A passcode needs at least {MIN_LEN} characters."));
    }
    if n > 200 {
        return Ok("That passcode is too long.".into());
    }
    if let Some(lock) = cfg.get("lock").filter(|l| truthy(l.get("wrapped"))) {
        if opens(lock, c)?.is_some() {
            return Ok("Pick a passcode that isn't the owner's.".into());
        }
    }
    for p in list_of(cfg).iter().filter(|p| keyed(p)) {
        if opens(p, c)?.is_some() {
            return Ok("Someone else has that passcode. Pick another.".into());
        }
    }
    Ok(String::new())
}

/// saveList: config.json's own profiles list. An unreadable config.json stops the save.
fn save_list(cfg: &Value, list: Vec<Value>) -> Result<(), String> {
    let file = PathBuf::from(js::string_or_empty(get(cfg, "configFile")));
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if !raw.is_object() {
        return Err("config.json isn't an object".into());
    }
    raw["profiles"] = json!({ "list": list });
    crate::saving::save_json(&file, &raw, 2).map_err(|e| e.to_string())
}

fn log(cfg: &Value, text: &str) {
    crate::logbook::log(cfg, "settings", text);
}

fn bad<T>(m: &str) -> Result<T, Reply> {
    Err(Reply::err(400, m))
}

fn failed(e: impl std::fmt::Display) -> Reply {
    Reply::err(500, &e.to_string())
}

fn code_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    }
}

fn owner_in(cfg: &Value, what: &str) -> Result<(), Reply> {
    if truthy(cfg.get("profileNow")) {
        return bad(what);
    }
    Ok(())
}

pub fn add(cfg: &Value, name: Option<&Value>, code: Option<&Value>) -> Result<(), Reply> {
    owner_in(cfg, "Only the owner can add a person. Switch back to the owner first.")?;
    let n = clean_name(name);
    if n.is_empty() {
        return bad("Give the person a name.");
    }
    let mut list = list_of(cfg);
    if list.len() >= MAX_PROFILES {
        return bad(&format!("{MAX_PROFILES} people at most."));
    }
    if same_name(&list, "", &n) {
        return bad("There's already someone with that name.");
    }
    let c = code_text(code);
    if !c.is_empty() {
        let why = bad_code(cfg, &c).map_err(|e| Reply::err(400, &e))?;
        if !why.is_empty() {
            return bad(&why);
        }
    }
    let id: String = vault::random_bytes(6).iter().map(|b| format!("{b:02x}")).collect();
    let mut p = json!({ "id": id, "name": n });
    if !c.is_empty() {
        let (salt, wrapped) = new_wrap(&c, &vault::random_bytes(32).try_into().unwrap());
        p["salt"] = json!(salt);
        p["wrapped"] = json!(wrapped);
    }
    std::fs::create_dir_all(profile_dir(cfg, &id).join("sessions")).map_err(failed)?;
    list.push(p);
    save_list(cfg, list).map_err(failed)?;
    log(cfg, &format!("users: added {n}{}", if c.is_empty() { ", no passcode" } else { ", with a passcode" }));
    Ok(())
}

fn same_name(list: &[Value], but: &str, name: &str) -> bool {
    list.iter().any(|x| x["id"] != but && js::string_or_empty(x.get("name")).to_lowercase() == name.to_lowercase())
}

/// The list with one person's row changed.
fn with_row(list: Vec<Value>, id: &str, f: impl Fn(&mut Value)) -> Vec<Value> {
    list.into_iter()
        .map(|mut x| {
            if x["id"] == id {
                f(&mut x);
            }
            x
        })
        .collect()
}

pub fn rename(cfg: &Value, id: &str, name: Option<&Value>) -> Result<(), Reply> {
    owner_in(cfg, "Only the owner can rename a person.")?;
    let list = list_of(cfg);
    let Some(p) = list.iter().find(|x| x["id"] == id) else { return bad(NOT_ON_LIST) };
    let n = clean_name(name);
    if n.is_empty() {
        return bad("Give the person a name.");
    }
    if same_name(&list, id, &n) {
        return bad("There's already someone with that name.");
    }
    let old = js::string_or_empty(p.get("name"));
    save_list(cfg, with_row(list, id, |x| x["name"] = json!(n))).map_err(failed)?;
    log(cfg, &format!("users: renamed {old} to {n}"));
    Ok(())
}

const NOT_ON_LIST: &str = "That person isn't on the list.";

/// Deletes the person with their chats, memory, keys and e-mail password. The owner only.
pub fn remove(b: &Brain, cfg: &Value, id: &str) -> Result<(), Reply> {
    owner_in(cfg, "Only the owner can remove a person.")?;
    let list = list_of(cfg);
    let Some(p) = list.iter().find(|x| x["id"] == id) else { return bad(NOT_ON_LIST) };
    let name = js::string_or_empty(p.get("name"));
    let dir = profile_dir(cfg, id);
    if dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            return bad(&format!("Couldn't delete their folder ({e})."));
        }
    }
    vault::drop_home(&dir);
    crate::shell::coding_agents::forget(&dir);
    // user-email.js forgetUserEmail: an app password an earlier version kept in the owner's store goes too. The other
    // keys there are left exactly as they are, so this works with the locked box shut.
    let data = data_dir(cfg);
    let key = user_key_name(id);
    if crate::secret_box::key_names(&data).contains(&key) {
        if let Err(e) = crate::secret_box::save_key(&data, false, &b.locked_box(), &key, "") {
            return Err(Reply::err(500, &format!("Their folder is gone, but their saved e-mail password couldn't be removed: {}", e.words())));
        }
    }
    save_list(cfg, list.into_iter().filter(|x| x["id"] != id).collect()).map_err(failed)?;
    log(cfg, &format!("users: removed {name} and their chats and memory"));
    Ok(())
}

/// codeAsked: the person answered whether they want a passcode, so they aren't asked again.
pub fn code_asked(cfg: &Value) -> Result<(), Reply> {
    let cur = js::string_or_empty(cfg.get("profileNow"));
    if cur.is_empty() || cur == GUEST {
        return bad("Only a person who is in can answer that.");
    }
    let list = list_of(cfg);
    if !list.iter().any(|p| p["id"] == cur.as_str()) {
        return bad(NOT_ON_LIST);
    }
    save_list(cfg, with_row(list, &cur, |x| x["codeAsked"] = json!(true))).map_err(failed)
}

// ---------------------------------------------------------------- a passcode of their own

/// userFiles: the files kept scrambled for a person with a passcode. Topics and summaries stay plain, as in Bob.
fn user_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir.join("sessions")).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
    out.sort();
    out.extend(["bob-memory.md", "memory-changes.jsonl", "spending.json", "email.json", "keys.json"].map(|f| dir.join(f)));
    out.retain(|f| f.exists());
    out
}

/// #convert: every file scrambled (on) or plain (off), all read first. One that can't be written puts the ones before
/// it back, so either all change or none.
fn convert(dir: &Path, key: &[u8; 32], on: bool) -> Result<(), String> {
    let mut all = Vec::new();
    for f in user_files(dir) {
        let was = std::fs::read(&f).map_err(|e| e.to_string())?;
        let text = vault::unseal_with(&was, Some(key)).map_err(|_| "a file is locked with another key".to_string())?;
        all.push((f, was, text));
    }
    for (i, (f, _, text)) in all.iter().enumerate() {
        let out = if on { vault::seal_with(text, key) } else { text.clone().into_bytes() };
        if let Err(e) = vault::save_bytes(f, &out) {
            for (f, was, _) in &all[..i] {
                let _ = vault::save_bytes(f, was);
            }
            return Err(e.to_string());
        }
    }
    Ok(())
}

pub(crate) fn not_while_busy(b: &Brain) -> Result<(), Reply> {
    if b.agent.get().is_some_and(|d| d.working_now()) {
        return Err(Reply::err(409, BUSY));
    }
    Ok(())
}

/// The person who is in sets a passcode for themselves: a new key, and their files are scrambled with it.
pub fn set_passcode(b: &Brain, cfg: &Value, code: &str) -> Result<(), Reply> {
    let cur = js::string_or_empty(cfg.get("profileNow"));
    let list = list_of(cfg);
    let Some(p) = list.iter().find(|x| x["id"] == cur.as_str()).cloned() else { return bad("Only a person sets their own passcode here. The owner's is Passcode lock.") };
    if keyed(&p) {
        return bad("You have a passcode already. Take it off first to pick a new one.");
    }
    let why = bad_code(cfg, code).map_err(|e| Reply::err(400, &e))?;
    if !why.is_empty() {
        return bad(&why);
    }
    not_while_busy(b)?;
    let key: [u8; 32] = vault::random_bytes(32).try_into().unwrap();
    let (salt, wrapped) = new_wrap(code, &key);
    // The wrapped key is saved before anything is scrambled with it, so a crash in between can't lose the only key.
    let next = with_row(list.clone(), &cur, |x| {
        x["salt"] = json!(salt);
        x["wrapped"] = json!(wrapped);
    });
    save_list(cfg, next).map_err(failed)?;
    let dir = profile_dir(cfg, &cur);
    let password = account_password(b, cfg);
    if let Err(e) = convert(&dir, &key, true) {
        let _ = save_list(cfg, list);
        return bad(&format!("Couldn't lock every file ({e}). Nothing was changed."));
    }
    set_in(cfg, &cur, Some(key));
    // sealUserEmail: the app password moves into their locked file.
    if !password.is_empty() {
        let cfg = b.cfg();
        save_account(b, &cfg, &json!({}), Some(&password), false).map_err(failed)?;
        let _ = crate::secret_box::save_key(&data_dir(&cfg), true, &b.locked_box(), &user_key_name(&cur), "");
    }
    log(cfg, &format!("users: {} set a passcode; their files are locked", js::string_or_empty(p.get("name"))));
    Ok(())
}

/// ... or takes it off, with that passcode: their files go back to plain.
pub fn clear_passcode(b: &Brain, cfg: &Value, code: &str) -> Result<(), Reply> {
    let cur = js::string_or_empty(cfg.get("profileNow"));
    let list = list_of(cfg);
    let Some(p) = list.iter().find(|x| x["id"] == cur.as_str() && keyed(x)).cloned() else { return bad("There's no passcode to take off.") };
    let Some(key) = opens(&p, code).map_err(|e| Reply::err(400, &e))? else { return bad("That passcode isn't right.") };
    not_while_busy(b)?;
    let password = account_password(b, cfg);
    // The password may only leave their locked file for the locked store.
    if !password.is_empty() && !b.locked_box().ready() {
        return bad("Your e-mail password can't be moved while locked secrets are shut. Remove it under Email account first.");
    }
    let dir = profile_dir(cfg, &cur);
    if let Err(e) = convert(&dir, &key, false) {
        return bad(&format!("Couldn't open every file ({e}). Nothing was changed."));
    }
    let next = with_row(list, &cur, |x| {
        if let Some(o) = x.as_object_mut() {
            o.shift_remove("salt");
            o.shift_remove("wrapped");
        }
    });
    if let Err(e) = save_list(cfg, next) {
        let _ = convert(&dir, &key, true);
        return Err(failed(e));
    }
    set_in(cfg, &cur, None);
    let cfg = b.cfg();
    save_account(b, &cfg, &json!({}), if password.is_empty() { None } else { Some(&password) }, false).map_err(failed)?;
    log(&cfg, &format!("users: {} took their passcode off; their files are plain", js::string_or_empty(p.get("name"))));
    Ok(())
}

// ---------------------------------------------------------------- switching

fn wipe_guest(cfg: &Value) {
    let dir = profile_dir(cfg, GUEST);
    crate::shell::coding_agents::forget(&dir);
    vault::drop_home(&dir);
    let _ = std::fs::remove_dir_all(dir);
}

/// When the app starts: whatever Guest left is wiped (an app that closed while Guest was in).
pub fn at_start(b: &Brain) {
    let cfg = b.cfg();
    if !truthy(cfg.get("profileNow")) {
        wipe_guest(&cfg);
    }
}

/// Holds `id` as the one who is in, with their key (None: no passcode).
fn set_in(cfg: &Value, id: &str, key: Option<[u8; 32]>) {
    let w = Who { id: id.into(), keyed: key.is_some(), dir: profile_dir(cfg, id) };
    vault::hold(&w.dir, key);
    ins().lock().unwrap().insert(data_dir(cfg), w);
}

/// Profiles.use: chats, memory and keys follow this person from here, and nobody else's key stays in memory, the
/// owner's included.
fn enter(b: &Brain, cfg: &Value, id: &str, key: Option<[u8; 32]>) -> Result<(), Reply> {
    let was = current(&data_dir(cfg));
    if was.as_ref().is_some_and(|w| w.id == id && w.keyed == key.is_some()) {
        return Ok(()); // already in: their window was only locked
    }
    std::fs::create_dir_all(profile_dir(cfg, id).join("sessions")).map_err(failed)?;
    vault::forget_key(&data_dir(cfg));
    if let Some(w) = &was {
        vault::drop_home(&w.dir);
    }
    set_in(cfg, id, key);
    after(b);
    if was.is_some_and(|w| w.id == GUEST) && id != GUEST {
        wipe_guest(cfg);
    }
    Ok(())
}

/// useMain: the owner is in again. Their own key comes from their passcode, when they have a lock.
fn leave(b: &Brain, cfg: &Value) {
    let Some(was) = ins().lock().unwrap().remove(&data_dir(cfg)) else { return };
    vault::drop_home(&was.dir);
    after(b);
    if was.id == GUEST {
        wipe_guest(cfg);
    }
}

/// The passcode reset: only the owner's lock can be reset, so the owner is in after it.
pub(crate) fn back_to_owner(b: &Brain) -> Result<(), (u16, String)> {
    if current(&b.home.data_dir).is_some() {
        not_while_busy(b).map_err(crate::lock_reset::said)?;
        leave(b, &b.cfg());
    }
    Ok(())
}

/// What the running parts keep about the one before is dropped, and every open window's events end.
fn after(b: &Brain) {
    if let Some(d) = b.agent.get() {
        d.person_changed();
    }
}

/// Wrong passcodes tried in the last minute, one list per home (Profiles.tries).
fn tries() -> &'static Mutex<HashMap<PathBuf, Vec<i64>>> {
    static T: std::sync::OnceLock<Mutex<HashMap<PathBuf, Vec<i64>>>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}

/// Profiles.open: a person, with their passcode when they have one. Five wrong tries a minute at most.
fn open(b: &Brain, cfg: &Value, id: &str, code: &str, now: i64) -> Result<(), Reply> {
    let Some(p) = on(cfg).then(|| list_of(cfg)).and_then(|l| l.into_iter().find(|x| x["id"] == id)) else { return Err(Reply::err(404, NOT_ON_LIST)) };
    let name = js::string_or_empty(p.get("name"));
    if !keyed(&p) {
        enter(b, cfg, id, None)?;
        log(&b.cfg(), &format!("users: {name} is in"));
        return Ok(());
    }
    {
        let mut all = tries().lock().unwrap();
        let t = all.entry(data_dir(cfg)).or_default();
        t.retain(|x| now - x <= 60_000);
        if t.len() >= 5 {
            return Err(Reply::err(429, "Too many tries. Wait a minute."));
        }
        t.push(now);
    }
    let Some(key) = opens(&p, code).map_err(|e| Reply::err(400, &e))? else { return Err(Reply::err(401, "That passcode isn't right.")) };
    tries().lock().unwrap().remove(&data_dir(cfg));
    enter(b, cfg, id, Some(key))?;
    log(&b.cfg(), &format!("users: {name} is in"));
    Ok(())
}

/// POST /api/users/switch { who: "main" | "guest" (Sign out) | id, code }.
pub fn switch(b: &Brain, who: &str, code: &str) -> Reply {
    let cfg = b.cfg();
    if !on(&cfg) {
        return Reply::err(400, "User profiles are off. Turn them on in Settings, Everyday helpers.");
    }
    let before = js::string_or_empty(cfg.get("profileNow"));
    let before = if before.is_empty() { MAIN.to_string() } else { before };
    if who == before {
        return Reply::ok(json!({ "ok": true, "view": view(&cfg) }));
    }
    if let Err(r) = not_while_busy(b) {
        return r;
    }
    let now = js::now_ms() as i64;
    let lock = crate::safety::lock_on(&cfg);
    if who == MAIN && lock {
        // Back to the owner goes through the lock screen with the owner's passcode.
        crate::safety_routes::with_door(b, |d| d.lock_now());
        if let Some(d) = b.agent.get() {
            d.end_windows();
        }
        return Reply::ok(json!({ "lock": true }));
    }
    let r = match who {
        MAIN => {
            leave(b, &cfg);
            Ok(())
        }
        GUEST => {
            wipe_guest(&cfg);
            enter(b, &cfg, GUEST, None)
        }
        id => open(b, &cfg, id, code, now),
    };
    if let Err(r) = r {
        return r;
    }
    let cfg = b.cfg();
    log(&cfg, &format!("users: switched ({} is in)", if who == MAIN { "the owner" } else if who == GUEST { "Guest" } else { "a person" }));
    let reply = Reply::ok(json!({ "ok": true, "view": view(&cfg) }));
    if !lock {
        return reply;
    }
    let token = crate::safety_routes::with_door(b, |d| {
        d.lock_now();
        d.grant(now)
    });
    reply.header("set-cookie", &crate::safety_routes::cookie(&token))
}

/// POST /unlock { who, code } while the passcode lock is on: the owner's passcode opens the owner's chats, a person's
/// own opens theirs. When the person changes, every other window is locked out first.
pub fn unlock(b: &Brain, who: &str, code: &str) -> Reply {
    let cfg = b.cfg();
    let now = js::now_ms() as i64;
    let before = now_id(&b.home.data_dir);
    let changes = who != if before.is_empty() { MAIN } else { before.as_str() };
    let r = if changes { not_while_busy(b) } else { Ok(()) };
    let r = r.and_then(|_| {
        if who != MAIN {
            return open(b, &cfg, who, code, now);
        }
        let key = crate::safety_routes::with_door(b, |d| d.try_code(&cfg, code, now)).map_err(|(m, s)| Reply::err(s, &m))?;
        leave(b, &cfg);
        // The settings without the person, so the key is held as the owner's.
        vault::set_key(&b.cfg(), Some(key));
        Ok(())
    });
    if let Err(mut r) = r {
        if r.status == 401 {
            log(&cfg, "passcode lock: a wrong passcode was typed");
        }
        r.body["locked"] = json!(true);
        return r;
    }
    let token = crate::safety_routes::with_door(b, |d| {
        if changes {
            d.lock_now();
        }
        d.grant(now)
    });
    Reply::ok(json!({ "ok": true, "view": view(&b.cfg()) })).header("set-cookie", &crate::safety_routes::cookie(&token))
}

// ---------------------------------------------------------------- the front door (bob-core asks these)

fn door_owned() -> &'static Mutex<HashSet<PathBuf>> {
    static D: std::sync::OnceLock<Mutex<HashSet<PathBuf>>> = std::sync::OnceLock::new();
    D.get_or_init(Default::default)
}

/// bob-core runs with no Node behind it: the lock and the people are this brain's own (Brain::may_answer).
pub fn own_the_door(b: &Brain) {
    door_owned().lock().unwrap().insert(b.home.data_dir.clone());
}

pub fn owns_the_door(b: &Brain) -> bool {
    door_owned().lock().unwrap().contains(&b.home.data_dir)
}

/// server.js PROFILE_PRIVATE: what a phone or another device never sees while a person is in.
const PRIVATE: &[&str] = &["/api/events", "/api/history", "/api/chat", "/api/chats", "/api/topics", "/api/search", "/api/memory", "/api/made", "/api/queue", "/api/everyday", "/api/email-account", "/api/users", "/api/fade", "/api/amnesia"];

/// What the door says to this request before any route: None lets it in. `token` is the window's lock cookie.
pub fn door(b: &Brain, method: &str, path: &str, local: bool, token: &str) -> Option<Reply> {
    if !local {
        let private = PRIVATE.iter().any(|x| path == *x || path.strip_prefix(x).is_some_and(|r| r.starts_with('/')));
        if private && current(&b.home.data_dir).is_some() {
            return Some(Reply::err(423, "Someone else is signed in on the computer right now. Try again when they have switched back."));
        }
        return None;
    }
    let cfg = b.cfg();
    if !crate::safety::lock_on(&cfg) {
        return None;
    }
    let now = js::now_ms() as i64;
    let inside = crate::safety_routes::with_door(b, |d| {
        let ok = d.allowed(&cfg, token, now);
        if ok && method == "POST" {
            d.touch(token, now);
        }
        ok
    });
    // A coding agent's own hook proves itself with the key that agent was started with.
    if inside || (method == "POST" && (path == "/api/quit" || path == "/api/coding-agents/hook")) {
        return None;
    }
    if method == "GET" && path == "/api/status" {
        return Some(Reply::ok(json!({ "locked": true, "version": env!("CARGO_PKG_VERSION") })));
    }
    if method == "GET" && path == "/api/lock/state" {
        return Some(Reply::ok(json!({ "enabled": true, "locked": true, "encrypt": vault::owner_vault_on(&cfg), "people": people(&cfg) })));
    }
    Some(Reply::json(401, json!({ "error": "Lightsmith is locked.", "locked": true })))
}

/// The bob_lock value in a Cookie header.
pub fn lock_token(cookie: &str) -> &str {
    cookie.split(';').find_map(|c| c.trim().strip_prefix("bob_lock=")).unwrap_or("")
}

// ---------------------------------------------------------------- their e-mail account (user-email.js)

/// userKeyName: where a person without a passcode keeps their app password, in their own key store.
pub fn user_key_name(id: &str) -> String {
    format!("BOB_EMAIL_PASSWORD_{}", id.to_uppercase())
}

fn account_file(cfg: &Value) -> PathBuf {
    own_dir_of(cfg).join("email.json")
}

fn load_account(cfg: &Value) -> Result<Value, vault::Locked> {
    Ok(vault::read_text(cfg, &account_file(cfg))?.and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(Value::is_object).unwrap_or(json!({})))
}

/// cleanAccount: the same cleaning the owner's details get.
fn clean_account(x: &Value) -> Value {
    let clip = |k: &str, n: usize| js::slice(js::trim(&js::string_or_empty(x.get(k))), n);
    let host = |k: &str| clip(k, 120).chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).collect::<String>();
    let port = |k: &str, d: i64| {
        let n = js::round(js::number(x.get(k)));
        if (1.0..=65535.0).contains(&n) {
            n as i64
        } else {
            d
        }
    };
    let folder = clip("folder", 80).replace(['"', '\\'], "");
    json!({ "host": host("host"), "port": port("port", 993), "user": clip("user", 160), "folder": if folder.is_empty() { "INBOX".into() } else { folder }, "sendHost": host("sendHost"), "sendPort": port("sendPort", 0) })
}

/// userPassword: the app password of the person who is in, "" when none is saved or it can't be opened.
fn account_password(b: &Brain, cfg: &Value) -> String {
    crate::secret_box::saved_key(&data_dir(cfg), &b.locked_box(), "BOB_EMAIL_PASSWORD")
}

/// The password as secret_box::saved_key gives it for BOB_EMAIL_PASSWORD while a person is in.
pub(crate) fn email_password_of(w: &Who, bx: &LockedBox) -> String {
    if !w.keyed {
        return person_keys(w).get(&user_key_name(&w.id)).and_then(Value::as_str).map(|v| bx.open(v)).unwrap_or_default();
    }
    let a = vault::read_home(&w.dir, &w.dir.join("email.json")).unwrap_or_default();
    serde_json::from_str::<Value>(&a).ok().and_then(|a| a["password"].as_str().map(str::to_string)).unwrap_or_default()
}

/// saveUserAccount: any of host, port, user, folder, sendHost and sendPort; a new app password; `forget` drops it.
pub fn save_account(b: &Brain, cfg: &Value, patch: &Value, password: Option<&str>, forget: bool) -> Result<(), String> {
    let Some(w) = current(&data_dir(cfg)) else { return Err("Only the owner is in.".into()) };
    let old = load_account(cfg).map_err(|e| e.to_string())?;
    let mut next = old.as_object().cloned().unwrap_or_default();
    for (k, v) in patch.as_object().into_iter().flatten() {
        if ["host", "port", "user", "folder", "sendHost", "sendPort"].contains(&k.as_str()) {
            next.insert(k.clone(), v.clone());
        }
    }
    let mut next = clean_account(&Value::Object(next));
    let pass = match password.map(js::trim).filter(|p| !p.is_empty()) {
        Some(p) => Some(p.to_string()),
        None if forget => Some(String::new()),
        None => None,
    };
    if w.keyed {
        let p = pass.unwrap_or_else(|| js::string_or_empty(old.get("password")));
        if !p.is_empty() {
            next["password"] = json!(p);
        }
    } else if let Some(p) = pass {
        save_person_key(&w, &b.locked_box(), &user_key_name(&w.id), &p)?;
    }
    vault::write_home(&w.dir, w.keyed, &w.dir.join("email.json"), &crate::saving::spaced(&next, 2)).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- their keys (secret-box.js useUserKeys)

/// loadUserKeys: the keys of this person only.
pub(crate) fn person_keys(w: &Who) -> Map<String, Value> {
    let t = vault::read_home(&w.dir, &w.dir.join("keys.json")).unwrap_or_default();
    match serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

/// saveKey while a person is in. Their file is scrambled whole when they have a passcode; without one a value needs
/// the locked box, and is never written plain.
pub(crate) fn save_person_key(w: &Who, bx: &LockedBox, name: &str, value: &str) -> Result<(), String> {
    let mut all = person_keys(w);
    let v = js::trim(value);
    if v.is_empty() {
        if all.shift_remove(name).is_none() {
            return Ok(());
        }
    } else {
        let kept = match bx.seal(v).filter(|_| bx.ready()) {
            Some(s) => s,
            None if w.keyed => v.to_string(),
            None => return Err("Locked secrets can't be opened on this computer, so the key wasn't saved.".into()),
        };
        all.insert(name.into(), json!(kept));
    }
    vault::write_home(&w.dir, w.keyed, &w.dir.join("keys.json"), &crate::saving::spaced(&Value::Object(all), 1)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Call;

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
        assert_eq!(view(&cfg)["list"], json!([{ "id": "0123456789ab", "name": "Ann", "passcode": false }]));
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
        let r = crate::computer_routes::post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "Sam", "passcode": "open-sesame" })));
        assert_eq!(r.status, 200, "{:?}", r.body);
        let p = r.body["list"][0].clone();
        assert_eq!((p["name"].as_str(), p["passcode"].as_bool()), (Some("Sam"), Some(true)));
        let id = p["id"].as_str().unwrap().to_string();
        assert!(dir.join("home/inn/profiles").join(&id).join("sessions").is_dir());
        // Saved in config.json, never settings.json, with the key locked by the passcode.
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
        let saved = &raw["profiles"]["list"][0];
        assert!(crate::secret_box::unwrap_key("open-sesame", saved["salt"].as_str().unwrap(), saved["wrapped"].as_str().unwrap()).unwrap().is_some());
        assert_eq!(crate::computer_routes::post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "sam" }))).body["error"], "There's already someone with that name.");
        assert_eq!(crate::computer_routes::post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "add": "Lee", "passcode": "open-sesame" }))).body["error"], "Someone else has that passcode. Pick another.");
        let r = crate::computer_routes::post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "rename": id, "name": "Sammy" })));
        assert_eq!(r.body["list"][0]["name"], "Sammy");
        assert_eq!(crate::computer_routes::post_switch(&b, &Call::post("/api/users/switch", json!({ "who": "main" }))).body["ok"], true);
        let r = crate::computer_routes::post_profiles(&b, &Call::post("/api/everyday/profiles", json!({ "remove": id })));
        assert_eq!(r.body["list"], json!([]));
        assert!(!dir.join("home/inn/profiles").join(&id).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sheet(b: &Brain, body: Value) -> Reply {
        crate::computer_routes::post_profiles(b, &Call::post("/api/everyday/profiles", body))
    }

    /// People added by name, with a passcode or none: their ids.
    fn with_people(b: &Brain, who: &[(&str, &str)]) -> Vec<String> {
        let mut last = Value::Null;
        for (name, code) in who {
            let r = sheet(b, json!({ "add": name, "passcode": code }));
            assert_eq!(r.status, 200, "{:?}", r.body);
            last = r.body;
        }
        last["list"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap().to_string()).collect()
    }

    fn chats(b: &Brain) -> String {
        let c = Call { path: "/api/chats".into(), ..Call::post("/api/chats", json!({})) };
        crate::chats::get_chats(b, &c).body.to_string()
    }

    fn put_chat(dir: &Path, id: &str, words: &str) {
        std::fs::create_dir_all(dir).unwrap();
        let chat = json!([{ "role": "user", "content": words }, { "role": "assistant", "content": "Noted." }]);
        std::fs::write(dir.join(format!("{id}.json")), chat.to_string()).unwrap();
    }

    #[test]
    fn chats_memory_and_keys_follow_whoever_is_in() {
        let (dir, b) = brain("follow");
        let data = dir.join("home/inn/bob");
        put_chat(&data.join("sessions"), "main", "the owner's own chat");
        std::fs::write(dir.join("home/inn/bob-memory.md"), "- The owner likes tea\n").unwrap();
        let ids = with_people(&b, &[("Sam", "open-sesame"), ("Lee", "")]);
        assert!(chats(&b).contains("the owner's own chat"));
        assert_eq!(switch(&b, &ids[0], "wrong one").status, 401);
        assert_eq!(b.cfg().get("profileNow"), None, "a wrong passcode lets nobody in");
        assert_eq!(switch(&b, "0123456789ab", "").status, 404);

        // Sam, with a passcode: nothing of the owner's, and what Sam saves is scrambled on the disk.
        let r = switch(&b, &ids[0], "open-sesame");
        assert_eq!((r.status, r.body["view"]["currentName"].as_str()), (200, Some("Sam")));
        assert!(!chats(&b).contains("the owner's own chat"));
        let cfg = b.cfg();
        assert_eq!(vault::read_text(&cfg, &PathBuf::from(cfg["memoryFile"].as_str().unwrap())).unwrap(), None);
        let own = profile_dir(&cfg, &ids[0]);
        crate::saving::save_file(&own.join("sessions/main.json"), &json!([{ "role": "user", "content": "Sam's secret plan" }]).to_string()).unwrap();
        let raw = std::fs::read(own.join("sessions/main.json")).unwrap();
        assert!(vault::is_sealed(&raw), "a person's chats with a passcode are kept scrambled");
        assert!(chats(&b).contains("Sam's secret plan"));
        crate::secret_box::save_key(&data, false, &b.locked_box(), "GROQ_API_KEY", "sam-key-1234567890").unwrap();
        assert_eq!(crate::secret_box::saved_key(&data, &b.locked_box(), "GROQ_API_KEY"), "sam-key-1234567890");
        assert!(!data.join("keys.json").exists(), "the owner's own keys file is untouched");

        // Lee, without one: neither the owner's things nor Sam's.
        assert_eq!(switch(&b, &ids[1], "").status, 200);
        assert!(!chats(&b).contains("secret plan"));
        assert_eq!(crate::secret_box::saved_key(&data, &b.locked_box(), "GROQ_API_KEY"), "");

        // And the owner again, as they left it.
        assert_eq!(switch(&b, MAIN, "").body["view"]["current"], "main");
        assert!(chats(&b).contains("the owner's own chat") && !chats(&b).contains("secret plan"));
        assert_eq!(crate::secret_box::saved_key(&data, &b.locked_box(), "GROQ_API_KEY"), "");
        assert!(std::fs::read_to_string(b.cfg()["memoryFile"].as_str().unwrap()).unwrap().contains("tea"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_guest_leaves_nothing_behind() {
        let (dir, b) = brain("guest");
        assert_eq!(switch(&b, GUEST, "").body["view"]["guest"], true);
        let own = dir.join("home/inn/profiles/guest");
        put_chat(&own.join("sessions"), "main", "a guest's chat");
        assert!(chats(&b).contains("a guest's chat"));
        assert_eq!(switch(&b, MAIN, "").status, 200);
        assert!(!own.exists());
        // And when the app closed while a guest was in.
        put_chat(&own.join("sessions"), "main", "a guest's chat");
        at_start(&b);
        assert!(!own.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_person_sets_and_drops_their_own_passcode() {
        let (dir, b) = brain("own-code");
        let id = with_people(&b, &[("Sam", "")]).remove(0);
        assert_eq!(sheet(&b, json!({ "setCode": "open-sesame" })).status, 400, "the owner has the passcode lock instead");
        assert_eq!(switch(&b, &id, "").status, 200);
        let chat = profile_dir(&b.cfg(), &id).join("sessions/main.json");
        put_chat(chat.parent().unwrap(), "main", "a plain chat");
        let r = sheet(&b, json!({ "setCode": "open-sesame" }));
        assert_eq!((r.status, r.body["currentPasscode"].as_bool()), (200, Some(true)), "{:?}", r.body);
        assert!(vault::is_sealed(&std::fs::read(&chat).unwrap()));
        assert!(chats(&b).contains("a plain chat"));
        // Out and in again needs it.
        switch(&b, MAIN, "");
        assert_eq!(switch(&b, &id, "").status, 401);
        assert_eq!(switch(&b, &id, "open-sesame").status, 200);
        assert_eq!(sheet(&b, json!({ "clearCode": "not it" })).status, 400);
        assert!(vault::is_sealed(&std::fs::read(&chat).unwrap()));
        let r = sheet(&b, json!({ "clearCode": "open-sesame" }));
        assert_eq!((r.status, r.body["currentPasscode"].as_bool()), (200, Some(false)), "{:?}", r.body);
        assert!(std::fs::read_to_string(&chat).unwrap().contains("a plain chat"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn five_wrong_passcodes_a_minute_at_most() {
        let (dir, b) = brain("tries");
        let id = with_people(&b, &[("Sam", "open-sesame")]).remove(0);
        for _ in 0..5 {
            assert_eq!(switch(&b, &id, "nope nope").status, 401);
        }
        assert_eq!(switch(&b, &id, "open-sesame").status, 429);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_persons_email_account_is_theirs_and_goes_with_them() {
        let (dir, b) = brain("email");
        let id = with_people(&b, &[("Sam", "open-sesame")]).remove(0);
        switch(&b, &id, "open-sesame");
        save_account(&b, &b.cfg(), &json!({ "host": "imap.example.com", "user": "sam@example.com" }), Some("app password"), false).unwrap();
        let cfg = b.cfg();
        assert_eq!((cfg["moreTools"]["emailUser"].as_str(), account_password(&b, &cfg).as_str()), (Some("sam@example.com"), "app password"));
        assert!(vault::is_sealed(&std::fs::read(own_dir_of(&cfg).join("email.json")).unwrap()));
        // The Email account panel changes theirs, never the owner's.
        let r = crate::rooms::post_email_account(&b, &Call::post("/api/email-account", json!({ "user": "sam@example.org", "password": "another one" })));
        assert_eq!((r.status, &r.body["user"], &r.body["passwordSaved"]), (200, &json!("sam@example.org"), &json!(true)), "{:?}", r.body);
        assert_eq!(account_password(&b, &b.cfg()), "another one");
        assert!(!std::fs::read_to_string(dir.join("home/inn/bob/settings.json")).unwrap().contains("example.org"));
        crate::rooms::post_email_account(&b, &Call::post("/api/email-account", json!({ "user": "sam@example.com", "password": "app password" })));
        switch(&b, MAIN, "");
        assert_ne!(b.cfg()["moreTools"]["emailUser"], "sam@example.com");
        // Removing someone whose app password an earlier version kept in the owner's store takes that out too, and
        // leaves every other key there as it was.
        let keys = dir.join("home/inn/bob/keys.json");
        std::fs::write(&keys, json!({ "GROQ_API_KEY": "kept", user_key_name(&id): "bobsecret1:shut" }).to_string()).unwrap();
        let r = sheet(&b, json!({ "remove": id }));
        assert_eq!((r.status, &r.body["list"]), (200, &json!([])), "{:?}", r.body);
        let left: Value = serde_json::from_str(&std::fs::read_to_string(&keys).unwrap()).unwrap();
        assert_eq!(left, json!({ "GROQ_API_KEY": "kept" }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn while_someone_is_in_the_owners_things_stay_shut() {
        let (dir, b) = brain("shut");
        let id = with_people(&b, &[("Sam", "")]).remove(0);
        assert!(door(&b, "GET", "/api/chats", false, "").is_none());
        switch(&b, &id, "");
        assert_eq!(door(&b, "GET", "/api/chats", false, "").unwrap().status, 423, "a phone never sees a person's chats");
        assert!(door(&b, "GET", "/api/status", false, "").is_none());
        assert!(door(&b, "GET", "/api/chats", true, "").is_none(), "no lock: the window goes on");
        for body in [json!({ "add": "Lee" }), json!({ "remove": id }), json!({ "rename": id, "name": "Al" })] {
            assert_eq!(sheet(&b, body).status, 400);
        }
        let r = crate::backup::post_other(&b, &Call::post("/api/backup/now", json!({})));
        assert_eq!(r.body["error"], OWNER_ONLY_BACKUP);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn behind_the_passcode_lock_each_passcode_opens_its_own_chats() {
        let (dir, b) = brain("lock");
        put_chat(&dir.join("home/inn/bob/sessions"), "main", "the owner's own chat");
        let id = with_people(&b, &[("Sam", "open-sesame")]).remove(0);
        let r = crate::safety_routes::post_lock(&b, &Call::post("/api/lock", json!({ "enabled": true, "newPasscode": "owner-code-1", "encrypt": true })));
        assert_eq!(r.status, 200, "{:?}", r.body);
        let cookie = |r: &Reply| lock_token(r.raw.as_ref().unwrap().headers.iter().find(|(k, _)| k == "set-cookie").map(|(_, v)| v.as_str()).unwrap_or("")).to_string();
        let shut = door(&b, "GET", "/api/chats", true, "").expect("no cookie, no chats");
        assert_eq!((shut.status, shut.body["locked"].as_bool()), (401, Some(true)));
        let state = door(&b, "GET", "/api/lock/state", true, "").unwrap();
        assert_eq!(state.body["people"][0]["name"], "Sam");
        assert_eq!(unlock(&b, MAIN, "wrong").status, 401);
        let r = unlock(&b, &id, "open-sesame");
        assert_eq!(r.status, 200, "{:?}", r.body);
        let sam = cookie(&r);
        assert!(door(&b, "GET", "/api/chats", true, &sam).is_none());
        assert!(!chats(&b).contains("the owner's own chat"));
        assert_eq!(switch(&b, MAIN, "").body["lock"], true, "back to the owner goes through the lock screen");
        assert!(door(&b, "GET", "/api/chats", true, &sam).is_some(), "Sam's window is locked out");
        let r = unlock(&b, MAIN, "owner-code-1");
        assert_eq!(r.status, 200, "{:?}", r.body);
        assert!(door(&b, "GET", "/api/chats", true, &cookie(&r)).is_none());
        assert!(chats(&b).contains("the owner's own chat"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
